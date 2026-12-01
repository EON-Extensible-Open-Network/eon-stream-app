// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 EON contributors
//
// Additional permission under GNU GPL version 3 section 7:
// see LICENSE-EXCEPTION.md (EON Module ABI Exception 1.0).

//! What this machine can play without dropping frames, and how a source fits.
//!
//! A Raspberry Pi decodes H.264 in hardware on every model; HEVC only from the
//! Pi 4. A Pi Zero handed an x265 file plays it at a few frames a second, which
//! looks exactly like a broken stream. So sources are ordered by what the device
//! can decode, before anything else — and nothing is hidden: a heavy source
//! stays in the list, marked, for the person who knows better.

use eon_stream_core::{Codec, Resolution, StreamFacts};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// What the person is told this machine is.
    pub name: String,
    /// HEVC decodes in hardware here.
    pub hevc: bool,
    /// AV1 and VP9 decode fast enough here.
    pub modern_codecs: bool,
    /// The largest picture worth asking for.
    pub max: Resolution,
    /// A weak machine: mpv is told to spend nothing on looks.
    pub weak: bool,
}

impl Device {
    /// Read the machine: on Linux the board's model, elsewhere a desktop.
    #[must_use]
    pub fn detect() -> Self {
        let model = std::fs::read_to_string("/proc/device-tree/model").ok();
        Self::from_model(model.as_deref(), std::env::consts::ARCH)
    }

    /// The rule, apart from reading the machine, so it can be tested.
    #[must_use]
    pub fn from_model(model: Option<&str>, arch: &str) -> Self {
        let model = model.map(|m| m.trim_end_matches('\0').trim().to_owned());
        if let Some(name) = model.as_deref().filter(|m| m.starts_with("Raspberry Pi")) {
            let newer = [
                "Raspberry Pi 4",
                "Raspberry Pi 5",
                "Raspberry Pi 400",
                "Raspberry Pi 500",
            ]
            .iter()
            .any(|m| name.starts_with(m))
                || name.contains("Compute Module 4")
                || name.contains("Compute Module 5");
            return Self {
                name: name.to_owned(),
                hevc: newer,
                modern_codecs: false,
                max: if newer {
                    Resolution::UltraHd
                } else {
                    Resolution::FullHd
                },
                weak: !newer,
            };
        }
        if arch == "arm" {
            // A 32-bit ARM board that is not a Pi: assume the least.
            return Self {
                name: model.unwrap_or_else(|| "32-bit ARM".to_owned()),
                hevc: false,
                modern_codecs: false,
                max: Resolution::FullHd,
                weak: true,
            };
        }
        Self {
            name: model.unwrap_or_else(|| "this computer".to_owned()),
            hevc: true,
            modern_codecs: true,
            max: Resolution::UltraHd,
            weak: false,
        }
    }

    /// Whether a source plays smoothly here, and if not, why.
    #[must_use]
    pub fn fit(&self, facts: &StreamFacts) -> Fit {
        let too_big = facts.resolution.is_some_and(|r| r > self.max);
        let codec = match facts.codec {
            Codec::H265 if !self.hevc => Some("HEVC"),
            Codec::Av1 if !self.modern_codecs => Some("AV1"),
            Codec::Vp9 if !self.modern_codecs => Some("VP9"),
            _ => None,
        };
        match (codec, too_big) {
            (None, false) => Fit::Good,
            (Some(codec), false) => Fit::Heavy(codec.to_owned()),
            (None, true) => Fit::Heavy(resolution_label(facts.resolution)),
            (Some(codec), true) => {
                Fit::Heavy(format!("{codec}, {}", resolution_label(facts.resolution)))
            }
        }
    }
}

fn resolution_label(resolution: Option<Resolution>) -> String {
    match resolution {
        Some(Resolution::UltraHd) => "4K".to_owned(),
        Some(Resolution::QuadHd) => "1440p".to_owned(),
        Some(Resolution::FullHd) => "1080p".to_owned(),
        Some(Resolution::Hd) => "720p".to_owned(),
        _ => "low".to_owned(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fit {
    Good,
    /// Plays badly here; the reason is shown beside it.
    Heavy(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(codec: Codec, resolution: Resolution) -> StreamFacts {
        StreamFacts {
            resolution: Some(resolution),
            dynamic_range: eon_stream_core::DynamicRange::Sdr,
            codec,
            size_bytes: None,
            seeders: None,
            audio_languages: Vec::new(),
            has_subtitles: false,
            needs_headers: false,
            addon_rank: 0,
        }
    }

    #[test]
    fn a_pi_zero_plays_h264_up_to_1080p_and_nothing_heavier() {
        let zero = Device::from_model(Some("Raspberry Pi Zero W Rev 1.1\0"), "arm");
        assert!(zero.weak && !zero.hevc);
        assert_eq!(zero.name, "Raspberry Pi Zero W Rev 1.1");
        assert_eq!(zero.fit(&facts(Codec::H264, Resolution::FullHd)), Fit::Good);
        assert_eq!(
            zero.fit(&facts(Codec::H265, Resolution::FullHd)),
            Fit::Heavy("HEVC".into())
        );
        assert_eq!(
            zero.fit(&facts(Codec::H264, Resolution::UltraHd)),
            Fit::Heavy("4K".into())
        );
    }

    #[test]
    fn a_pi_4_decodes_hevc_and_4k() {
        let four = Device::from_model(Some("Raspberry Pi 4 Model B Rev 1.4"), "aarch64");
        assert!(four.hevc && !four.weak);
        assert_eq!(
            four.fit(&facts(Codec::H265, Resolution::UltraHd)),
            Fit::Good
        );
        assert_eq!(
            four.fit(&facts(Codec::Av1, Resolution::FullHd)),
            Fit::Heavy("AV1".into())
        );
    }

    #[test]
    fn a_desktop_plays_everything() {
        let pc = Device::from_model(None, "x86_64");
        assert_eq!(pc.fit(&facts(Codec::Av1, Resolution::UltraHd)), Fit::Good);
    }
}
