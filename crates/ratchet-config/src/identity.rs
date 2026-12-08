//! Canonical filesystem identity of a workspace: reference
//! `os.path.normcase(os.path.realpath(root))`.
//!
//! On Windows, CPython (3.12+) implements `normcase` with the Win32
//! `LCMapStringEx(LOCALE_NAME_INVARIANT, LCMAP_LOWERCASE, …)` call after
//! turning `/` into `\`. That table differs from Unicode lower-casing (it
//! leaves `İ` untouched, for one), so this module calls the same API instead
//! of approximating it: two implementations must map one folder to one key.

use std::io;
use std::path::{Path, PathBuf};

/// `os.path.realpath`: absolute, symlinks resolved, no `\\?\` prefix.
pub fn realpath(path: &Path) -> io::Result<PathBuf> {
    let canonical = std::fs::canonicalize(path)?;
    let text = canonical.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return Ok(PathBuf::from(format!(r"\\{unc}")));
    }
    Ok(match text.strip_prefix(r"\\?\") {
        Some(stripped) => PathBuf::from(stripped),
        None => canonical,
    })
}

/// `os.path.normcase`.
pub fn normcase(path: &str) -> String {
    #[cfg(windows)]
    {
        windows_case::lowercase(&path.replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}

pub fn identity_key(root: &Path) -> io::Result<String> {
    Ok(normcase(&realpath(root)?.to_string_lossy()))
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows_case {
    use windows_sys::Win32::Globalization::{LCMAP_LOWERCASE, LCMapStringEx};

    /// `LCMapStringEx` with the invariant locale (an empty locale name).
    pub fn lowercase(text: &str) -> String {
        let source: Vec<u16> = text.encode_utf16().collect();
        let Ok(source_len) = i32::try_from(source.len()) else {
            return text.to_owned();
        };
        if source_len == 0 {
            return String::new();
        }
        let invariant: [u16; 1] = [0];
        // SAFETY: `invariant` is a NUL-terminated (empty) wide string and
        // `source` is a valid buffer of `source_len` UTF-16 units; a null
        // destination with length 0 asks only for the required size.
        let needed = unsafe {
            LCMapStringEx(
                invariant.as_ptr(),
                LCMAP_LOWERCASE,
                source.as_ptr(),
                source_len,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        let Ok(capacity) = usize::try_from(needed) else {
            return text.to_owned();
        };
        if capacity == 0 {
            return text.to_owned();
        }
        let mut destination = vec![0u16; capacity];
        // SAFETY: same inputs as above; `destination` holds exactly `needed`
        // UTF-16 units, the size the first call reported.
        let written = unsafe {
            LCMapStringEx(
                invariant.as_ptr(),
                LCMAP_LOWERCASE,
                source.as_ptr(),
                source_len,
                destination.as_mut_ptr(),
                needed,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        match usize::try_from(written) {
            Ok(len) if len > 0 => String::from_utf16_lossy(&destination[..len]),
            _ => text.to_owned(),
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn normcase_matches_cpython_on_windows() {
        assert_eq!(normcase("C:/Users/İş Alanı"), "c:\\users\\İş alanı");
        assert_eq!(normcase("ÇĞÖŞÜ"), "çğöşü");
    }
}
