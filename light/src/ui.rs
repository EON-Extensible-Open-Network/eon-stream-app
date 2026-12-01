// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 EON contributors
//
// Additional permission under GNU GPL version 3 section 7:
// see LICENSE-EXCEPTION.md (EON Module ABI Exception 1.0).

//! Drawing the screens. Text only, a handful of colours a Linux console has,
//! readable from 40×12 up.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{clock, episode_label, App, View};
use crate::device::Fit;
use crate::play::Status;
use crate::text::Text;

const ACCENT: Color = Color::Cyan;

pub fn draw(frame: &mut Frame, app: &App) {
    let [head, body, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    let title = match app.view() {
        View::Home { .. } => app.text.get("light.title"),
        View::Search { .. } => app.text.get("light.search"),
        View::Titles { heading, .. } => heading.clone(),
        View::Episodes { name, .. } => name.clone(),
        View::Sources { watching, .. } => app.text.f("light.sources.heading", &[&watching.name]),
        View::Playing { watching, .. } => app.text.f("light.playing.heading", &[&watching.name]),
        View::Addons { .. } => app.text.get("light.addons.heading"),
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(title, Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("  {}", app.device.name),
                Style::new().fg(Color::DarkGray),
            ),
        ])),
        head,
    );

    match app.view() {
        View::Home { cursor } => {
            let lines = app
                .entries()
                .iter()
                .map(|e| app.entry_label(e))
                .collect::<Vec<_>>();
            list(
                frame,
                body,
                lines,
                *cursor,
                &app.text.get("light.empty.home"),
            );
        }
        View::Search { query } => {
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(app.text.get("light.search.prompt")),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled("> ", Style::new().fg(ACCENT)),
                        Span::raw(query.clone()),
                        Span::styled("_", Style::new().add_modifier(Modifier::SLOW_BLINK)),
                    ]),
                ])
                .wrap(Wrap { trim: false }),
                body,
            );
        }
        View::Titles { items, cursor, .. } => {
            let lines = items
                .iter()
                .map(|item| {
                    let saved = if app.library.contains(&item.content_type, &item.id) {
                        "* "
                    } else {
                        ""
                    };
                    match &item.release_info {
                        Some(year) => format!("{saved}{} ({year})", item.display_name()),
                        None => format!("{saved}{}", item.display_name()),
                    }
                })
                .collect();
            list(frame, body, lines, *cursor, &app.text.get("light.nothing"));
        }
        View::Episodes { videos, cursor, .. } => {
            let lines = videos.iter().map(episode_label).collect();
            list(
                frame,
                body,
                lines,
                *cursor,
                &app.text.get("light.noepisodes"),
            );
        }
        View::Sources { rows, cursor, .. } => {
            let lines = rows
                .iter()
                .map(|row| {
                    let label = row.ranked.display_label();
                    match &row.fit {
                        Fit::Good => label,
                        Fit::Heavy(why) => app.text.f("light.heavy", &[why, &label]),
                    }
                })
                .collect();
            list(
                frame,
                body,
                lines,
                *cursor,
                &app.text.get("light.nosources"),
            );
        }
        View::Playing { status, .. } => {
            frame.render_widget(
                Paragraph::new(playing_lines(status.as_ref(), &app.text)).wrap(Wrap { trim: true }),
                body,
            );
        }
        View::Addons { cursor, adding } => {
            if let Some(address) = adding {
                frame.render_widget(
                    Paragraph::new(vec![
                        Line::from(app.text.get("light.addon.prompt")),
                        Line::from(""),
                        Line::from(vec![
                            Span::styled("> ", Style::new().fg(ACCENT)),
                            Span::raw(address.clone()),
                        ]),
                    ])
                    .wrap(Wrap { trim: false }),
                    body,
                );
            } else {
                let lines = app
                    .registry
                    .addons()
                    .iter()
                    .map(|a| format!("{}  {}", a.manifest.name, a.manifest.version))
                    .collect();
                list(
                    frame,
                    body,
                    lines,
                    *cursor,
                    &app.text.get("light.addon.none"),
                );
            }
        }
    }

    let (text, style) = if let Some(busy) = &app.busy {
        (format!("{busy}..."), Style::new().fg(Color::Yellow))
    } else if let Some(note) = &app.note {
        (note.clone(), Style::new().fg(Color::Green))
    } else {
        (
            help(app.view(), &app.text),
            Style::new().fg(Color::DarkGray),
        )
    };
    frame.render_widget(Paragraph::new(Span::styled(text, style)), foot);
}

fn list(frame: &mut Frame, area: Rect, lines: Vec<String>, cursor: usize, empty: &str) {
    if lines.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                empty.to_owned(),
                Style::new().fg(Color::DarkGray),
            )),
            area,
        );
        return;
    }
    let items: Vec<ListItem> = lines.into_iter().map(ListItem::new).collect();
    let widget = List::new(items)
        .highlight_style(Style::new().fg(Color::Black).bg(ACCENT))
        .highlight_symbol("> ");
    let mut state = ListState::default().with_selected(Some(cursor));
    frame.render_stateful_widget(widget, area, &mut state);
}

fn playing_lines(status: Option<&Status>, text: &Text) -> Vec<Line<'static>> {
    let mut lines = match status {
        None | Some(Status::Finding) => vec![Line::from(text.get("light.finding"))],
        Some(Status::Buffering { have, want, peers }) => {
            let share = if *want == 0 {
                0
            } else {
                (have.saturating_mul(100) / want).min(100)
            };
            vec![
                Line::from(text.f("light.buffering", &[&share.to_string()])),
                Line::from(text.f(
                    "light.buffering.detail",
                    &[
                        &(have / (1 << 20)).to_string(),
                        &(want / (1 << 20)).to_string(),
                        &peers.to_string(),
                    ],
                )),
            ]
        }
        Some(Status::Playing {
            position,
            duration,
            paused,
            down_bps,
            ..
        }) => {
            let at = match duration {
                Some(d) => format!("{} / {}", clock(*position), clock(*d)),
                None => clock(*position),
            };
            let mut l = vec![Line::from(if *paused {
                text.f("light.paused", &[&at])
            } else {
                text.f("light.playing", &[&at])
            })];
            if let Some(bps) = down_bps {
                l.push(Line::from(
                    text.f("light.speed", &[&(bps / 1024).to_string()]),
                ));
            }
            l
        }
    };
    lines.push(Line::from(""));
    lines.push(Line::from(text.get("light.keys.playing")));
    lines
}

fn help(view: &View, text: &Text) -> String {
    text.get(match view {
        View::Home { .. } => "light.help.home",
        View::Search { .. } => "light.help.search",
        View::Titles { .. } => "light.help.titles",
        View::Episodes { .. } | View::Sources { .. } => "light.help.play",
        View::Playing { .. } => "light.help.playing",
        View::Addons {
            adding: Some(_), ..
        } => "light.help.adding",
        View::Addons { .. } => "light.help.addons",
    })
}
