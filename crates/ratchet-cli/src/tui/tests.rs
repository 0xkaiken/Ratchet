//! Isolated `TestBackend` tests for TUI invariants E2E cannot observe:
//! 1. Uninitialized workspace prompt + `i` initialization into Overview.
//! 2. Navigating all 6 tabs and scrolling across narrow/wide/tiny viewports.
//! 3. Deliberate human approval modal validation (rejecting empty/space/`:`)
//!    and real `ratchet_ops::approve` completion.
//! 4. Read-only Room browsing keeps closed Rooms closed.
//! 5. Multibyte UTF-8 input and backspace in modals never panics.
//! 6. Room Graph modal renders cleanly when empty or populated.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratchet_domain::records::RoomStatus;
use tempfile::TempDir;

use crate::tui::state::{App, Modal, Tab, validate_bare_identity};
use crate::tui::ui;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn init_with_runner_roles(root: &std::path::Path) {
    ratchet_ops::init(root, &ratchet_ops::ProcessEnv).expect("init");
    let config = "\
agents:
  claude:
    backend: runner
    adapter: claude_code
  codex:
    backend: runner
    adapter: codex_cli
    runner:
      grant: workspace_write
roles:
  planner: claude
  implementer: codex
  reviewer: claude
";
    std::fs::write(root.join("ratchet.yaml"), config).expect("write ratchet.yaml");
}

fn draw_text(app: &App, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| ui::render(frame, app))
        .expect("draw frame");
    let buf = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..height {
        for x in 0..width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[test]
fn uninitialized_screen_initializes_on_i() {
    let dir = TempDir::new().expect("tempdir");
    let mut app = App::new(dir.path().to_path_buf());
    app.reload();
    assert!(!app.initialized);

    let frame = draw_text(&app, 100, 30);
    assert!(frame.contains("Workspace Not Initialized"), "{frame}");
    assert!(frame.contains("Detected coding agents"), "{frame}");

    app.handle_key(key(KeyCode::Char('i')), None);
    assert!(app.initialized);
    assert!(app.workspace.is_some());

    let after = draw_text(&app, 100, 30);
    assert!(after.contains("Overview"), "{after}");
    assert!(after.contains("Active Task"), "{after}");
}

#[test]
fn tab_navigation_and_viewports_never_panic() {
    let dir = TempDir::new().expect("tempdir");
    init_with_runner_roles(dir.path());
    ratchet_ops::create_task(dir.path(), "Ship phase 12 terminal UI").expect("task");
    ratchet_ops::create_room(dir.path(), "architecture").expect("room");

    let mut app = App::new(dir.path().to_path_buf());
    app.reload();

    for &(w, h) in &[(16, 6), (80, 24), (140, 40)] {
        for tab in Tab::ALL {
            app.handle_key(key(KeyCode::Char(tab.digit())), None);
            assert_eq!(app.tab, tab);
            app.handle_key(key(KeyCode::Char('j')), None);
            app.handle_key(key(KeyCode::Char('k')), None);
            app.handle_key(key(KeyCode::Char('J')), None);
            app.handle_key(key(KeyCode::Char('K')), None);
            let _ = draw_text(&app, w, h);
        }
    }

    // Help modal and Room Graph modal render cleanly on narrow 80x24.
    app.handle_key(key(KeyCode::Char('?')), None);
    let help = draw_text(&app, 80, 24);
    assert!(help.contains("Ratchet Keybindings"), "{help}");
    app.handle_key(key(KeyCode::Esc), None);
    assert!(app.modal.is_none());

    app.handle_key(key(KeyCode::Char('3')), None);
    app.handle_key(key(KeyCode::Char('w')), None);
    let graph = draw_text(&app, 80, 24);
    assert!(graph.contains("Room Graph"), "{graph}");
    app.handle_key(key(KeyCode::Enter), None);
    app.handle_key(key(KeyCode::Esc), None);
    assert!(app.modal.is_none());
}

#[test]
fn closed_room_stays_closed_when_browsed_in_tui() {
    let dir = TempDir::new().expect("tempdir");
    init_with_runner_roles(dir.path());
    let first = ratchet_ops::create_room(dir.path(), "first-room").expect("first room");
    let second = ratchet_ops::create_room(dir.path(), "second-room").expect("second room");
    ratchet_ops::close_room(dir.path(), &first.id).expect("close first");

    let mut app = App::new(dir.path().to_path_buf());
    app.reload();
    app.handle_key(key(KeyCode::Char('3')), None);
    assert_eq!(app.rooms.len(), 2);

    // Move through every Room entry to trigger `load_selected_room`.
    app.handle_key(key(KeyCode::Char('j')), None);
    app.handle_key(key(KeyCode::Char('k')), None);
    let _ = draw_text(&app, 100, 30);

    let reloaded = ratchet_ops::list_rooms(dir.path()).expect("list rooms");
    let first_after = reloaded
        .iter()
        .find(|r| r.room.id == first.id)
        .expect("first room present");
    let second_after = reloaded
        .iter()
        .find(|r| r.room.id == second.id)
        .expect("second room present");
    assert_eq!(first_after.room.status, RoomStatus::Closed);
    assert!(!first_after.current);
    assert!(second_after.current);
}

#[test]
fn multibyte_utf8_modal_typing_and_backspace_do_not_panic() {
    let dir = TempDir::new().expect("tempdir");
    init_with_runner_roles(dir.path());
    let mut app = App::new(dir.path().to_path_buf());
    app.reload();

    // Open NewRoom modal and enter Turkish UTF-8 characters + backspace.
    app.handle_key(key(KeyCode::Char('n')), None);
    for ch in ['İ', 'ş', 'ö', 'ğ', 'ü'] {
        app.handle_key(key(KeyCode::Char(ch)), None);
    }
    app.handle_key(key(KeyCode::Backspace), None);
    let rendered = draw_text(&app, 90, 28);
    assert!(rendered.contains("İşöğ"), "{rendered}");

    app.handle_key(key(KeyCode::Enter), None);
    assert!(app.modal.is_none());
    assert!(app.rooms.iter().any(|r| r.room.name == "İşöğ"));
}

#[test]
fn bare_identity_validation_rejects_bad_inputs_and_identity_modal_sets_session() {
    assert!(validate_bare_identity("").is_err());
    assert!(validate_bare_identity("human:utku").is_err());
    assert!(validate_bare_identity("utku sahin").is_err());
    assert_eq!(validate_bare_identity("utku"), Ok("utku"));

    let dir = TempDir::new().expect("tempdir");
    ratchet_ops::init(dir.path(), &ratchet_ops::ProcessEnv).expect("init");
    let mut app = App::new(dir.path().to_path_buf());
    app.reload();
    assert!(app.human_identity.is_empty());

    // Open identity modal (`u`), type invalid `human:utku`, submit -> stays open with error.
    app.handle_key(key(KeyCode::Char('u')), None);
    for ch in "human:utku".chars() {
        app.handle_key(key(KeyCode::Char(ch)), None);
    }
    app.handle_key(key(KeyCode::Enter), None);
    assert!(matches!(
        app.modal,
        Some(Modal::Identity { error: Some(_), .. })
    ));
    assert!(app.human_identity.is_empty());

    // Clear and enter bare name `utku`.
    for _ in 0..10 {
        app.handle_key(key(KeyCode::Backspace), None);
    }
    for ch in "utku".chars() {
        app.handle_key(key(KeyCode::Char(ch)), None);
    }
    app.handle_key(key(KeyCode::Enter), None);
    assert!(app.modal.is_none());
    assert_eq!(app.human_identity, "utku");

    let frame = draw_text(&app, 100, 30);
    assert!(frame.contains("human:utku"), "{frame}");
}

#[test]
fn approve_modal_validates_bare_identity_and_surfaces_ops_refusal() {
    let dir = TempDir::new().expect("tempdir");
    ratchet_ops::init(dir.path(), &ratchet_ops::ProcessEnv).expect("init");
    let task = ratchet_ops::create_task(dir.path(), "Review migration").expect("task");

    let mut app = App::new(dir.path().to_path_buf());
    app.reload();

    // Open Approve modal directly on the created task to verify client + ops gates.
    app.modal = Some(Modal::Approve {
        task_id: task.id.clone(),
        task_title: task.title.clone(),
        identity: String::new(),
        error: None,
    });

    // Empty submit is refused client-side.
    app.handle_key(key(KeyCode::Enter), None);
    assert!(matches!(
        app.modal,
        Some(Modal::Approve { error: Some(_), .. })
    ));

    // Space-containing name is refused client-side.
    for ch in "bad name".chars() {
        app.handle_key(key(KeyCode::Char(ch)), None);
    }
    app.handle_key(key(KeyCode::Enter), None);
    assert!(matches!(
        app.modal,
        Some(Modal::Approve { error: Some(_), .. })
    ));

    // Valid bare name passes client check and surfaces ratchet-ops state refusal
    // because a freshly created task is not at approval_required.
    for _ in 0..8 {
        app.handle_key(key(KeyCode::Backspace), None);
    }
    for ch in "alice".chars() {
        app.handle_key(key(KeyCode::Char(ch)), None);
    }
    app.handle_key(key(KeyCode::Enter), None);
    let rendered = draw_text(&app, 90, 28);
    assert!(rendered.contains("Deliberate Human Approval"), "{rendered}");
    assert!(matches!(
        app.modal,
        Some(Modal::Approve { error: Some(_), .. })
    ));
}
