// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 EON contributors
//
// Additional permission under GNU GPL version 3 section 7:
// see LICENSE-EXCEPTION.md (EON Module ABI Exception 1.0).

//! `eon-stream-light --selftest <report>`: what a machine can check, written
//! as one line per check and a last line `ok` or `failed`. CI runs it on every
//! build, the ARMv6 one under QEMU on a Pi Zero's processor, so a check that
//! needs a screen, a network or mpv does not belong here.

use std::fmt::Write as _;
use std::path::Path;

use ratatui::backend::TestBackend;
use ratatui::Terminal;

use eon_stream_core::{rank, AddonRegistry, RankingPreferences, Stream};
use eon_stream_engine::TorrentEngine;

use crate::app::{order, App, Key, View};
use crate::device::{Device, Fit};
use crate::play::{self, Status, Watching};
use crate::store::Store;
use crate::text::Text;
use crate::ui;

/// Light's own memory with the menus up, and while the torrent engine runs.
const MENU_BUDGET_MB: u64 = 32;
const STREAM_BUDGET_MB: u64 = 64;

/// An addon whose address carries a secret, as configured addons often do.
const SECRET: &str = "s3cret-token-do-not-show";

struct Report {
    text: String,
    failed: usize,
}

impl Report {
    fn check(&mut self, name: &str, result: Result<String, String>) {
        match result {
            Ok(detail) if detail.is_empty() => {
                let _ = writeln!(self.text, "ok    {name}");
            }
            Ok(detail) => {
                let _ = writeln!(self.text, "ok    {name}: {detail}");
            }
            Err(why) => {
                self.failed += 1;
                let _ = writeln!(self.text, "FAIL  {name}: {why}");
            }
        }
    }
}

/// Run every check; `true` when all passed.
pub fn run(report_path: &Path) -> bool {
    let mut report = Report {
        text: format!(
            "EON Stream Light {} self-test ({} {})\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
        failed: 0,
    };

    report.check("device rules", device_rules());
    report.check("light torrent profile", torrent_profile());
    report.check("mpv arguments", mpv_arguments());
    report.check("sources in device order", source_order());
    report.check("saved state round-trips", round_trip());
    report.check("screens draw at 80x24 and 40x12", screens());
    report.check("no addon address on any screen", no_address());
    report.check("keys while playing reach mpv", playing_keys());
    report.check("Turkish screens", turkish());
    report.check("memory with the menus up", within(MENU_BUDGET_MB, "menus"));
    report.check("engine on the light profile", engine());

    report.text.push_str(if report.failed == 0 {
        "ok\n"
    } else {
        "failed\n"
    });
    let _ = std::fs::write(report_path, &report.text);
    print!("{}", report.text);
    report.failed == 0
}

fn ensure(condition: bool, why: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(why.to_owned())
    }
}

fn device_rules() -> Result<String, String> {
    let zero = Device::from_model(Some("Raspberry Pi Zero W Rev 1.1"), "arm");
    ensure(
        zero.weak && !zero.hevc,
        "a Pi Zero must count as weak, without HEVC",
    )?;
    let four = Device::from_model(Some("Raspberry Pi 4 Model B Rev 1.5"), "aarch64");
    ensure(four.hevc && !four.weak, "a Pi 4 decodes HEVC")?;
    let here = Device::detect();
    Ok(format!("this machine reads as {}", here.name))
}

fn torrent_profile() -> Result<String, String> {
    let options = play::torrent_options(Path::new("."));
    ensure(options.peer_limit == Some(30), "30 peers")?;
    ensure(options.prebuffer_bytes == 4 << 20, "a 4 MiB pre-buffer")?;
    ensure(!options.keep_files, "pieces are not kept")?;
    ensure(play::LIMITS.worker_threads == 2, "two workers")?;
    Ok(String::new())
}

fn mpv_arguments() -> Result<String, String> {
    let zero = Device::from_model(Some("Raspberry Pi Zero W Rev 1.1"), "arm");
    let console = play::mpv_args(&zero, true);
    ensure(
        console.iter().any(|a| a == "--gpu-context=drm"),
        "on a console mpv draws through DRM",
    )?;
    ensure(
        console.iter().any(|a| a == "--hwdec=auto-safe"),
        "hardware decoding is asked for",
    )?;
    let desktop = play::mpv_args(&Device::from_model(None, "x86_64"), false);
    ensure(
        !desktop.iter().any(|a| a.contains("drm")),
        "a desktop is not told to use DRM",
    )?;
    Ok(format!("{} on a Pi Zero's console", console.len()))
}

fn sources() -> Vec<eon_stream_core::RankedStream> {
    let streams: Vec<Stream> = serde_json::from_str(
        r#"[
            {"name": "EON test", "title": "Film 2160p x265 HDR", "infoHash": "1111111111111111111111111111111111111111"},
            {"name": "EON test", "title": "Film 1080p HEVC", "infoHash": "2222222222222222222222222222222222222222"},
            {"name": "EON test", "title": "Film 1080p x264", "infoHash": "3333333333333333333333333333333333333333"},
            {"name": "EON test", "title": "Film 720p x264", "infoHash": "4444444444444444444444444444444444444444"}
        ]"#,
    )
    .unwrap_or_default();
    rank(
        &[("test".to_owned(), streams)],
        &RankingPreferences::default(),
    )
}

fn source_order() -> Result<String, String> {
    let ranked = sources();
    ensure(ranked.len() == 4, "four sources ranked")?;
    let zero = Device::from_model(Some("Raspberry Pi Zero W Rev 1.1"), "arm");
    let rows = order(ranked, &zero);
    ensure(
        rows[0].fit == Fit::Good,
        "a playable source comes first on a Pi Zero",
    )?;
    ensure(
        rows.iter().filter(|r| r.fit != Fit::Good).count() == 2,
        "the 4K and the HEVC source are marked heavy, not hidden",
    )?;
    ensure(
        rows.last().is_some_and(|r| r.fit != Fit::Good),
        "heavy sources sink to the bottom",
    )?;
    Ok(String::new())
}

fn scratch(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("eon-light-selftest-{name}-{}", std::process::id()))
}

fn round_trip() -> Result<String, String> {
    let dir = scratch("store");
    let store = Store::new(dir.clone());
    let registry = registry_with_secret()?;
    store.save_registry(&registry).map_err(|e| e.to_string())?;
    let back = store.registry();
    let _ = std::fs::remove_dir_all(&dir);
    ensure(back.len() == 1, "the addon comes back")?;
    Ok(String::new())
}

fn registry_with_secret() -> Result<AddonRegistry, String> {
    let json = format!(
        r#"{{"addons":[{{"address":"https://example.invalid/{SECRET}/manifest.json",
        "manifest":{{"id":"org.eon.selftest","version":"1.0.0","name":"Self-test addon",
        "resources":["catalog","stream"],"types":["movie"],
        "catalogs":[{{"type":"movie","id":"top","name":"Top"}}]}}}}]}}"#
    );
    AddonRegistry::from_json(&json).map_err(|e| e.to_string())
}

fn render(app: &App, width: u16, height: u16) -> Result<String, String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).map_err(|e| e.to_string())?;
    terminal
        .draw(|frame| ui::draw(frame, app))
        .map_err(|e| e.to_string())?;
    let buffer = terminal.backend().buffer();
    Ok(buffer
        .content()
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect())
}

/// One app on every screen, in turn.
fn every_screen() -> Result<Vec<App>, String> {
    let device = Device::from_model(Some("Raspberry Pi Zero W Rev 1.1"), "arm");
    let watching = Watching {
        content_type: "movie".into(),
        id: "tt0000001".into(),
        name: "A Film".into(),
        series_id: None,
        season: None,
        episode: None,
    };
    let mut apps = Vec::new();
    for n in 0..6 {
        let mut app = App::new(device.clone(), None, Text::new("en"));
        app.registry = registry_with_secret()?;
        match n {
            0 => {}
            1 => app.stack.push(View::Search {
                query: "matrix".into(),
            }),
            2 => app.stack.push(View::Sources {
                watching: watching.clone(),
                rows: order(sources(), &device),
                cursor: 1,
            }),
            3 => app.stack.push(View::Playing {
                watching: watching.clone(),
                status: Some(Status::Buffering {
                    have: 2 << 20,
                    want: 4 << 20,
                    peers: 7,
                }),
            }),
            4 => app.stack.push(View::Addons {
                cursor: 0,
                adding: None,
            }),
            _ => app.stack.push(View::Playing {
                watching: watching.clone(),
                status: Some(Status::Playing {
                    position: 754.0,
                    duration: Some(5400.0),
                    paused: true,
                    peers: None,
                    down_bps: Some(180_000),
                }),
            }),
        }
        apps.push(app);
    }
    Ok(apps)
}

fn screens() -> Result<String, String> {
    let mut drawn = 0;
    for app in every_screen()? {
        for (w, h) in [(80, 24), (40, 12)] {
            let text = render(&app, w, h)?;
            ensure(!text.trim().is_empty(), "a screen drew nothing")?;
            drawn += 1;
        }
    }
    let home = render(&every_screen()?[0], 80, 24)?;
    ensure(
        home.contains("Top"),
        "the addon's catalogue is on the home screen",
    )?;
    let playing = render(&every_screen()?[5], 80, 24)?;
    ensure(
        playing.contains("12:34"),
        "the position is shown while playing",
    )?;
    Ok(format!("{drawn} screens"))
}

fn no_address() -> Result<String, String> {
    for app in every_screen()? {
        let text = render(&app, 200, 50)?;
        ensure(
            !text.contains(SECRET),
            "an addon's address reached the screen",
        )?;
        ensure(
            !text.contains("example.invalid"),
            "an addon's host reached the screen",
        )?;
    }
    Ok(String::new())
}

fn turkish() -> Result<String, String> {
    let mut app = every_screen()?.remove(0);
    app.text = Text::new("tr");
    let home = render(&app, 80, 24)?;
    ensure(home.contains("Ara"), "the home screen reads in Turkish")?;
    ensure(home.contains("Eklentiler"), "the addons line is Turkish")?;
    Ok(String::new())
}

fn playing_keys() -> Result<String, String> {
    let mut app = every_screen()?.remove(3);
    let effects = app.key(Key::Char(' '));
    ensure(
        matches!(
            effects.first(),
            Some(crate::app::Effect::Control(play::Control::Pause))
        ),
        "space pauses",
    )?;
    let effects = app.key(Key::Back);
    ensure(
        matches!(
            effects.first(),
            Some(crate::app::Effect::Control(play::Control::Stop))
        ),
        "Esc stops",
    )?;
    Ok(String::new())
}

/// Resident memory of this process, in MiB, where the system says.
pub fn resident_mb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024)
}

fn within(budget: u64, what: &str) -> Result<String, String> {
    // Under QEMU's user-mode emulation the number includes QEMU's own code
    // cache, so it is reported, not held to the budget; the native Linux
    // builds (x86_64 and ARM64) are where the budget is enforced.
    if std::env::var_os("EON_LIGHT_EMULATED").is_some() {
        return Ok(resident_mb().map_or_else(
            || "not measured on this system".to_owned(),
            |mb| format!("{mb} MB including the emulator, not held to the budget"),
        ));
    }
    match resident_mb() {
        Some(mb) if mb <= budget => Ok(format!("{mb} MB of {budget}")),
        Some(mb) => Err(format!(
            "{mb} MB with the {what}, over the {budget} MB budget"
        )),
        None => Ok("not measured on this system".to_owned()),
    }
}

fn engine() -> Result<String, String> {
    let dir = scratch("pieces");
    let engine = TorrentEngine::start_with_limits(play::torrent_options(&dir), play::LIMITS)
        .map_err(|e| e.to_string())?;
    ensure(
        engine.server_address().ip().is_loopback(),
        "the stream server is on loopback only",
    )?;
    let memory = within(STREAM_BUDGET_MB, "torrent engine running");
    drop(engine.shutdown());
    let _ = std::fs::remove_dir_all(&dir);
    memory
}
