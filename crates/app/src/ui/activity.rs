//! Activity: chronological log merged across connected machines.

use std::fmt;

use iced::widget::{column, pick_list, row, scrollable, text};
use iced::{Alignment, Element, Fill};

use super::{badge, empty, heading};
use crate::app::{App, Message};
use crate::format;

#[derive(Debug, Clone, PartialEq, Eq)]
struct MachineChoice(Option<usize>, String);

impl fmt::Display for MachineChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.1)
    }
}

pub fn view(app: &App) -> Element<'_, Message> {
    let any_loaded = app.machines.iter().any(|m| m.activity.is_some());
    let entries = app.merged_activity();
    let show_machine = app.machines.len() > 1;

    let mut header = row![heading("Activity")].spacing(16).align_y(Alignment::Center);
    if show_machine {
        let mut mchoices = vec![MachineChoice(None, "All machines".into())];
        for (i, m) in app.machines.iter().enumerate() {
            mchoices.push(MachineChoice(Some(i), m.config.name.clone()));
        }
        let selected = mchoices
            .iter()
            .find(|c| c.0 == app.activity_machine)
            .cloned()
            .unwrap_or_else(|| MachineChoice(None, "All machines".into()));
        header = header.push(
            pick_list(mchoices, Some(selected), |c: MachineChoice| {
                Message::ActivityMachineFilter(c.0)
            })
            .width(180),
        );
    }

    let body: Element<'_, Message> = if !any_loaded {
        empty("Loading…")
    } else if entries.is_empty() {
        empty("No activity yet.")
    } else {
        let mut list = column![].spacing(6);
        for ma in entries {
            let e = ma.entry;
            let c = match e.kind.as_str() {
                "error" => super::color(0xe5534b),
                "drive" => super::color(0x4fc3d9),
                "files" => super::color(0x3fb37f),
                "problems" => super::color(0xe0a43a),
                _ => super::color(0x9ca3af),
            };
            let mut r = row![
                text(format::timestamp(&e.at))
                    .size(12)
                    .style(text::secondary)
                    .width(130),
                column![badge(e.kind.as_str(), c)].width(90),
            ]
            .spacing(12)
            .align_y(Alignment::Center);
            if show_machine {
                r = r.push(column![badge(ma.machine_name, super::color(0x6b7280))].width(90));
            }
            r = r.push(text(&e.message).size(13).width(Fill));
            list = list.push(r);
        }
        scrollable(list).height(Fill).into()
    };
    column![header, body].spacing(16).into()
}
