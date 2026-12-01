// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 EON contributors
//
// Additional permission under GNU GPL version 3 section 7:
// see LICENSE-EXCEPTION.md (EON Module ABI Exception 1.0).

//! The screens and what each key does on them. No input or output here: keys
//! come in, jobs and mpv commands go out, so every behaviour is testable
//! without a terminal.
//!
//! The interface is handed what a person reads — names, labels, numbers —
//! and an addon's address appears only while it is being typed in.

use eon_stream_core::{
    AddonRegistry, Library, LibraryOrder, Meta, MetaPreview, RankedStream, Video, WatchEntry,
    WatchHistory,
};

use crate::device::{Device, Fit};
use crate::play::{Control, Status, Watching};
use crate::store::{now, Store};
use crate::text::Text;
use crate::work::{Done, Job};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    PageUp,
    PageDown,
    Left,
    Right,
    Enter,
    Back,
    Backspace,
    Delete,
    Char(char),
}

/// What a key asks of the rest of the program.
pub enum Effect {
    Job(Job),
    Control(Control),
}

/// One line on the home screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Search,
    Continue(usize),
    Library,
    Catalog {
        addon_id: String,
        content_type: String,
        catalog_id: String,
        label: String,
    },
    Addons,
    Quit,
}

/// A source with how it fits this device.
pub struct Row {
    pub ranked: RankedStream,
    pub fit: Fit,
}

pub enum View {
    Home {
        cursor: usize,
    },
    Search {
        query: String,
    },
    Titles {
        heading: String,
        items: Vec<MetaPreview>,
        cursor: usize,
    },
    Episodes {
        name: String,
        content_type: String,
        videos: Vec<Video>,
        cursor: usize,
    },
    Sources {
        watching: Watching,
        rows: Vec<Row>,
        cursor: usize,
    },
    Playing {
        watching: Watching,
        status: Option<Status>,
    },
    Addons {
        cursor: usize,
        adding: Option<String>,
    },
}

pub struct App {
    pub device: Device,
    pub registry: AddonRegistry,
    pub library: Library,
    pub history: WatchHistory,
    pub stack: Vec<View>,
    /// What the worker is doing, shown until it answers.
    pub busy: Option<String>,
    /// One line for the person: what just happened or went wrong.
    pub note: Option<String>,
    pub quit: bool,
    pub text: Text,
    store: Option<Store>,
}

impl App {
    pub fn new(device: Device, store: Option<Store>, text: Text) -> Self {
        let (registry, library, history) = store.as_ref().map_or_else(
            || {
                (
                    AddonRegistry::default(),
                    Library::new(),
                    WatchHistory::new(),
                )
            },
            |s| (s.registry(), s.library(), s.history()),
        );
        Self {
            device,
            registry,
            library,
            history,
            stack: vec![View::Home { cursor: 0 }],
            busy: None,
            note: None,
            quit: false,
            text,
            store,
        }
    }

    pub fn view(&self) -> &View {
        // The stack is never empty: Home is never popped.
        &self.stack[self.stack.len() - 1]
    }

    fn view_mut(&mut self) -> &mut View {
        let last = self.stack.len() - 1;
        &mut self.stack[last]
    }

    /// The home screen's lines, in order.
    pub fn entries(&self) -> Vec<Entry> {
        let mut entries = vec![Entry::Search];
        for i in 0..self.history.continue_watching(5).len() {
            entries.push(Entry::Continue(i));
        }
        if !self.library.is_empty() {
            entries.push(Entry::Library);
        }
        for addon in self.registry.addons() {
            for catalog in &addon.manifest.catalogs {
                if !catalog.required_extra().is_empty() {
                    continue;
                }
                entries.push(Entry::Catalog {
                    addon_id: addon.id().to_owned(),
                    content_type: catalog.content_type.clone(),
                    catalog_id: catalog.id.clone(),
                    label: format!("{} · {}", catalog.display_name(), catalog.content_type),
                });
            }
        }
        entries.push(Entry::Addons);
        entries.push(Entry::Quit);
        entries
    }

    /// What a home line reads.
    pub fn entry_label(&self, entry: &Entry) -> String {
        match entry {
            Entry::Search => self.text.get("light.search"),
            Entry::Continue(i) => self
                .history
                .continue_watching(5)
                .get(*i)
                .map_or_else(String::new, |e| {
                    self.text.f("light.continue", &[&e.display_line()])
                }),
            Entry::Library => self
                .text
                .f("light.library", &[&self.library.len().to_string()]),
            Entry::Catalog { label, .. } => label.clone(),
            Entry::Addons => self
                .text
                .f("light.addons", &[&self.registry.len().to_string()]),
            Entry::Quit => self.text.get("light.quit"),
        }
    }

    pub fn key(&mut self, key: Key) -> Vec<Effect> {
        self.note = None;
        match self.view() {
            View::Playing { .. } => return self.key_playing(key),
            View::Search { .. } => return self.key_search(key),
            View::Addons {
                adding: Some(_), ..
            } => return self.key_adding(key),
            _ => {}
        }
        if self.busy.is_some() {
            // One job at a time; Back still works, the answer is then dropped.
            if key == Key::Back && self.stack.len() > 1 {
                self.stack.pop();
            }
            return Vec::new();
        }
        let length = self.length();
        match key {
            Key::Up => self.move_cursor(-1, length),
            Key::Down => self.move_cursor(1, length),
            Key::PageUp => self.move_cursor(-10, length),
            Key::PageDown => self.move_cursor(10, length),
            Key::Back | Key::Left => {
                if self.stack.len() > 1 {
                    self.stack.pop();
                }
            }
            Key::Char('q') if self.stack.len() == 1 => self.quit = true,
            Key::Enter | Key::Right => return self.choose(),
            Key::Char('s') => self.toggle_saved(),
            Key::Char('a') => {
                if let View::Addons { adding, .. } = self.view_mut() {
                    *adding = Some(String::new());
                }
            }
            Key::Char('d') | Key::Delete => self.remove_addon(),
            Key::Char('/') => self.stack.push(View::Search {
                query: String::new(),
            }),
            _ => {}
        }
        Vec::new()
    }

    fn length(&self) -> usize {
        match self.view() {
            View::Home { .. } => self.entries().len(),
            View::Titles { items, .. } => items.len(),
            View::Episodes { videos, .. } => videos.len(),
            View::Sources { rows, .. } => rows.len(),
            View::Addons { .. } => self.registry.len(),
            View::Search { .. } | View::Playing { .. } => 0,
        }
    }

    fn move_cursor(&mut self, by: isize, length: usize) {
        let cursor = match self.view_mut() {
            View::Home { cursor }
            | View::Titles { cursor, .. }
            | View::Episodes { cursor, .. }
            | View::Sources { cursor, .. }
            | View::Addons { cursor, .. } => cursor,
            View::Search { .. } | View::Playing { .. } => return,
        };
        if length == 0 {
            *cursor = 0;
            return;
        }
        let max = length - 1;
        *cursor = cursor.saturating_add_signed(by).min(max);
    }

    fn choose(&mut self) -> Vec<Effect> {
        match self.view() {
            View::Home { cursor } => {
                let Some(entry) = self.entries().get(*cursor).cloned() else {
                    return Vec::new();
                };
                self.choose_entry(entry)
            }
            View::Titles { items, cursor, .. } => {
                let Some(item) = items.get(*cursor).cloned() else {
                    return Vec::new();
                };
                let name = item.display_name().to_owned();
                if item.content_type == "movie" {
                    self.ask(
                        self.text.f("light.busy.sources", &[&name]),
                        Job::Streams {
                            watching: Watching {
                                content_type: item.content_type,
                                id: item.id,
                                name,
                                series_id: None,
                                season: None,
                                episode: None,
                            },
                        },
                    )
                } else {
                    self.ask(
                        self.text.f("light.busy.opening", &[&name]),
                        Job::Meta {
                            content_type: item.content_type,
                            id: item.id,
                            name,
                        },
                    )
                }
            }
            View::Episodes {
                name,
                content_type,
                videos,
                cursor,
            } => {
                let Some(video) = videos.get(*cursor) else {
                    return Vec::new();
                };
                let watching = Watching {
                    content_type: content_type.clone(),
                    id: video.id.clone(),
                    name: name.clone(),
                    series_id: video.id.split(':').next().map(ToOwned::to_owned),
                    season: video.season,
                    episode: video.episode,
                };
                self.ask(
                    self.text.f("light.busy.sources", &[&episode_label(video)]),
                    Job::Streams { watching },
                )
            }
            View::Sources {
                watching,
                rows,
                cursor,
            } => {
                let Some(row) = rows.get(*cursor) else {
                    return Vec::new();
                };
                let resume = self
                    .history
                    .resume_position(&watching.content_type, &watching.id);
                let job = Job::Play {
                    pick: Box::new(row.ranked.clone()),
                    watching: watching.clone(),
                    resume,
                };
                let watching = watching.clone();
                self.stack.push(View::Playing {
                    watching,
                    status: None,
                });
                vec![Effect::Job(job)]
            }
            View::Search { .. } | View::Playing { .. } | View::Addons { .. } => Vec::new(),
        }
    }

    fn choose_entry(&mut self, entry: Entry) -> Vec<Effect> {
        match entry {
            Entry::Search => {
                self.stack.push(View::Search {
                    query: String::new(),
                });
                Vec::new()
            }
            Entry::Continue(i) => {
                let Some(watched) = self.history.continue_watching(5).get(i).copied().cloned()
                else {
                    return Vec::new();
                };
                self.ask(
                    self.text.f("light.busy.sources", &[&watched.name]),
                    Job::Streams {
                        watching: Watching {
                            content_type: watched.content_type,
                            id: watched.id,
                            name: watched.name,
                            series_id: watched.series_id,
                            season: watched.season,
                            episode: watched.episode,
                        },
                    },
                )
            }
            Entry::Library => {
                let items = self
                    .library
                    .list(LibraryOrder::Recent)
                    .into_iter()
                    .map(|e| preview(&e.content_type, &e.id, &e.name, e.release_info.clone()))
                    .collect();
                self.stack.push(View::Titles {
                    heading: self.text.get("light.library.heading"),
                    items,
                    cursor: 0,
                });
                Vec::new()
            }
            Entry::Catalog {
                addon_id,
                content_type,
                catalog_id,
                label,
            } => self.ask(
                self.text.f("light.busy.loading", &[&label]),
                Job::Catalog {
                    addon_id,
                    content_type,
                    catalog_id,
                    heading: label,
                },
            ),
            Entry::Addons => {
                self.stack.push(View::Addons {
                    cursor: 0,
                    adding: None,
                });
                Vec::new()
            }
            Entry::Quit => {
                self.quit = true;
                Vec::new()
            }
        }
    }

    fn ask(&mut self, busy: String, job: Job) -> Vec<Effect> {
        self.busy = Some(busy);
        vec![Effect::Job(job)]
    }

    fn key_search(&mut self, key: Key) -> Vec<Effect> {
        let View::Search { query } = self.view_mut() else {
            return Vec::new();
        };
        match key {
            Key::Char(c) => query.push(c),
            Key::Backspace => {
                query.pop();
            }
            Key::Back => {
                self.stack.pop();
            }
            Key::Enter => {
                let query = query.trim().to_owned();
                if query.is_empty() {
                    return Vec::new();
                }
                if self.registry.is_empty() {
                    self.note = Some(self.text.get("light.note.firstaddon"));
                    return Vec::new();
                }
                return self.ask(
                    self.text.f("light.busy.searching", &[&query]),
                    Job::Search { query },
                );
            }
            _ => {}
        }
        Vec::new()
    }

    fn key_adding(&mut self, key: Key) -> Vec<Effect> {
        let View::Addons { adding, .. } = self.view_mut() else {
            return Vec::new();
        };
        let Some(address) = adding else {
            return Vec::new();
        };
        match key {
            Key::Char(c) => address.push(c),
            Key::Backspace => {
                address.pop();
            }
            Key::Back => *adding = None,
            Key::Enter => {
                let address = address.trim().to_owned();
                *adding = None;
                if address.is_empty() {
                    return Vec::new();
                }
                return self.ask(self.text.get("light.busy.adding"), Job::Install { address });
            }
            _ => {}
        }
        Vec::new()
    }

    fn key_playing(&mut self, key: Key) -> Vec<Effect> {
        let control = match key {
            Key::Char(' ' | 'p') => Control::Pause,
            Key::Left => Control::Seek(-10.0),
            Key::Right => Control::Seek(10.0),
            Key::Down => Control::Seek(-60.0),
            Key::Up => Control::Seek(60.0),
            Key::Char('+' | '=') => Control::Volume(5.0),
            Key::Char('-') => Control::Volume(-5.0),
            Key::Back | Key::Char('q') => Control::Stop,
            _ => return Vec::new(),
        };
        vec![Effect::Control(control)]
    }

    fn toggle_saved(&mut self) {
        let View::Titles { items, cursor, .. } = self.view() else {
            return;
        };
        let Some(item) = items.get(*cursor).cloned() else {
            return;
        };
        if self.library.contains(&item.content_type, &item.id) {
            self.library.remove(&item.content_type, &item.id);
            self.note = Some(self.text.f("light.note.unsaved", &[item.display_name()]));
        } else {
            self.library.save_preview(&item, None, now());
            self.note = Some(self.text.f("light.note.saved", &[item.display_name()]));
        }
        if let Some(store) = &self.store {
            let _ = store.save_library(&self.library);
        }
    }

    fn remove_addon(&mut self) {
        let View::Addons { cursor, .. } = self.view() else {
            return;
        };
        let Some(id) = self
            .registry
            .addons()
            .get(*cursor)
            .map(|a| a.id().to_owned())
        else {
            return;
        };
        if let Ok(removed) = self.registry.remove(&id) {
            self.note = Some(self.text.f("light.note.removed", &[&removed.manifest.name]));
            if let Some(store) = &self.store {
                let _ = store.save_registry(&self.registry);
            }
        }
        let length = self.registry.len();
        self.move_cursor(0, length);
    }

    /// An answer from the worker, and anything it leads to.
    pub fn done(&mut self, done: Done) -> Vec<Effect> {
        if !matches!(done, Done::Status(_)) {
            self.busy = None;
        }
        match done {
            Done::Titles {
                heading,
                items,
                failed,
            } => {
                if items.is_empty() {
                    self.note = Some(if failed > 0 {
                        self.text
                            .f("light.note.nothingfailed", &[&failed.to_string()])
                    } else {
                        self.text.get("light.note.nothing")
                    });
                    return Vec::new();
                }
                if matches!(self.view(), View::Search { .. }) {
                    self.stack.pop();
                }
                self.stack.push(View::Titles {
                    heading,
                    items,
                    cursor: 0,
                });
            }
            Done::Meta {
                meta,
                content_type,
                id,
                name,
            } => return self.open_meta(meta.map(|m| *m), content_type, id, name),
            Done::Sources {
                watching,
                sources,
                failed,
            } => {
                if sources.is_empty() {
                    self.note = Some(if failed > 0 {
                        self.text
                            .f("light.note.nosourcesfailed", &[&failed.to_string()])
                    } else {
                        self.text.get("light.note.nosources")
                    });
                    return Vec::new();
                }
                let rows = order(sources, &self.device);
                self.stack.push(View::Sources {
                    watching,
                    rows,
                    cursor: 0,
                });
            }
            Done::Installed(Ok(registry)) => {
                self.registry = registry;
                self.note = self
                    .registry
                    .addons()
                    .last()
                    .map(|a| self.text.f("light.note.added", &[&a.manifest.name]));
                if let Some(store) = &self.store {
                    let _ = store.save_registry(&self.registry);
                }
            }
            Done::Installed(Err(message)) | Done::Failed(message) => self.note = Some(message),
            Done::Status(new) => {
                if let View::Playing { status, .. } = self.view_mut() {
                    *status = Some(new);
                }
            }
            Done::Ended { watching, outcome } => {
                if matches!(self.view(), View::Playing { .. }) {
                    self.stack.pop();
                }
                match outcome {
                    Ok(ended) => {
                        self.note =
                            Some(self.text.f("light.note.stopped", &[&clock(ended.position)]));
                        self.remember(&watching, ended.position, ended.duration);
                    }
                    Err(message) => self.note = Some(message),
                }
            }
        }
        Vec::new()
    }

    fn open_meta(
        &mut self,
        meta: Option<Meta>,
        content_type: String,
        id: String,
        name: String,
    ) -> Vec<Effect> {
        let mut videos = meta.map(|m| m.videos).unwrap_or_default();
        if videos.is_empty() {
            // Nothing to choose between: straight to its sources.
            return self.ask(
                self.text.f("light.busy.sources", &[&name]),
                Job::Streams {
                    watching: Watching {
                        content_type,
                        id,
                        name,
                        series_id: None,
                        season: None,
                        episode: None,
                    },
                },
            );
        }
        // Specials (season 0) last, the rest in order.
        videos.sort_by_key(|v| {
            let season = match v.season {
                Some(0) | None => u32::MAX,
                Some(s) => s,
            };
            (season, v.episode)
        });
        self.stack.push(View::Episodes {
            name,
            content_type,
            videos,
            cursor: 0,
        });
        Vec::new()
    }

    fn remember(&mut self, watching: &Watching, position: f64, duration: Option<f64>) {
        if position < 5.0 {
            return;
        }
        self.history.record(WatchEntry {
            content_type: watching.content_type.clone(),
            id: watching.id.clone(),
            name: watching.name.clone(),
            series_id: watching.series_id.clone(),
            season: watching.season,
            episode: watching.episode,
            position_secs: position,
            duration_secs: duration,
            binge_group: None,
            addon_id: None,
            updated_at: now(),
        });
        if let Some(store) = &self.store {
            let _ = store.save_history(&self.history);
        }
    }
}

/// Sources in this device's order: what it can decode first, each group in the
/// ranking's own order.
#[must_use]
pub fn order(sources: Vec<RankedStream>, device: &Device) -> Vec<Row> {
    let mut rows: Vec<Row> = sources
        .into_iter()
        .map(|ranked| {
            let fit = device.fit(&ranked.facts);
            Row { ranked, fit }
        })
        .collect();
    rows.sort_by_key(|row| u8::from(row.fit != Fit::Good));
    rows
}

pub fn episode_label(video: &Video) -> String {
    let title = video
        .title
        .as_deref()
        .or(video.name.as_deref())
        .unwrap_or("");
    match (video.season, video.episode) {
        (Some(s), Some(e)) => format!("S{s:02}E{e:02} {title}"),
        _ => title.to_owned(),
    }
}

/// Seconds as `1:02:03` or `2:03`.
pub fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn preview(content_type: &str, id: &str, name: &str, release_info: Option<String>) -> MetaPreview {
    MetaPreview {
        id: id.to_owned(),
        content_type: content_type.to_owned(),
        name: Some(name.to_owned()),
        poster: None,
        poster_shape: None,
        description: None,
        release_info,
        imdb_rating: None,
        genres: Vec::new(),
        country: None,
        language: None,
    }
}
