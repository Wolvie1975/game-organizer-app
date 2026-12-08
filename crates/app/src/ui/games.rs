//! Games screen: Library (grid), Shelves, Storage (disk breakdown + table +
//! Needs attention), and Detail panel.

use std::fmt;

use iced::widget::{
    Space, button, column, container, grid, image, pick_list, row, scrollable, text, text_input,
};
use iced::{Alignment, ContentFit, Element, Fill};
use mediaorg_api::{
    GameDetail, GameSort, GameSource, GameSummary, ProblemKind, ReportFormat, ReportKind,
};

use super::{badge, card, empty, heading, section, usage_bar};
use crate::app::{App, GamesFilter, GamesTab, Message, PER_PAGE};
use crate::{format, style};

#[derive(Debug, Clone, PartialEq, Eq)]
struct SystemChoice(Option<String>, String);

impl fmt::Display for SystemChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SortChoice(GameSort);

impl fmt::Display for SortChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            GameSort::Title => "Sort: Title",
            GameSort::Size => "Sort: Size",
            GameSort::LastPlayed => "Sort: Last played",
        })
    }
}

pub fn view(app: &App) -> Element<'_, Message> {
    let g = &app.games_ui;
    let tabs = row![
        tab_btn("Library", GamesTab::Library, g.tab == GamesTab::Library),
        tab_btn("Shelves", GamesTab::Shelves, g.tab == GamesTab::Shelves),
        tab_btn("Storage", GamesTab::Storage, g.tab == GamesTab::Storage),
        Space::new().width(Fill),
        text("Export").size(13).style(text::secondary),
        button(text("CSV").size(12))
            .style(button::secondary)
            .on_press_maybe((!app.export.busy).then_some(Message::Export(
                ReportKind::GamesInventory,
                ReportFormat::Csv,
                None,
            ))),
        button(text("HTML").size(12))
            .style(button::secondary)
            .on_press_maybe((!app.export.busy).then_some(Message::Export(
                ReportKind::GamesInventory,
                ReportFormat::Html,
                None,
            ))),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let body = match g.tab {
        GamesTab::Library => library_view(app),
        GamesTab::Shelves => shelves_view(app),
        GamesTab::Storage => storage_view(app),
    };

    let main_col = column![heading("Games"), tabs, body]
        .spacing(12)
        .width(Fill)
        .height(Fill);

    if let Some(detail) = &g.detail {
        row![main_col, detail_panel(app, detail)].spacing(20).into()
    } else {
        main_col.into()
    }
}

fn tab_btn(label: &str, tab: GamesTab, active: bool) -> Element<'_, Message> {
    button(text(label).size(13))
        .padding([6, 14])
        .style(style::nav(active))
        .on_press(Message::GamesTabSelected(tab))
        .into()
}

// ----- Library view -----

fn library_view(app: &App) -> Element<'_, Message> {
    let g = &app.games_ui;
    let search = text_input("Search games or ROMs…", &g.search)
        .on_input(Message::GamesSearch)
        .padding(8)
        .width(280);

    let sort_choices = vec![
        SortChoice(GameSort::Title),
        SortChoice(GameSort::Size),
        SortChoice(GameSort::LastPlayed),
    ];
    let sort_pick = pick_list(sort_choices, Some(SortChoice(g.sort)), |c: SortChoice| {
        Message::GamesSortChanged(c.0)
    })
    .width(160);

    let mut sys_choices = vec![SystemChoice(None, "All systems".into())];
    if let Some(shelves) = &g.shelves {
        for s in &shelves.by_system {
            sys_choices.push(SystemChoice(Some(s.key.clone()), s.label.clone()));
        }
    }
    let active_sys = sys_choices
        .iter()
        .find(|c| c.0 == g.system)
        .cloned()
        .unwrap_or_else(|| SystemChoice(None, "All systems".into()));
    let sys_pick = pick_list(sys_choices, Some(active_sys), |c: SystemChoice| {
        Message::GamesSystemChanged(c.0)
    })
    .width(170);

    let chip = |label: &'static str, f: GamesFilter| {
        button(text(label).size(12))
            .padding([5, 10])
            .style(style::nav(g.filter == f))
            .on_press(Message::GamesFilterChanged(f))
    };

    let mut chips = row![
        chip("All", GamesFilter::All),
        chip("PC", GamesFilter::Pc),
        chip("Emulated", GamesFilter::Emulated),
    ]
    .spacing(6);
    for src in GameSource::ALL {
        chips = chips.push(chip(src.label(), GamesFilter::Source(src)));
    }
    chips = chips.push(chip("Has problems", GamesFilter::Problems));

    let mut alpha = row![
        button(text("All").size(12))
            .padding([3, 8])
            .style(style::nav(g.initial.is_none()))
            .on_press(Message::GamesInitial(None)),
        button(text("#").size(12))
            .padding([3, 8])
            .style(style::nav(g.initial.as_deref() == Some("#")))
            .on_press(Message::GamesInitial(Some("#".into()))),
    ]
    .spacing(2);
    for ch in 'a'..='z' {
        let s = ch.to_string();
        let label = ch.to_ascii_uppercase().to_string();
        alpha = alpha.push(
            button(text(label).size(12))
                .padding([3, 7])
                .style(style::nav(g.initial.as_deref() == Some(s.as_str())))
                .on_press(Message::GamesInitial(Some(s))),
        );
    }

    let content: Element<'_, Message> = match &g.result {
        None => empty("Loading…"),
        Some(page) if page.items.is_empty() => empty("No games match the current filter."),
        Some(page) => {
            let cards: Vec<Element<'_, Message>> = page
                .items
                .iter()
                .map(|item| game_card(app, item))
                .collect();
            let tiles = grid(cards).spacing(14).columns(5);
            let pages = (page.total.max(1) as u32).div_ceil(PER_PAGE).max(1);
            let pager = row![
                button(text("‹ Previous").size(13))
                    .style(button::secondary)
                    .on_press_maybe((page.page > 1).then_some(Message::GamesPage(page.page - 1))),
                text(format!(
                    "Page {} of {} ({} games)",
                    page.page, pages, page.total
                ))
                .size(13)
                .style(text::secondary),
                button(text("Next ›").size(13))
                    .style(button::secondary)
                    .on_press_maybe(
                        (page.page < pages).then_some(Message::GamesPage(page.page + 1))
                    ),
            ]
            .spacing(12)
            .align_y(Alignment::Center);

            column![scrollable(tiles).height(Fill), pager]
                .spacing(10)
                .height(Fill)
                .into()
        }
    };

    column![
        row![search, sys_pick, sort_pick]
            .spacing(12)
            .align_y(Alignment::Center),
        chips,
        alpha,
        content
    ]
    .spacing(10)
    .height(Fill)
    .into()
}

fn game_card<'a>(app: &'a App, g: &'a GameSummary) -> Element<'a, Message> {
    let cover: Element<'a, Message> = match app.game_covers.get(&g.id).and_then(|h| h.as_ref()) {
        Some(handle) => container(
            image(handle.clone())
                .width(Fill)
                .height(140)
                .content_fit(ContentFit::Cover),
        )
        .width(Fill)
        .height(140)
        .into(),
        None => container(text(format::initials(&g.title)).size(28))
            .width(Fill)
            .height(140)
            .center_x(Fill)
            .center_y(140)
            .style(style::fill(style::tile_color(&g.title_key)))
            .into(),
    };

    let sub_left = g
        .system
        .as_deref()
        .filter(|s| *s != "pc")
        .map(str::to_string)
        .or_else(|| g.runner.clone())
        .unwrap_or_else(|| g.kind.as_str().to_string());
    let size_txt = g
        .size_bytes
        .map(format::bytes)
        .unwrap_or_else(|| "—".into());

    let mut badges = row![badge(g.source.label(), super::color(0x4fc3d9))]
        .spacing(6)
        .align_y(Alignment::Center);
    if g.problem_count > 0 {
        badges = badges.push(badge(
            format!("{}!", g.problem_count),
            super::color(0xe0a43a),
        ));
    }

    let selected = app
        .games_ui
        .detail
        .as_ref()
        .is_some_and(|d| d.title_key == g.title_key);

    button(
        column![
            cover,
            text(&g.title).size(14).wrapping(text::Wrapping::Word),
            badges,
            text(format!("{sub_left} · {size_txt}"))
                .size(12)
                .style(text::secondary),
        ]
        .spacing(6),
    )
    .padding(10)
    .width(Fill)
    .style(style::row_button(selected))
    .on_press(Message::OpenGame(g.id))
    .into()
}

// ----- Shelves view -----

fn shelves_view(app: &App) -> Element<'_, Message> {
    let Some(shelves) = &app.games_ui.shelves else {
        return empty("Loading shelves…");
    };
    if shelves.by_source.is_empty() && shelves.by_system.is_empty() {
        return empty("No games catalogued yet.");
    }

    let mut left = column![section("Shelves")].spacing(6).width(220);
    for s in &shelves.by_source {
        left = left.push(
            row![
                text(&s.label).size(13).width(Fill),
                text(s.count.to_string()).size(12).style(text::secondary),
            ]
            .align_y(Alignment::Center),
        );
    }
    if !shelves.by_system.is_empty() {
        left = left.push(Space::new().height(8)).push(section("Systems"));
        for s in &shelves.by_system {
            left = left.push(
                row![
                    text(&s.label).size(13).width(Fill),
                    text(s.count.to_string()).size(12).style(text::secondary),
                ]
                .align_y(Alignment::Center),
            );
        }
    }

    let mut main = column![].spacing(12).width(Fill);
    if !shelves.by_source.is_empty() {
        main = main.push(section("By source"));
        for s in &shelves.by_source {
            let src = GameSource::ALL
                .into_iter()
                .find(|gs| gs.as_str() == s.key);
            main = main.push(
                card(
                    row![
                        column![
                            text(&s.label).size(15),
                            text(format!(
                                "{} · {}",
                                format::count(s.count, "game"),
                                format::bytes(s.total_bytes)
                            ))
                            .size(12)
                            .style(text::secondary),
                        ]
                        .spacing(4)
                        .width(Fill),
                        button(text("See all →").size(12))
                            .style(button::secondary)
                            .on_press(Message::JumpToGamesShelf(src, None)),
                    ]
                    .align_y(Alignment::Center),
                )
                .padding(12)
                .width(Fill),
            );
        }
    }
    if !shelves.by_system.is_empty() {
        main = main.push(section("By system"));
        for s in &shelves.by_system {
            let sys_key = s.key.clone();
            main = main.push(
                card(
                    row![
                        column![
                            text(&s.label).size(15),
                            text(format!(
                                "{} · {}",
                                format::count(s.count, "ROM"),
                                format::bytes(s.total_bytes)
                            ))
                            .size(12)
                            .style(text::secondary),
                        ]
                        .spacing(4)
                        .width(Fill),
                        button(text("See all →").size(12))
                            .style(button::secondary)
                            .on_press(Message::JumpToGamesShelf(None, Some(sys_key))),
                    ]
                    .align_y(Alignment::Center),
                )
                .padding(12)
                .width(Fill),
            );
        }
    }

    row![
        scrollable(left).height(Fill),
        scrollable(main).height(Fill),
    ]
    .spacing(20)
    .height(Fill)
    .into()
}

// ----- Storage view -----

fn storage_view(app: &App) -> Element<'_, Message> {
    let g = &app.games_ui;
    let mut left = column![].spacing(12).width(Fill);

    match &g.storage {
        None => left = left.push(empty("Loading storage…")),
        Some(st) if st.disks.is_empty() => left = left.push(empty("No disks detected yet.")),
        Some(st) => {
            let mut disks_row = row![].spacing(12);
            for d in &st.disks {
                let mut col = column![
                    text(&d.label).size(16),
                    text(&d.root).size(11).style(text::secondary),
                    usage_bar(d.total_bytes, d.free_bytes),
                ]
                .spacing(6);
                for sb in &d.by_source {
                    col = col.push(
                        row![
                            badge(sb.source.label(), super::color(0x4fc3d9)),
                            Space::new().width(Fill),
                            text(format!("{} ({})", format::bytes(sb.bytes), sb.count)).size(12),
                        ]
                        .align_y(Alignment::Center),
                    );
                }
                disks_row = disks_row.push(card(col).padding(12).width(Fill));
            }
            left = left.push(disks_row);
        }
    }

    let search = text_input("Filter storage table…", &g.search)
        .on_input(Message::GamesSearch)
        .padding(8)
        .width(260);
    let sort_choices = vec![
        SortChoice(GameSort::Size),
        SortChoice(GameSort::Title),
        SortChoice(GameSort::LastPlayed),
    ];
    let sort_pick = pick_list(sort_choices, Some(SortChoice(g.sort)), |c: SortChoice| {
        Message::GamesSortChanged(c.0)
    })
    .width(160);
    left = left.push(row![search, sort_pick].spacing(12).align_y(Alignment::Center));

    let mut table = column![].spacing(4);
    if let Some(page) = &g.storage_result {
        for item in &page.items {
            let size_s = item
                .size_bytes
                .map(format::bytes)
                .unwrap_or_else(|| "—".into());
            let last_s = item
                .last_played
                .map(|_| "played".to_string())
                .unwrap_or_else(|| "never".into());
            table = table.push(
                button(
                    row![
                        text(&item.title).size(13).width(180),
                        column![badge(item.source.label(), super::color(0x4fc3d9))].width(110),
                        text(item.kind.as_str()).size(12).width(70),
                        text(size_s).size(12).width(80),
                        text(&item.install_path)
                            .size(11)
                            .style(text::secondary)
                            .width(Fill),
                        text(last_s).size(11).style(text::secondary).width(60),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([6, 8])
                .width(Fill)
                .style(style::row_button(false))
                .on_press(Message::OpenGame(item.id)),
            );
        }
    }
    left = left.push(scrollable(table).height(Fill));

    // Needs attention panel
    let mut right = column![section("Needs attention")].spacing(8).width(320);
    let game_probs: Vec<_> = app
        .merged_problems()
        .into_iter()
        .filter(|mp| ProblemKind::GAMES.contains(&mp.problem.kind))
        .collect();
    if game_probs.is_empty() {
        right = right.push(
            text("No leftover prefixes, duplicates, broken entries, or unknown ROMs.")
                .size(13)
                .style(text::secondary),
        );
    } else {
        for mp in game_probs.iter().take(40) {
            let p = mp.problem;
            right = right.push(
                card(
                    column![
                        badge(format::problem_kind(p.kind), style::problem_color(p.kind)),
                        text(&p.detail).size(12),
                    ]
                    .spacing(4),
                )
                .padding(10)
                .width(Fill),
            );
        }
    }

    row![left, scrollable(right).height(Fill)]
        .spacing(20)
        .height(Fill)
        .into()
}

// ----- Detail panel -----

fn detail_panel<'a>(app: &'a App, d: &'a GameDetail) -> Element<'a, Message> {
    let mut col = column![
        row![
            text(&d.title).size(18).width(Fill),
            button(text("✕").size(14))
                .style(button::text)
                .on_press(Message::CloseGameDetail),
        ]
        .align_y(Alignment::Center),
        text(format!(
            "{} · {}",
            d.kind.as_str(),
            d.system.as_deref().unwrap_or("—")
        ))
        .size(12)
        .style(text::secondary),
    ]
    .spacing(10);

    for inst in &d.installs {
        let mut ic = column![
            row![
                badge(inst.source.label(), super::color(0x4fc3d9)),
                Space::new().width(Fill),
                text(
                    inst.size_bytes
                        .map(format::bytes)
                        .unwrap_or_else(|| "—".into())
                )
                .size(13),
            ]
            .align_y(Alignment::Center),
            text(&inst.install_path)
                .size(12)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(6);

        if let Some(runner) = &inst.runner {
            ic = ic.push(
                text(format!(
                    "Runner: {runner}{}",
                    inst.platform
                        .as_deref()
                        .map(|p| format!(" ({p})"))
                        .unwrap_or_default()
                ))
                .size(12)
                .style(text::secondary),
            );
        }
        if let Some(pfx) = &inst.prefix_path {
            ic = ic.push(
                text(format!("Prefix: {pfx}"))
                    .size(11)
                    .style(text::secondary)
                    .wrapping(text::Wrapping::WordOrGlyph),
            );
        }
        if let Some(mins) = inst.playtime_min {
            ic = ic.push(
                text(format!("Playtime: {} h {} m", mins / 60, mins % 60))
                    .size(12)
                    .style(text::secondary),
            );
        }
        if !inst.files.is_empty() {
            ic = ic.push(
                text(format!("Files ({}):", inst.files.len()))
                    .size(12)
                    .style(text::secondary),
            );
            for f in &inst.files {
                ic = ic.push(
                    text(&f.abs_path)
                        .size(11)
                        .wrapping(text::Wrapping::WordOrGlyph),
                );
            }
        }
        ic = ic.push(
            row![
                button(text("Copy full path").size(12))
                    .style(button::secondary)
                    .on_press(Message::CopyPath(inst.install_path.clone())),
                button(text("Open folder").size(12))
                    .style(button::secondary)
                    .on_press(Message::OpenGamesFolder(inst.install_path.clone())),
            ]
            .spacing(8),
        );
        col = col.push(card(ic).padding(12).width(Fill));
    }

    if !d.problems.is_empty() {
        col = col.push(section("Problems"));
        for p in &d.problems {
            col = col.push(
                card(
                    column![
                        badge(format::problem_kind(p.kind), style::problem_color(p.kind)),
                        text(&p.detail).size(12),
                    ]
                    .spacing(4),
                )
                .padding(10)
                .width(Fill),
            );
        }
    }

    let _ = app;
    container(scrollable(col).height(Fill))
        .width(360)
        .height(Fill)
        .padding(14)
        .style(style::card)
        .into()
}
