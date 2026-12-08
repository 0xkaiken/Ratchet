//! Subprocess engine with guaranteed process-tree termination (reference
//! `ratchet/runner/process.py`, gate G2).
//!
//! * bounded stdout/stderr capture that keeps draining past the limit, so a
//!   chatty child can neither block nor balloon memory;
//! * optional stdin delivery (prompts never ride argv);
//! * a deadline enforced through a graceful → hard → tree ladder;
//! * tree guarantee: on POSIX the child leads its own process group; on
//!   Windows it joins a kill-on-close Job Object (with a `taskkill /T /F`
//!   sweep if the job is unavailable). The job is closed when the run ends,
//!   so descendants never outlive a run;
//! * process-wide shutdown ([`shut_down`], the desktop sidecar's stdin EOF):
//!   every running tree goes through the same ladder and its run never
//!   returns, so nothing more is recorded, exactly as after a crash.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};

const GRACE: Duration = Duration::from_secs(2);
const PUMP_CLOSE_GRACE: Duration = Duration::from_secs(5);
const CHUNK: usize = 65536;

/// Retention per stream, in characters.
pub const DEFAULT_STREAM_LIMIT: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    /// The complete child environment (nothing is inherited).
    pub env: BTreeMap<String, String>,
    pub timeout: Duration,
    pub output_limit: usize,
    /// Written to stdin, then closed; `None` means stdin is null.
    pub stdin_data: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamCapture {
    pub text: String,
    pub truncated: bool,
    pub lines_seen: usize,
}

#[derive(Debug, Clone)]
pub struct ProcessOutcome {
    /// `None` only if the exit status could not be read; POSIX signal deaths
    /// are reported as `-signal`, as Python does.
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub stdout: StreamCapture,
    pub stderr: StreamCapture,
    pub duration: Duration,
}

/// Bounded, incrementally decoded (UTF-8, lossy) stream sink.
struct Sink {
    limit: usize,
    text: String,
    kept: usize,
    truncated: bool,
    lines_seen: usize,
    pending: Vec<u8>,
}

impl Sink {
    fn new(limit: usize) -> Sink {
        Sink {
            limit,
            text: String::new(),
            kept: 0,
            truncated: false,
            lines_seen: 0,
            pending: Vec::new(),
        }
    }

    fn push_text(&mut self, text: &str) {
        self.lines_seen += text.matches('\n').count();
        if self.truncated {
            return;
        }
        let room = self.limit.saturating_sub(self.kept);
        let count = text.chars().count();
        if count > room {
            self.truncated = true;
        }
        let piece: String = text.chars().take(room).collect();
        self.kept += piece.chars().count();
        self.text.push_str(&piece);
    }

    fn add(&mut self, bytes: &[u8]) {
        self.pending.extend_from_slice(bytes);
        let mut decoded = String::new();
        let mut rest: &[u8] = &self.pending;
        loop {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    decoded.push_str(valid);
                    rest = &[];
                    break;
                }
                Err(err) => {
                    let (valid, after) = rest.split_at(err.valid_up_to());
                    decoded.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    match err.error_len() {
                        Some(len) => {
                            decoded.push('\u{FFFD}');
                            rest = &after[len..];
                        }
                        None => {
                            rest = after; // incomplete sequence: wait for more bytes
                            break;
                        }
                    }
                }
            }
        }
        self.pending = rest.to_vec();
        self.push_text(&decoded);
    }

    fn finish(mut self) -> StreamCapture {
        if !self.pending.is_empty() {
            let tail = String::from_utf8_lossy(&std::mem::take(&mut self.pending)).into_owned();
            self.push_text(&tail);
        }
        StreamCapture {
            text: self.text,
            truncated: self.truncated,
            lines_seen: self.lines_seen,
        }
    }
}

async fn pump<R: AsyncRead + Unpin>(stream: Option<R>, limit: usize) -> StreamCapture {
    let mut sink = Sink::new(limit);
    if let Some(mut stream) = stream {
        let mut buffer = vec![0u8; CHUNK];
        loop {
            match stream.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(n) => sink.add(&buffer[..n]),
            }
        }
    }
    sink.finish()
}

fn exit_code(status: std::process::ExitStatus) -> Option<i32> {
    if let Some(code) = status.code() {
        return Some(code);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return Some(-signal);
        }
    }
    None
}

/// Set once by [`shut_down`]; every run watches it.
fn shutdown() -> &'static tokio::sync::watch::Sender<bool> {
    static SHUTDOWN: OnceLock<tokio::sync::watch::Sender<bool>> = OnceLock::new();
    SHUTDOWN.get_or_init(|| tokio::sync::watch::Sender::new(false))
}

/// Process trees spawned and not yet reaped or killed.
static LIVE: AtomicUsize = AtomicUsize::new(0);

struct LiveTree;

impl LiveTree {
    fn enter() -> LiveTree {
        LIVE.fetch_add(1, Ordering::SeqCst);
        LiveTree
    }
}

impl Drop for LiveTree {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Kill every running process tree through the deadline ladder and wait
/// up to `within` for the ladders to finish. Runs in flight, and any run
/// started afterwards, never return: the caller is about to exit.
pub async fn shut_down(within: Duration) {
    shutdown().send_replace(true);
    let deadline = Instant::now() + within;
    while LIVE.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Run one child to completion under the G2 guarantees. Spawn failures are
/// the only error; child misbehavior is reported in the outcome.
pub async fn execute(spec: &LaunchSpec) -> io::Result<ProcessOutcome> {
    let mut stop = shutdown().subscribe();
    if *stop.borrow_and_update() {
        return std::future::pending().await;
    }
    let started = Instant::now();
    let (program, args) = spec
        .argv
        .split_first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty argv"))?;

    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(&spec.cwd)
        .env_clear()
        .envs(&spec.env)
        .stdin(if spec.stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        command.process_group(0); // own group ⇒ the whole tree is signalable
    }

    let mut child = command.spawn()?;
    let live = LiveTree::enter();
    #[cfg(windows)]
    let job = {
        let job = windows_job::Job::kill_on_close();
        let assigned = match (&job, child.raw_handle()) {
            (Some(job), Some(handle)) => job.assign(handle),
            _ => false,
        };
        if assigned { job } else { None }
    };

    let stdin_task = match (spec.stdin_data.clone(), child.stdin.take()) {
        (Some(data), Some(mut stdin)) => Some(tokio::spawn(async move {
            // A child that exits before reading everything is fine.
            let _ = stdin.write_all(&data).await;
            let _ = stdin.shutdown().await;
        })),
        _ => None,
    };
    let stdout_task = tokio::spawn(pump(child.stdout.take(), spec.output_limit));
    let stderr_task = tokio::spawn(pump(child.stderr.take(), spec.output_limit));

    let deadline = spec.timeout.max(Duration::from_millis(10));
    let waited = tokio::select! {
        waited = tokio::time::timeout(deadline, child.wait()) => Some(waited),
        _ = stop.wait_for(|stopping| *stopping) => None,
    };
    let Some(waited) = waited else {
        #[cfg(windows)]
        kill_tree(&mut child, job.as_ref()).await;
        #[cfg(not(windows))]
        kill_tree(&mut child).await;
        #[cfg(windows)]
        drop(job);
        drop(live);
        return std::future::pending().await;
    };
    let (status, timed_out) = match waited {
        Ok(status) => (status.ok(), false),
        Err(_) => {
            #[cfg(windows)]
            kill_tree(&mut child, job.as_ref()).await;
            #[cfg(not(windows))]
            kill_tree(&mut child).await;
            (child.try_wait().ok().flatten(), true)
        }
    };

    // Pipes close once every holder is gone; never hang on a stray holder.
    let stdout = match tokio::time::timeout(PUMP_CLOSE_GRACE, stdout_task).await {
        Ok(Ok(capture)) => capture,
        _ => StreamCapture::default(),
    };
    let stderr = match tokio::time::timeout(PUMP_CLOSE_GRACE, stderr_task).await {
        Ok(Ok(capture)) => capture,
        _ => StreamCapture::default(),
    };
    if let Some(task) = stdin_task {
        task.abort();
    }
    #[cfg(windows)]
    drop(job); // kill-on-close: no descendant outlives the run
    drop(live);

    Ok(ProcessOutcome {
        exit_code: status.and_then(exit_code),
        timed_out,
        stdout,
        stderr,
        duration: started.elapsed(),
    })
}

async fn wait_briefly(child: &mut Child) {
    let _ = tokio::time::timeout(GRACE, child.wait()).await;
}

/// Graceful → hard tree → make sure the direct child is gone.
#[cfg(windows)]
async fn kill_tree(child: &mut Child, job: Option<&windows_job::Job>) {
    // 1) Windows has no soft TERM: terminate the direct child.
    if matches!(child.try_wait(), Ok(None)) {
        let _ = child.start_kill();
    }
    wait_briefly(child).await;
    // 2) hard tree termination
    let hard_ok = job.is_some_and(windows_job::Job::terminate);
    if !hard_ok && let Some(pid) = child.id() {
        taskkill_sweep(pid).await;
    }
    // 3) the direct child itself
    if matches!(child.try_wait(), Ok(None)) {
        let _ = child.start_kill();
        wait_briefly(child).await;
    }
}

#[cfg(windows)]
async fn taskkill_sweep(pid: u32) {
    let sweep = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status();
    let _ = tokio::time::timeout(Duration::from_secs(10), sweep).await;
}

#[cfg(not(windows))]
async fn kill_tree(child: &mut Child) {
    // 1) graceful stop of the whole process group
    if matches!(child.try_wait(), Ok(None))
        && let Some(pid) = child.id().and_then(|p| i32::try_from(p).ok())
    {
        #[cfg(unix)]
        {
            use rustix::process::{Pid, Signal, getpgid, kill_process_group};
            if let Some(pid) = Pid::from_raw(pid)
                && let Ok(group) = getpgid(Some(pid))
            {
                let _ = kill_process_group(group, Signal::TERM);
            }
        }
    }
    wait_briefly(child).await;
    // 2) the direct child itself
    if matches!(child.try_wait(), Ok(None)) {
        let _ = child.start_kill();
        wait_briefly(child).await;
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows_job {
    use std::os::windows::io::RawHandle;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };

    /// A Job Object whose member processes all die when it is closed.
    pub struct Job(HANDLE);

    // SAFETY: a job handle is a reference to a kernel object; Win32 job
    // functions may be called with it from any thread.
    unsafe impl Send for Job {}
    // SAFETY: as above; `Job` exposes no interior mutability.
    unsafe impl Sync for Job {}

    impl Job {
        pub fn kill_on_close() -> Option<Job> {
            // SAFETY: null attributes and name are documented as valid.
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle.is_null() {
                return None;
            }
            // SAFETY: the struct is plain data for which all-zero is valid.
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size =
                u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).unwrap_or(0);
            // SAFETY: `info` is a valid, correctly sized extended-limit struct
            // that outlives the call; `handle` is the job just created.
            let ok = unsafe {
                SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size,
                )
            };
            if ok == 0 {
                // SAFETY: `handle` is open and owned here.
                unsafe { CloseHandle(handle) };
                return None;
            }
            Some(Job(handle))
        }

        pub fn assign(&self, process: RawHandle) -> bool {
            // SAFETY: both handles are open; the process handle belongs to a
            // live child owned by the caller.
            unsafe { AssignProcessToJobObject(self.0, process as HANDLE) != 0 }
        }

        pub fn terminate(&self) -> bool {
            // SAFETY: `self.0` is an open job handle.
            unsafe { TerminateJobObject(self.0, 1) != 0 }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle is owned by this value and closed exactly once.
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sink_bounds_and_decodes_split_utf8() {
        let mut sink = Sink::new(3);
        let bytes = "aşb\ncd".as_bytes();
        sink.add(&bytes[..2]); // 'a' + first byte of 'ş'
        sink.add(&bytes[2..]);
        let capture = sink.finish();
        assert_eq!(capture.text, "aşb");
        assert!(capture.truncated);
        assert_eq!(capture.lines_seen, 1);
    }
}
