//! Workspace layout, project discovery, `ratchet.yaml` loading and
//! validation (reference `ratchet.context`).

pub mod config;
pub mod discovery;
pub mod identity;
pub mod layout;
pub mod protocols;
pub mod yaml;

pub use config::{ConfigError, RatchetConfig, load_config};
pub use discovery::{ProjectProfile, discover_profile};
pub use identity::identity_key;
pub use layout::WorkspaceLayout;

/// Python `Path.write_text(content, encoding="utf-8")`: text mode, so every
/// `\n` becomes the platform line separator (`\r\n` on Windows). The
/// reference writes `ratchet.yaml` and `profile.yaml` this way.
pub fn write_text(path: &std::path::Path, content: &str) -> std::io::Result<()> {
    if cfg!(windows) {
        std::fs::write(path, content.replace('\n', "\r\n"))
    } else {
        std::fs::write(path, content)
    }
}
