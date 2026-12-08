//! Problems: summary by kind with remediation shortcuts, plus paginated
//! drill-down, Dismiss, Show title and Export.

use std::fmt;

use iced::widget::{Space, button, checkbox, column, pick_list, row, scrollable, text};
use iced::{Alignment, Element, Fill};
use mediaorg_api::{ProblemKind, ReportFormat, ReportKind};

use super::{badge, card, empty, heading};
use crate::app::{App, MergedProblem, Message, Screen};
use crate::{format, style};

const PER_PAGE: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
struct MachineChoice(Option<usize>, String);

impl fmt::Display for MachineChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KindChoice(Option<ProblemKind>);

impl fmt::Display for KindChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.map_or("Summary (all kinds)", format::problem_kind))
    }
}

pub fn view(app: &App) -> Element<'_, Message> {
    let ui = &app.problems_ui;
    let mut choices = vec![KindChoice(None)];
    choices.extend(ProblemKind::ALL.into_iter().map(|k| KindChoice(Some(k))));
    let mut controls = row![
        pick_list(choices, Some(KindChoice(ui.kind)), |c: KindChoice| {
            Message::ProblemKindFilter(c.0)
        })
        .width(220),
    ]
    .spacing(16)
    .align_y(Alignment::Center);

    if app.machines.len() > 1 {
        let mut mchoices = vec![MachineChoice(None, "All machines".into())];
        for (i, m) in app.machines.iter().enumerate() {
            mchoices.push(MachineChoice(Some(i), m.config.name.clone()));
        }
        let selected = mchoices
            .iter()
            .find(|c| c.0 == ui.machine)
            .cloned()
            .unwrap_or_else(|| MachineChoice(None, "All machines".into()));
        controls = controls.push(
            pick_list(mchoices, Some(selected), |c: MachineChoice| {
                Message::ProblemMachineFilter(c.0)
            })
            .width(160),
        );
    }

    controls = controls.push(
        checkbox(ui.show_dismissed)
            .label("Show dismissed")
            .on_toggle(Message::ShowDismissed),
    );

    if ui.kind.is_some() {
        controls = controls.push(
            button(text("← Back to summary").size(12))
                .style(button::secondary)
                .on_press(Message::ProblemKindFilter(None)),
        );
    }

    controls = controls
        .push(Space::new().width(Fill))
        .push(text("Export").size(13).style(text::secondary))
        .push(
            button(text("CSV").size(12))
                .style(button::secondary)
                .on_press_maybe((!app.export.busy).then_some(Message::Export(
                    ReportKind::Problems,
                    ReportFormat::Csv,
                    ui.kind,
                ))),
        )
        .push(
            button(text("HTML").size(12))
                .style(button::secondary)
                .on_press_maybe((!app.export.busy).then_some(Message::Export(
                    ReportKind::Problems,
                    ReportFormat::Html,
                    ui.kind,
                ))),
        );

    let any_loaded = app.machines.iter().any(|m| m.problems.is_some());
    let merged = app.merged_problems();
    let body: Element<'_, Message> = if !any_loaded {
        empty("Loading…")
    } else {
        match ui.kind {
            None => summary_view(app, &merged),
            Some(kind) => detail_view(app, &merged, kind),
        }
    };

    let total: i64 = app
        .machines
        .iter()
        .enumerate()
        .filter(|(idx, _)| ui.machine.is_none_or(|f| f == *idx))
        .filter_map(|(_, m)| m.problems.as_ref())
        .flat_map(|p| &p.counts)
        .map(|c| c.count)
        .sum();
    column![
        row![
            heading("Problems"),
            text(format!("{total} open")).style(text::secondary)
        ]
        .spacing(12)
        .align_y(Alignment::Center),
        controls,
        super::export_note(app).unwrap_or_else(|| Space::new().into()),
        body
    ]
    .spacing(16)
    .into()
}

fn summary_view<'a>(app: &'a App, items: &[MergedProblem<'a>]) -> Element<'a, Message> {
    let mut rows_data: Vec<(ProblemKind, usize)> = ProblemKind::ALL
        .into_iter()
        .map(|k| {
            let n = items.iter().filter(|mp| mp.problem.kind == k).count();
            (k, n)
        })
        .filter(|(_, n)| *n > 0)
        .collect();
    rows_data.sort_by_key(|a| std::cmp::Reverse(a.1));

    if rows_data.is_empty() {
        return empty("No problems found.");
    }

    let mut rows = column![].spacing(10);
    for (kind, count) in rows_data {
        let mut actions = row![
            button(text(format!("Inspect ({count})")).size(12))
                .on_press(Message::ProblemKindFilter(Some(kind))),
        ]
        .spacing(8);

        if let Some((label, screen)) = remediation_screen(kind) {
            actions = actions.push(
                button(text(label).size(12))
                    .style(button::secondary)
                    .on_press(Message::Navigate(screen)),
            );
        }

        actions = actions
            .push(
                button(text("CSV").size(12))
                    .style(button::secondary)
                    .on_press_maybe((!app.export.busy).then_some(Message::Export(
                        ReportKind::Problems,
                        ReportFormat::Csv,
                        Some(kind),
                    ))),
            )
            .push(
                button(text("HTML").size(12))
                    .style(button::secondary)
                    .on_press_maybe((!app.export.busy).then_some(Message::Export(
                        ReportKind::Problems,
                        ReportFormat::Html,
                        Some(kind),
                    ))),
            );

        rows = rows.push(
            card(
                row![
                    column![
                        row![
                            badge(format::problem_kind(kind), style::problem_color(kind)),
                            text(format!(
                                "{count} issue{}",
                                if count == 1 { "" } else { "s" }
                            ))
                            .size(15),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                        text(kind_guidance(kind)).size(12).style(text::secondary),
                    ]
                    .spacing(6)
                    .width(Fill),
                    actions,
                ]
                .spacing(16)
                .align_y(Alignment::Center),
            )
            .padding(14)
            .width(Fill),
        );
    }

    scrollable(rows).height(Fill).into()
}

fn detail_view<'a>(
    app: &'a App,
    merged: &[MergedProblem<'a>],
    kind: ProblemKind,
) -> Element<'a, Message> {
    let items: Vec<MergedProblem<'a>> = merged
        .iter()
        .copied()
        .filter(|mp| mp.problem.kind == kind)
        .collect();
    if items.is_empty() {
        return empty("No problems of this kind.");
    }

    let pages = items.len().div_ceil(PER_PAGE).max(1) as u32;
    let page = app.problems_ui.page.clamp(1, pages);
    let start = (page as usize - 1) * PER_PAGE;
    let end = (start + PER_PAGE).min(items.len());
    let show_machine = app.machines.len() > 1;

    let mut rows = column![].spacing(6);
    for mp in &items[start..end] {
        let p = mp.problem;
        let mut actions = row![].spacing(6);
        if let Some(id) = &p.title_id {
            actions = actions.push(
                button(text("Show title").size(12))
                    .style(button::secondary)
                    .on_press(Message::OpenTitle(id.clone())),
            );
        }
        if !p.dismissed {
            actions = actions.push(
                button(text("Dismiss").size(12))
                    .style(button::text)
                    .on_press(Message::Dismiss(mp.machine_idx, p.id)),
            );
        } else {
            actions = actions.push(text("dismissed").size(12).style(text::secondary));
        }
        let mut badges = row![badge(format::problem_kind(p.kind), style::problem_color(p.kind))]
            .spacing(6)
            .align_y(Alignment::Center);
        if show_machine {
            badges = badges.push(badge(mp.machine_name, super::color(0x6b7280)));
        }
        rows = rows.push(
            card(
                row![
                    column![
                        badges,
                        text(p.title.clone().unwrap_or_default()).size(14),
                    ]
                    .spacing(4)
                    .width(220),
                    text(&p.detail)
                        .size(13)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                    actions,
                ]
                .spacing(16)
                .align_y(Alignment::Center),
            )
            .padding(12)
            .width(Fill),
        );
    }

    let pager = row![
        button(text("‹ Previous").size(13))
            .style(button::secondary)
            .on_press_maybe((page > 1).then_some(Message::ProblemPage(page - 1))),
        text(format!(
            "Page {page} of {pages} · showing {}-{} of {}",
            start + 1,
            end,
            items.len()
        ))
        .size(13)
        .style(text::secondary),
        button(text("Next ›").size(13))
            .style(button::secondary)
            .on_press_maybe((page < pages).then_some(Message::ProblemPage(page + 1))),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    column![scrollable(rows).height(Fill), pager]
        .spacing(10)
        .into()
}

fn kind_guidance(kind: ProblemKind) -> &'static str {
    match kind {
        ProblemKind::Duplicate => {
            "Multiple copies of the same movie or episode. Open a title to compare paths and Move to Trash."
        }
        ProblemKind::SplitShow => {
            "One TV show has episodes spread across multiple drives. Check Drives or move folders together."
        }
        ProblemKind::MissingEpisode => {
            "Gaps in episode numbering for a season. Open the title to see which episodes are missing."
        }
        ProblemKind::Naming => {
            "Missing year or TV episodes inside a Movies folder. Rename or move files into your TV folder."
        }
        ProblemKind::WrongDrive => {
            "Files on a drive configured for the other role (e.g. TV shows on a Movies drive). Check Drives / Settings."
        }
        ProblemKind::OrphanSubtitle => {
            "Subtitles with no matching video stem in the same folder (often inside a Subs/ subfolder)."
        }
        ProblemKind::PlexUnmatched => {
            "Files on disk not matched in Plex. Check Plex Settings, path mappings, or folder naming."
        }
        ProblemKind::PlexMissing => {
            "Entries Plex still lists whose file is missing from disk. Refresh/empty trash in Plex or check path."
        }
        ProblemKind::GameDuplicate => {
            "Game installed from multiple PC sources or same ROM title/system/region in two places."
        }
        ProblemKind::GameBroken => {
            "Launcher, playlist, or gamelist entry whose install folder or ROM file is missing."
        }
        ProblemKind::OrphanPrefix => {
            "Leftover Steam Proton or Faugus Wine prefix with no matching installed game."
        }
        ProblemKind::RomUnknown => {
            "ROM whose system could not be determined from its folder name or file extension."
        }
    }
}

fn remediation_screen(kind: ProblemKind) -> Option<(&'static str, Screen)> {
    match kind {
        ProblemKind::WrongDrive | ProblemKind::SplitShow => Some(("Open Drives", Screen::Drives)),
        ProblemKind::PlexUnmatched | ProblemKind::PlexMissing => {
            Some(("Plex Settings", Screen::Settings))
        }
        _ => None,
    }
}
