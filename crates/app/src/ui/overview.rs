//! Overview: search, drive cards, quick results, problem counts, last scan.

use iced::widget::{Space, button, column, row, scrollable, text, text_input};
use iced::{Alignment, Element, Fill};
use mediaorg_api::{Capability, ProblemKind};

use super::{badge, card, drive_badge, empty, heading, section, usage_bar};
use crate::app::{App, Message};
use crate::{format, style};

pub fn view(app: &App) -> Element<'_, Message> {
    let mut left = column![].spacing(16).width(Fill);
    if app.has_media() {
        let search = text_input("Find a movie or show…", &app.overview.search)
            .on_input(Message::OverviewSearch)
            .on_submit(Message::OverviewSubmit)
            .padding(10)
            .size(16);
        left = left.push(search);
        if let Some(q) = &app.overview.quick {
            left = left.push(quick_results(q));
        }
    }

    if app.machines.is_empty() {
        left = left.push(
            card(
                column![
                    text("No machines configured yet.").size(15),
                    text("Add your Plex server or gaming PC in Settings → Machines.")
                        .size(13)
                        .style(text::secondary),
                    button(text("Open Settings").size(13))
                        .on_press(Message::Navigate(crate::app::Screen::Settings)),
                ]
                .spacing(8),
            )
            .padding(16)
            .width(Fill),
        );
    } else {
        left = left.push(section("Machines"));
        let mut mcards = row![].spacing(16);
        for (idx, m) in app.machines.iter().enumerate() {
            let mut mcol = column![].spacing(6);
            let mut header = row![text(&m.config.name).size(16)].spacing(8).align_y(Alignment::Center);
            if let Some(st) = &m.status {
                for cap in &st.capabilities {
                    let label = match cap {
                        Capability::Media => "media",
                        Capability::Games => "games",
                    };
                    header = header.push(badge(label, super::color(0x4fc3d9)));
                }
            }
            let (dot, state_text) = match &m.status {
                Some(st) if st.scanning => (super::color(0xe0a43a), "Scanning…".into()),
                Some(st) if st.watching => (super::color(0x3fb37f), "Watching live".into()),
                Some(_) => (super::color(0x9ca3af), "Connected".into()),
                None if m.offline_since.is_some() => (
                    super::color(0xe5534b),
                    format!(
                        "Offline since {}",
                        m.offline_since
                            .as_deref()
                            .map(format::ago)
                            .unwrap_or_default()
                    ),
                ),
                None => (super::color(0x9ca3af), "Connecting…".into()),
            };
            mcol = mcol.push(header);
            let scanning = m.status.as_ref().is_some_and(|st| st.scanning);
            let mut status_row = row![text("●").color(dot).size(11), text(state_text).size(12)]
                .spacing(6)
                .align_y(Alignment::Center);
            if scanning {
                status_row = status_row.push(
                    button(text("Stop scan").size(11))
                        .style(button::danger)
                        .padding([3, 8])
                        .on_press(Message::StopScan(idx)),
                );
            }
            mcol = mcol.push(status_row);
            if let Some(st) = &m.status {
                let mut counts = Vec::new();
                if st.capabilities.is_empty() || st.capabilities.contains(&Capability::Media) {
                    counts.push(format!(
                        "{}, {}, {}",
                        format::count(st.movie_count, "movie"),
                        format::count(st.show_count, "show"),
                        format::count(st.file_count, "file")
                    ));
                }
                if st.capabilities.contains(&Capability::Games) {
                    counts.push(format!(
                        "{}, {}",
                        format::count(st.game_count, "game"),
                        format::count(st.rom_count, "ROM")
                    ));
                }
                mcol = mcol.push(text(counts.join(" · ")).size(13));
                let last = st
                    .last_scan
                    .as_deref()
                    .map(|t| format!("Last scan {}", format::ago(t)))
                    .unwrap_or_else(|| "Not scanned yet".into());
                mcol = mcol.push(text(last).size(12).style(text::secondary));
            }
            mcards = mcards.push(card(mcol).padding(14).width(Fill));
        }
        left = left.push(mcards);
    }

    left = left.push(section("Drives"));
    let all_drives = app.all_drives();
    let any_loaded = app.machines.iter().any(|m| m.drives.is_some());
    if app.machines.is_empty() {
        left = left.push(empty("No machines configured yet."));
    } else if !any_loaded {
        left = left.push(empty("Loading…"));
    } else if all_drives.is_empty() {
        left = left.push(empty("No drives yet. Add them in Settings → Drives."));
    } else {
        let show_machine = app.machines.len() > 1;
        let mut cards = row![].spacing(16);
        for (machine_name, d) in all_drives {
            let state = if d.mounted {
                ""
            } else if d.removable {
                " · offline (may be unplugged)"
            } else {
                " · not mounted"
            };
            let mut hdr = row![text(&d.label).size(18), Space::new().width(Fill)]
                .spacing(6)
                .align_y(Alignment::Center);
            if show_machine {
                hdr = hdr.push(badge(machine_name, super::color(0x6b7280)));
            }
            hdr = hdr.push(badge(format::role(d.role), super::color(0x9ca3af)));
            cards = cards.push(
                button(
                    column![
                        hdr,
                        text(format!("{}{state}", d.root))
                            .size(12)
                            .style(text::secondary),
                        usage_bar(d.total_bytes, d.free_bytes),
                        text(format!(
                            "{} · {} · {}",
                            format::count(d.movie_count, "movie"),
                            format::count(d.show_count, "show"),
                            format::count(d.file_count, "file")
                        ))
                        .size(13),
                    ]
                    .spacing(8),
                )
                .padding(16)
                .width(Fill)
                .style(style::card_button)
                .on_press(Message::OpenDrive(d.label.clone())),
            );
        }
        left = left.push(cards);
    }

    let mut right = column![section("Problems")].spacing(8).width(300);
    let mut counts_map: std::collections::BTreeMap<ProblemKind, i64> =
        std::collections::BTreeMap::new();
    let any_problems_loaded = app.machines.iter().any(|m| m.problems.is_some());
    for m in &app.machines {
        if let Some(p) = &m.problems {
            for c in &p.counts {
                *counts_map.entry(c.kind).or_default() += c.count;
            }
        }
    }
    if any_problems_loaded {
        if counts_map.is_empty() {
            right = right.push(text("No problems found.").style(text::secondary));
        } else {
            for (kind, count) in counts_map {
                right = right.push(
                    button(
                        row![
                            badge(format::problem_kind(kind), style::problem_color(kind)),
                            Space::new().width(Fill),
                            text(count.to_string())
                        ]
                        .align_y(Alignment::Center),
                    )
                    .width(Fill)
                    .padding([6, 8])
                    .style(style::row_button(false))
                    .on_press(Message::ShowProblemsOf(kind)),
                );
            }
        }
    }
    if let Some(s) = app.media_machine().and_then(|m| m.status.as_ref()) {
        right = right.push(Space::new().height(12)).push(section("Library"));
        right = right.push(text(format!(
            "{}, {}",
            format::count(s.movie_count, "movie"),
            format::count(s.show_count, "show")
        )));
        right = right.push(
            text(format!("{} files catalogued", s.file_count))
                .size(13)
                .style(text::secondary),
        );
        let last = s
            .last_scan
            .as_deref()
            .map(|t| format!("Last full scan {}", format::ago(t)))
            .unwrap_or("Not scanned yet".into());
        right = right.push(text(last).size(13).style(text::secondary));
    }

    column![
        heading("Overview"),
        scrollable(row![left, right].spacing(24)).height(Fill)
    ]
    .spacing(16)
    .into()
}

fn quick_results(page: &mediaorg_api::TitlePage) -> Element<'_, Message> {
    if page.items.is_empty() {
        return text("No matches.").style(text::secondary).into();
    }
    let mut list = column![].spacing(2);
    for t in &page.items {
        let year = t.year.map(|y| format!(" ({y})")).unwrap_or_default();
        list = list.push(
            button(
                row![
                    text(format!("{}{year}", t.title)).width(Fill),
                    text(if t.season_count > 0 {
                        format!("{} seasons", t.season_count)
                    } else {
                        String::new()
                    })
                    .size(12)
                    .style(text::secondary),
                    drive_badge(&t.drive_badge),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Fill)
            .padding([6, 10])
            .style(style::row_button(false))
            .on_press(Message::OpenTitle(t.title_id.clone())),
        );
    }
    if page.total > page.items.len() as i64 {
        list = list.push(
            button(text(format!("See all {} results in Library", page.total)).size(13))
                .style(iced::widget::button::text)
                .on_press(Message::OverviewSubmit),
        );
    }
    card(list).width(Fill).into()
}
