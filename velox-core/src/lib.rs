pub mod ai_cli;
pub mod ai_usage;
pub mod config;
pub mod focus_mods;
pub mod git;
pub mod site_mods;
pub mod ipc;
pub mod memory;
pub mod review;
pub mod storage;
pub mod t3;
pub mod workspace;
pub mod comments;

use std::path::PathBuf;

/// Returns the canonical application support directory for Velox Browser:
/// `~/Library/Application Support/VeloxBrowser` (or overridden via `VELOX_DATA_DIR`).
pub fn data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("VELOX_DATA_DIR") {
        let p = PathBuf::from(custom);
        let _ = std::fs::create_dir_all(&p);
        return p;
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let dir = PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("VeloxBrowser");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn db_path() -> PathBuf {
    data_dir().join("velox.sqlite")
}

pub fn ipc_socket_path() -> PathBuf {
    data_dir().join("ipc.sock")
}
