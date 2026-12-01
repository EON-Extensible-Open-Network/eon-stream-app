// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 EON contributors
//
// Additional permission under GNU GPL version 3 section 7:
// see LICENSE-EXCEPTION.md (EON Module ABI Exception 1.0).

//! The words on the screen, from the core's catalogues (`light.*` keys), in
//! English and Turkish. Raspberry Pi OS's console font (Lat15) carries the
//! Turkish letters, so a Pi with no desktop reads them too.

use std::path::Path;

use eon_stream_core::{Messages, Settings};

#[derive(Clone)]
pub struct Text {
    messages: Option<Messages>,
}

impl Text {
    pub fn new(locale: &str) -> Self {
        let messages = Messages::for_locale(locale)
            .or_else(|_| Messages::for_locale("en"))
            .ok();
        Self { messages }
    }

    pub fn get(&self, key: &str) -> String {
        self.messages
            .as_ref()
            .map_or_else(|| key.to_owned(), |m| m.get(key).to_owned())
    }

    pub fn f(&self, key: &str, arguments: &[&str]) -> String {
        self.messages
            .as_ref()
            .map_or_else(|| key.to_owned(), |m| m.format(key, arguments))
    }
}

/// Which language: the one set in `eon-settings.json` (shared with the command
/// line, `set language tr`), else the system's (`LC_ALL`, `LC_MESSAGES`,
/// `LANG`, as a Linux console has them), else English.
pub fn locale(dir: &Path) -> String {
    let chosen = std::fs::read_to_string(dir.join("eon-settings.json"))
        .ok()
        .and_then(|text| Settings::parse(&text).ok())
        .map(|settings| settings.language)
        .filter(|language| !language.is_empty());
    if let Some(language) = chosen {
        return language;
    }
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty() && value != "C" && value != "POSIX")
        .map_or_else(|| "en".to_owned(), |value| from_posix(&value))
}

/// `tr_TR.UTF-8` → `tr-TR`.
fn from_posix(value: &str) -> String {
    value
        .split(['.', '@'])
        .next()
        .unwrap_or(value)
        .replace('_', "-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_console_locale_becomes_a_language() {
        assert_eq!(from_posix("tr_TR.UTF-8"), "tr-TR");
        assert_eq!(from_posix("en_GB@euro"), "en-GB");
        assert_eq!(Text::new("tr-TR").get("light.search"), "Ara");
        assert_eq!(Text::new("xx").get("light.search"), "Search");
    }
}
