// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 EON contributors
//
// Additional permission under GNU GPL version 3 section 7:
// see LICENSE-EXCEPTION.md (EON Module ABI Exception 1.0).

//! EON Stream Light: EON Stream for weak machines, down to a Raspberry Pi Zero
//! (plan madde 2, v0.18; `eon-docs/stream/light.md`).
//!
//! The same core and engine as the window and the command line, with a
//! terminal interface instead of a web view: no GUI toolkit, no GPU, runs on a
//! Linux console with no desktop and over SSH. mpv plays, with hardware
//! decoding, and on a console draws straight to the screen.

mod app;
mod device;
mod http;
mod play;
mod selftest;
mod store;
mod text;
mod ui;
mod work;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};

use crate::app::{App, Effect, Key};
use crate::device::Device;
use crate::store::{Store, PIECES};
use crate::work::Worker;

const HELP: &str = "\
EON Stream Light — EON Stream for weak machines, down to a Raspberry Pi Zero.

Usage:
  eon-stream-light                     open the menus
  eon-stream-light --selftest <file>   check what a machine can check, write a report
  eon-stream-light --version

Keys: arrows move, Enter opens, Esc goes back, / searches, q quits.
Needs mpv (on Raspberry Pi OS: sudo apt install mpv).
Settings, addons, library and history are kept beside this program.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            println!("EON Stream Light {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--help" | "-h") => {
            println!("{HELP}");
            ExitCode::SUCCESS
        }
        Some("--selftest") => {
            let report = args
                .get(1)
                .map_or_else(|| PathBuf::from("selftest.txt"), PathBuf::from);
            if selftest::run(&report) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some(other) => {
            eprintln!("Unknown argument {other}. Try --help.");
            ExitCode::from(2)
        }
        None => match run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("EON Stream Light: {e}");
                ExitCode::FAILURE
            }
        },
    }
}

fn run() -> std::io::Result<()> {
    let device = Device::detect();
    let store = Store::new(store::folder());
    let pieces = store.dir().join(PIECES);
    let text = text::Text::new(&text::locale(store.dir()));
    let worker = Worker::start(device.clone(), pieces, text.clone());
    let mut app = App::new(device, Some(store), text);

    // Puts the terminal back as it was on the way out, panic included.
    let mut terminal = ratatui::init();
    let outcome = (|| -> std::io::Result<()> {
        while !app.quit {
            terminal.draw(|frame| ui::draw(frame, &app))?;
            // A quarter second: often enough for progress to move, rare enough
            // that an idle menu costs a single core nothing.
            if event::poll(Duration::from_millis(250))? {
                if let Event::Key(press) = event::read()? {
                    if press.kind == KeyEventKind::Press {
                        if press.code == KeyCode::Char('c')
                            && press.modifiers.contains(KeyModifiers::CONTROL)
                        {
                            break;
                        }
                        if let Some(key) = translate(press.code) {
                            let effects = app.key(key);
                            send(&worker, &app, effects);
                        }
                    }
                }
            }
            while let Ok(done) = worker.done.try_recv() {
                let effects = app.done(done);
                send(&worker, &app, effects);
            }
        }
        Ok(())
    })();
    ratatui::restore();
    outcome
}

fn send(worker: &Worker, app: &App, effects: Vec<Effect>) {
    for effect in effects {
        match effect {
            Effect::Job(job) => worker.send(job, app.registry.clone()),
            Effect::Control(control) => worker.control(control),
        }
    }
}

fn translate(code: KeyCode) -> Option<Key> {
    Some(match code {
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Back,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Char(c) => Key::Char(c),
        _ => return None,
    })
}
