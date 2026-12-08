//! Drives: usage, block map of what fills each drive, items needing
//! attention and recent activity.

use iced::widget::{Space, button, column, container, row, scrollable, text, tooltip};
use iced::{Alignment, Element, Fill, Length};
use mediaorg_api::{DriveInfo, ProblemKind};

use super::{badge, card, empty, heading, section, usage_bar};
use crate::app::{App, Message};
use crate::{format, style};

pub fn view(app: &App) -> Element<'_, Message> {
    let mut drives_col = column![].spacing(16).width(Fill);
    let all_drives = app.all_drives();
    let any_loaded = app.machines.iter().any(|m| m.drives.is_some());
    if app.machines.is_empty() {
        drives_col = drives_col.push(empty("No machines configured yet. Add one in Settings → Machines."));
    } else if !any_loaded {
        drives_col = drives_col.push(empty("Loading…"));
    } else if all_drives.is_empty() {
        drives_col = drives_col.push(empty("No drives configured. Add them in Settings."));
    } else {
        for (_machine, d) in all_drives {
            drives_col = drives_col.push(drive_card(
                d,
                app.drive_focus.as_deref() == Some(d.label.as_str()),
            ));
        }
    }

    let mut side = column![section("Needs attention")].spacing(8).width(340);
    let attention: Vec<_> = app
        .merged_problems()
        .into_iter()
        .map(|mp| mp.problem)
        .filter(|p| {
            p.kind == ProblemKind::SplitShow
                || p.kind == ProblemKind::WrongDrive
                || (p.kind == ProblemKind::Duplicate && p.detail.contains("(exact copy)"))
        })
        .collect();
    if attention.is_empty() {
        side = side.push(
            text("Nothing: no split shows, misplaced titles or exact duplicates.")
                .size(13)
                .style(text::secondary),
        );
    }
    for p in attention.iter().take(30) {
        let mut entry = column![
            badge(format::problem_kind(p.kind), style::problem_color(p.kind)),
            text(&p.detail).size(12),
        ]
        .spacing(4);
        if let Some(id) = &p.title_id {
            entry = entry.push(
                button(text("Show files").size(12))
                    .style(button::text)
                    .padding(0)
                    .on_press(Message::OpenTitle(id.clone())),
            );
        }
        side = side.push(card(entry).padding(10).width(Fill));
    }
    if attention.len() > 30 {
        side = side.push(
            text(format!("…and {} more in Problems", attention.len() - 30))
                .size(12)
                .style(text::secondary),
        );
    }

    side = side
        .push(Space::new().height(12))
        .push(section("Recent activity"));
    for ma in app.merged_activity().into_iter().take(10) {
        let a = ma.entry;
        side = side.push(
            column![
                text(&a.message).size(12),
                text(format!("{} · {}", ma.machine_name, format::ago(&a.at)))
                    .size(11)
                    .style(text::secondary)
            ]
            .spacing(1),
        );
    }

    column![
        heading("Drives"),
        scrollable(row![drives_col, side].spacing(24)).height(Fill)
    ]
    .spacing(16)
    .into()
}

fn drive_card(d: &DriveInfo, focused: bool) -> Element<'_, Message> {
    let state = if d.mounted {
        badge("mounted", super::color(0x3fb37f))
    } else if d.removable {
        badge("offline", super::color(0x9ca3af))
    } else {
        badge("not mounted", super::color(0xe5534b))
    };
    let header = row![
        text(&d.label).size(20),
        badge(format::role(d.role), super::color(0x9ca3af)),
        state,
        Space::new().width(Fill),
        text(&d.root).size(12).style(text::secondary),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    // Block map: one row of blocks sized by bytes. Space used by files that
    // are not media (total - free - catalogued) shows as "Other data".
    let mut blocks = d.space.clone();
    if let (Some(t), Some(f)) = (d.total_bytes, d.free_bytes) {
        let catalogued: i64 = blocks
            .iter()
            .filter(|b| b.label != "Free")
            .map(|b| b.bytes)
            .sum();
        let other = t - f - catalogued;
        if other > t / 200 {
            let at = blocks
                .iter()
                .position(|b| b.label == "Free")
                .unwrap_or(blocks.len());
            blocks.insert(
                at,
                mediaorg_api::SpaceBlock {
                    label: "Other data".into(),
                    bytes: other,
                    title_id: None,
                },
            );
        }
    }
    let total: i64 = blocks.iter().map(|b| b.bytes).sum::<i64>().max(1);
    let mut map = row![].spacing(2).height(48);
    let mut legend = column![].spacing(4);
    for (i, b) in blocks.iter().enumerate() {
        let portion = ((b.bytes as f64 / total as f64) * 1000.0).round().max(1.0) as u16;
        let c = style::block_color(i, &b.label);
        let tip = format!("{} · {}", b.label, format::bytes(b.bytes));
        let block: Element<'_, Message> = match &b.title_id {
            Some(id) => button(Space::new().width(Fill).height(Fill))
                .padding(0)
                .width(Length::FillPortion(portion))
                .height(Fill)
                .style(move |_, _| button::Style {
                    background: Some(c.into()),
                    border: iced::Border {
                        radius: 3.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .on_press(Message::OpenTitle(id.clone()))
                .into(),
            None => container(Space::new())
                .width(Length::FillPortion(portion))
                .height(Fill)
                .style(style::fill(c))
                .into(),
        };
        map = map.push(tooltip(
            block,
            container(text(tip).size(12)).padding(6).style(style::card),
            tooltip::Position::Top,
        ));
        legend = legend.push(
            row![
                container(Space::new())
                    .width(10)
                    .height(10)
                    .style(style::fill(c)),
                text(b.label.clone()).size(12).width(Fill),
                text(format::bytes(b.bytes)).size(12).style(text::secondary),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    let counts = text(format!(
        "{} · {} · {}",
        format::count(d.movie_count, "movie"),
        format::count(d.show_count, "show"),
        format::count(d.file_count, "file")
    ))
    .size(13);
    let last = text(
        d.last_scan
            .as_deref()
            .map(|t| format!("last scan {}", format::ago(t)))
            .unwrap_or_default(),
    )
    .size(12)
    .style(text::secondary);
    card(
        column![
            header,
            usage_bar(d.total_bytes, d.free_bytes),
            map,
            row![counts, Space::new().width(Fill), last],
            scrollable(legend).height(Length::Shrink)
        ]
        .spacing(12),
    )
    .width(Fill)
    .style(if focused {
        style::card_focused
    } else {
        style::card
    })
    .into()
}
