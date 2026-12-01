// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 EON contributors
//
// Additional permission under GNU GPL version 3 section 7:
// see LICENSE-EXCEPTION.md (EON Module ABI Exception 1.0).

//! One thread that does everything slow — addons over the network, the torrent,
//! mpv — so the screen never freezes. One job at a time: a single-core board
//! gains nothing from doing two, and it keeps memory flat.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

use eon_stream_core::{
    rank, AddonClient, AddonRegistry, Meta, MetaPreview, RankedStream, RankingPreferences,
};

use crate::device::Device;
use crate::http::Http;
use crate::play::{self, Control, Ended, Status, Watching};
use crate::text::Text;

pub enum Job {
    Catalog {
        addon_id: String,
        content_type: String,
        catalog_id: String,
        heading: String,
    },
    Search {
        query: String,
    },
    Meta {
        content_type: String,
        id: String,
        name: String,
    },
    Streams {
        watching: Watching,
    },
    Install {
        address: String,
    },
    Play {
        pick: Box<RankedStream>,
        watching: Watching,
        resume: Option<f64>,
    },
}

pub enum Done {
    Titles {
        heading: String,
        items: Vec<MetaPreview>,
        failed: usize,
    },
    Meta {
        meta: Option<Box<Meta>>,
        content_type: String,
        id: String,
        name: String,
    },
    Sources {
        watching: Watching,
        sources: Vec<RankedStream>,
        failed: usize,
    },
    Installed(Result<AddonRegistry, String>),
    Status(Status),
    Ended {
        watching: Watching,
        outcome: Result<Ended, String>,
    },
    Failed(String),
}

pub struct Worker {
    jobs: Sender<(Job, AddonRegistry)>,
    controls: Sender<Control>,
    pub done: Receiver<Done>,
}

impl Worker {
    pub fn start(device: Device, pieces: PathBuf, text: Text) -> Self {
        let (jobs, job_rx) = channel::<(Job, AddonRegistry)>();
        let (controls, control_rx) = channel::<Control>();
        let (done_tx, done) = channel::<Done>();
        // A stack is address space until it is touched, so 1 MiB costs a Pi
        // nothing it does not use; TLS handshakes and JSON want some of it.
        let _ = std::thread::Builder::new()
            .name("eon-light-work".to_owned())
            .stack_size(1024 * 1024)
            .spawn(move || run(&job_rx, &control_rx, &done_tx, &device, &pieces, &text));
        Self {
            jobs,
            controls,
            done,
        }
    }

    pub fn send(&self, job: Job, registry: AddonRegistry) {
        let _ = self.jobs.send((job, registry));
    }

    pub fn control(&self, control: Control) {
        let _ = self.controls.send(control);
    }
}

fn run(
    jobs: &Receiver<(Job, AddonRegistry)>,
    controls: &Receiver<Control>,
    done: &Sender<Done>,
    device: &Device,
    pieces: &std::path::Path,
    text: &Text,
) {
    let client = AddonClient::new(Http::new());
    while let Ok((job, mut registry)) = jobs.recv() {
        let answer = match job {
            Job::Catalog {
                addon_id,
                content_type,
                catalog_id,
                heading,
            } => match registry.get(&addon_id) {
                Some(addon) => match client.catalog(addon, &content_type, &catalog_id, &[]) {
                    Ok(items) => Done::Titles {
                        heading,
                        items,
                        failed: 0,
                    },
                    Err(e) => Done::Failed(e.to_string()),
                },
                None => Done::Failed(text.get("light.error.gone")),
            },
            Job::Search { query } => {
                let merged = client.search_all(&registry, &query);
                let failed = merged.failures.len();
                Done::Titles {
                    heading: text.f("light.search.heading", &[&query]),
                    items: merged.flattened(),
                    failed,
                }
            }
            Job::Meta {
                content_type,
                id,
                name,
            } => {
                let (meta, _, _) = client.meta_merged(&registry, &content_type, &id);
                Done::Meta {
                    meta: meta.map(Box::new),
                    content_type,
                    id,
                    name,
                }
            }
            Job::Streams { watching } => {
                let merged =
                    client.streams_from_all(&registry, &watching.content_type, &watching.id);
                let failed = merged.failures.len();
                let sources = rank(&merged.items, &RankingPreferences::default());
                Done::Sources {
                    watching,
                    sources,
                    failed,
                }
            }
            Job::Install { address } => Done::Installed(
                client
                    .install(&mut registry, &address)
                    .map(|_| registry)
                    .map_err(|e| e.to_string()),
            ),
            Job::Play {
                pick,
                watching,
                resume,
            } => {
                // A key pressed before this film started is not meant for it.
                while controls.try_recv().is_ok() {}
                let report = |status: Status| {
                    let _ = done.send(Done::Status(status));
                };
                let outcome = play::play(&pick, resume, device, pieces, controls, &report, text);
                Done::Ended { watching, outcome }
            }
        };
        if done.send(answer).is_err() {
            break;
        }
    }
}
