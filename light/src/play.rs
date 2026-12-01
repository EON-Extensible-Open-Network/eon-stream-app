// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 EON contributors
//
// Additional permission under GNU GPL version 3 section 7:
// see LICENSE-EXCEPTION.md (EON Module ABI Exception 1.0).

//! Playing one source: the light torrent profile, mpv's arguments, and the
//! loop that runs while mpv plays.
//!
//! mpv's own input is closed (the engine starts it with no stdin), so on a Pi
//! with no desktop — mpv drawing straight to the screen, the terminal behind it
//! — the keyboard still belongs to this program, and keys reach mpv as
//! commands over its IPC channel.

use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eon_stream_core::{RankedStream, StreamSource};
use eon_stream_engine::{
    MpvPlayer, PlaybackSource, PlayerOptions, RuntimeLimits, SeekMode, TorrentEngine,
    TorrentOptions, TorrentRequest,
};

use crate::device::Device;
use crate::text::Text;

const MIB: u64 = 1 << 20;

/// The light torrent profile (plan madde 2, v0.18). Thirty peers keep a 1 Mbit
/// film fed on a Pi Zero's Wi-Fi; a hundred cost memory and a single core's
/// time for nothing it can use.
#[must_use]
pub fn torrent_options(dir: &Path) -> TorrentOptions {
    TorrentOptions {
        download_dir: dir.to_path_buf(),
        peer_limit: Some(30),
        prebuffer_bytes: 4 * MIB,
        keep_files: false,
        metadata_timeout: Duration::from_secs(90),
        ..TorrentOptions::default()
    }
}

/// Two workers and two blocking threads: one core does the work either way,
/// and every thread is a stack.
pub const LIMITS: RuntimeLimits = RuntimeLimits {
    worker_threads: 2,
    blocking_threads: Some(2),
};

/// The first part of a file is kept on disk (where a film's index usually is);
/// what was played is given back to the disk this far behind the picture.
const KEEP_HEAD: u64 = 16 * MIB;
const BEHIND: u64 = 64 * MIB;

/// No desktop to draw on: a Linux console, where mpv takes the screen itself.
#[must_use]
pub fn on_console() -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none()
}

/// mpv's arguments for this device. Only options mpv has had for years, since
/// a Pi's mpv is whatever its distribution shipped, and mpv refuses to start
/// on an option it does not know.
#[must_use]
pub fn mpv_args(device: &Device, console: bool) -> Vec<String> {
    let mut args = vec![
        // The hardware decoder where there is one, software where there is not.
        "--hwdec=auto-safe".to_owned(),
        // mpv's own read-ahead, capped: the torrent engine already buffers.
        "--cache=yes".to_owned(),
        "--demuxer-max-bytes=32MiB".to_owned(),
        "--demuxer-max-back-bytes=8MiB".to_owned(),
    ];
    if console {
        // Straight to the screen through DRM/KMS: no X11, no Wayland.
        args.push("--vo=gpu".to_owned());
        args.push("--gpu-context=drm".to_owned());
    }
    if device.weak {
        // Nothing spent on looks: the cheapest scalers, no dithering.
        for arg in [
            "--scale=bilinear",
            "--dscale=bilinear",
            "--cscale=bilinear",
            "--dither-depth=no",
            "--correct-downscaling=no",
            "--sigmoid-upscaling=no",
            "--deband=no",
        ] {
            args.push(arg.to_owned());
        }
    }
    args
}

/// What is being watched, for the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watching {
    pub content_type: String,
    pub id: String,
    pub name: String,
    pub series_id: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
}

/// What the screen shows while a source starts and plays.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Finding,
    Buffering {
        have: u64,
        want: u64,
        peers: u32,
    },
    Playing {
        position: f64,
        duration: Option<f64>,
        paused: bool,
        peers: Option<u32>,
        down_bps: Option<u64>,
    },
}

/// A key pressed while playing, for mpv.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Control {
    Pause,
    Seek(f64),
    Volume(f64),
    Stop,
}

/// How playback ended: the last position and the length, for the history.
pub struct Ended {
    pub position: f64,
    pub duration: Option<f64>,
}

/// Play one source until mpv closes or [`Control::Stop`] arrives.
///
/// # Errors
///
/// A sentence for the person: the source cannot be played here, the torrent
/// would not start, or mpv would not open.
pub fn play(
    pick: &RankedStream,
    resume: Option<f64>,
    device: &Device,
    dir: &Path,
    controls: &Receiver<Control>,
    report: &dyn Fn(Status),
    text: &Text,
) -> Result<Ended, String> {
    report(Status::Finding);
    match pick.stream.source() {
        Some(StreamSource::Torrent {
            info_hash,
            file_idx,
        }) => {
            let request = TorrentRequest::from_addon(info_hash, &pick.stream.sources);
            let engine = TorrentEngine::start_with_limits(torrent_options(dir), LIMITS)
                .map_err(|e| e.to_string())?;
            let outcome = play_torrent(
                &engine,
                &request,
                file_idx.map(|i| i as usize),
                resume,
                device,
                controls,
                report,
            );
            // Nothing outlives the film: the engine goes, and with it the pieces.
            drop(engine.shutdown());
            outcome
        }
        Some(StreamSource::Direct(url)) => {
            let headers = pick
                .stream
                .request_headers()
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
            let source = PlaybackSource::Url(url.to_owned());
            watch(
                &source,
                headers,
                resume,
                device,
                controls,
                report,
                &mut |_, _| {},
            )
        }
        Some(StreamSource::External(_) | StreamSource::YouTube(_)) | None => {
            Err(text.get("light.error.browser"))
        }
    }
}

fn play_torrent(
    engine: &TorrentEngine,
    request: &TorrentRequest,
    from_addon: Option<usize>,
    resume: Option<f64>,
    device: &Device,
    controls: &Receiver<Control>,
    report: &dyn Fn(Status),
) -> Result<Ended, String> {
    let handle = engine.add(request).map_err(|e| e.to_string())?;
    let file = handle
        .choose_file(None, from_addon)
        .map_err(|e| e.to_string())?
        .clone();
    let mut stopped = false;
    engine
        .wait_for_prebuffer(
            &handle,
            file.index,
            Duration::from_secs(180),
            |have, want| {
                let peers = engine.progress(&handle).map_or(0, |p| p.peers);
                report(Status::Buffering { have, want, peers });
                if matches!(controls.try_recv(), Ok(Control::Stop)) {
                    stopped = true;
                }
                !stopped
            },
        )
        .map_err(|e| e.to_string())?;
    if stopped {
        return Ok(Ended {
            position: resume.unwrap_or(0.0),
            duration: None,
        });
    }
    let url = engine
        .stream_url(&handle, file.index)
        .map_err(|e| e.to_string())?;
    let mut last_release = Instant::now();
    let outcome = watch(
        &PlaybackSource::Url(url),
        Vec::new(),
        resume,
        device,
        controls,
        report,
        &mut |position, duration| {
            if last_release.elapsed() < Duration::from_secs(10) {
                return;
            }
            last_release = Instant::now();
            if let Some(duration) = duration.filter(|d| *d > 0.0) {
                // Where the picture is, in bytes, as a share of the file.
                let at = ((position / duration).clamp(0.0, 1.0) * file.length as f64) as u64;
                let _ = engine.release_before(
                    &handle,
                    file.index,
                    KEEP_HEAD,
                    at.saturating_sub(BEHIND),
                );
            }
        },
    );
    let _ = engine.remove(&handle, true);
    outcome
}

/// Run mpv and pass keys to it until it closes.
fn watch(
    source: &PlaybackSource,
    http_headers: Vec<(String, String)>,
    resume: Option<f64>,
    device: &Device,
    controls: &Receiver<Control>,
    report: &dyn Fn(Status),
    tick: &mut dyn FnMut(f64, Option<f64>),
) -> Result<Ended, String> {
    let options = PlayerOptions {
        mpv_path: std::env::var_os("EON_MPV_PATH").map(Into::into),
        fullscreen: true,
        title: Some("EON Stream Light".to_owned()),
        http_headers,
        start_at_secs: resume.filter(|s| *s > 5.0),
        extra_args: mpv_args(device, on_console()),
        ..PlayerOptions::default()
    };
    let mut player = MpvPlayer::launch(source, &options).map_err(|e| e.to_string())?;
    let mut paused = false;
    let mut position = resume.unwrap_or(0.0);
    let mut duration = None;
    loop {
        match controls.recv_timeout(Duration::from_millis(500)) {
            Ok(Control::Stop) => break,
            Ok(Control::Pause) => {
                paused = !paused;
                let _ = player.set_paused(paused);
            }
            Ok(Control::Seek(seconds)) => {
                let _ = player.seek(seconds, SeekMode::Relative);
            }
            Ok(Control::Volume(step)) => {
                let _ = player.command(&["add", "volume", &step.to_string()]);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if !player.is_running() {
            return Ok(Ended { position, duration });
        }
        if let Ok(Some(now)) = player.position() {
            position = now;
        }
        if duration.is_none() {
            duration = player.duration().ok().flatten();
        }
        tick(position, duration);
        report(Status::Playing {
            position,
            duration,
            paused,
            peers: None,
            down_bps: player
                .network_speed_bytes()
                .ok()
                .flatten()
                .map(|b| b as u64),
        });
    }
    let _ = player.quit();
    Ok(Ended { position, duration })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_torrent_profile_is_the_light_one() {
        let options = torrent_options(Path::new("x"));
        assert_eq!(options.peer_limit, Some(30));
        assert_eq!(options.prebuffer_bytes, 4 * MIB);
        assert!(!options.keep_files);
        assert_eq!(LIMITS.worker_threads, 2);
    }

    #[test]
    fn mpv_draws_to_the_screen_on_a_console_and_spends_nothing_on_a_pi() {
        let zero = Device::from_model(Some("Raspberry Pi Zero W Rev 1.1"), "arm");
        let args = mpv_args(&zero, true);
        assert!(args.contains(&"--gpu-context=drm".to_owned()));
        assert!(args.contains(&"--hwdec=auto-safe".to_owned()));
        assert!(args.contains(&"--scale=bilinear".to_owned()));
        let desktop = mpv_args(&Device::from_model(None, "x86_64"), false);
        assert!(!desktop
            .iter()
            .any(|a| a.contains("drm") || a.contains("bilinear")));
    }
}
