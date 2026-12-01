// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 EON contributors
//
// Additional permission under GNU GPL version 3 section 7:
// see LICENSE-EXCEPTION.md (EON Module ABI Exception 1.0).

//! What is kept between runs, and where.
//!
//! Beside the executable, in the same files the command line uses
//! (`eon-addons.json`, `eon-library.json`, `eon-history.json`): on a Raspberry
//! Pi both programs sit in one folder, and an addon added with either is there
//! for the other. `EON_STREAM_LIGHT_DATA` points somewhere else, for tests.

use std::fs;
use std::path::{Path, PathBuf};

use eon_stream_core::{AddonRegistry, Library, WatchHistory};

/// Where pieces go while a film plays; emptied when playback ends.
pub const PIECES: &str = "eon-torrents";

/// The folder everything is kept in.
#[must_use]
pub fn folder() -> PathBuf {
    if let Some(dir) = std::env::var_os("EON_STREAM_LIGHT_DATA") {
        return PathBuf::from(dir);
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.dir.join(name)).ok()
    }

    /// Write through a temporary file and a rename, so a power cut on a Pi
    /// (no shutdown button, people pull the plug) never leaves half a file.
    fn write(&self, name: &str, text: &str) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let part = self.dir.join(format!("{name}.part"));
        fs::write(&part, text)?;
        fs::rename(part, self.dir.join(name))
    }

    pub fn registry(&self) -> AddonRegistry {
        self.read("eon-addons.json")
            .and_then(|json| AddonRegistry::from_json(&json).ok())
            .unwrap_or_default()
    }

    pub fn save_registry(&self, registry: &AddonRegistry) -> std::io::Result<()> {
        let json = registry
            .to_json()
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        self.write("eon-addons.json", &json)
    }

    pub fn library(&self) -> Library {
        self.read("eon-library.json")
            .and_then(|json| Library::from_json(&json).ok())
            .unwrap_or_default()
    }

    pub fn save_library(&self, library: &Library) -> std::io::Result<()> {
        let json = library
            .to_json()
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        self.write("eon-library.json", &json)
    }

    pub fn history(&self) -> WatchHistory {
        self.read("eon-history.json")
            .and_then(|json| WatchHistory::from_json(&json).ok())
            .unwrap_or_default()
    }

    pub fn save_history(&self, history: &WatchHistory) -> std::io::Result<()> {
        let json = history
            .to_json()
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        self.write("eon-history.json", &json)
    }
}

/// Seconds since 1970, for library and history entries.
#[must_use]
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_comes_back() {
        let dir = std::env::temp_dir().join(format!("eon-light-store-{}", std::process::id()));
        let store = Store::new(dir.clone());
        assert_eq!(store.registry().len(), 0);
        let mut library = Library::new();
        let film: eon_stream_core::MetaPreview =
            serde_json::from_str(r#"{"id":"tt0000001","type":"movie","name":"A Film"}"#)
                .expect("a preview parses");
        library.save_preview(&film, None, 1);
        assert!(store.save_library(&library).is_ok());
        assert_eq!(store.library().len(), 1);
        assert!(!dir.join("eon-library.json.part").exists());
        let _ = fs::remove_dir_all(dir);
    }
}
