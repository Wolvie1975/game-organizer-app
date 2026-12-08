//! Library: filters, title grid, paging and the detail panel with exact file
//! locations.

use iced::widget::{
    Space, button, column, container, grid, image, row, scrollable, text, text_input,
};
use iced::{Alignment, ContentFit, Element, Fill};
use mediaorg_api::{FileInfo, PlexInfo, TitleDetail, TitleKind, TitleSummary};

use super::{badge, card, drive_badge, empty, heading};
use crate::app::{App, LibFilter, Message, PER_PAGE};
use crate::{format, style};

pub fn view(app: &App) -> Element<'_, Message> {
    let l = &app.library;
    let search = text_input("Search titles…", &l.search)
        .on_input(Message::LibrarySearch)
        .padding(8)
        .width(320);

    let active = l.filter.clone().unwrap_or(LibFilter::All);
    let chip = |label: String, f: LibFilter| {
        button(text(label).size(13))
            .padding([6, 12])
            .style(style::nav(active == f))
            .on_press(Message::LibraryFilter(f))
    };
    let mut chips = row![
        chip("All".into(), LibFilter::All),
        chip("Movies".into(), LibFilter::Movies),
        chip("TV".into(), LibFilter::Tv)
    ]
    .spacing(6);
    for d in app
        .media_machine()
        .and_then(|m| m.drives.as_ref())
        .into_iter()
        .flatten()
    {
        chips = chips.push(chip(d.label.clone(), LibFilter::Drive(d.label.clone())));
    }
    chips = chips.push(chip("Has problems".into(), LibFilter::Problems));

    let mut alpha = row![
        button(text("All").size(12))
            .padding([3, 8])
            .style(style::nav(l.initial.is_none()))
            .on_press(Message::LibraryInitial(None)),
        button(text("#").size(12))
            .padding([3, 8])
            .style(style::nav(l.initial.as_deref() == Some("#")))
            .on_press(Message::LibraryInitial(Some("#".into()))),
    ]
    .spacing(4);
    for ch in 'A'..='Z' {
        let key = ch.to_ascii_lowercase().to_string();
        let active_ch = l.initial.as_deref() == Some(key.as_str());
        alpha = alpha.push(
            button(text(ch.to_string()).size(12))
                .padding([3, 7])
                .style(style::nav(active_ch))
                .on_press(Message::LibraryInitial(Some(key))),
        );
    }
    let alpha_bar = scrollable(alpha).direction(scrollable::Direction::Horizontal(
        scrollable::Scrollbar::new().width(4).scroller_width(4),
    ));

    let header =
        row![heading("Library"), Space::new().width(Fill), search].align_y(Alignment::Center);

    let body: Element<'_, Message> = match &l.result {
        None => empty("Loading…"),
        Some(p) if p.items.is_empty() => empty(if l.search.trim().is_empty() {
            "Nothing here yet."
        } else {
            "No titles match your search."
        }),
        Some(p) => {
            let selected = l.detail.as_ref().map(|d| d.summary.title_id.as_str());
            let tiles = p
                .items
                .iter()
                .map(|t| tile(app, t, Some(t.title_id.as_str()) == selected));
            let pages = ((p.total + i64::from(PER_PAGE) - 1) / i64::from(PER_PAGE)).max(1) as u32;
            let pager = row![
                button(text("‹ Previous").size(13))
                    .style(button::secondary)
                    .on_press_maybe((p.page > 1).then_some(Message::LibraryPage(p.page - 1))),
                text(format!("Page {} of {pages} · {} titles", p.page, p.total))
                    .size(13)
                    .style(text::secondary),
                button(text("Next ›").size(13))
                    .style(button::secondary)
                    .on_press_maybe((p.page < pages).then_some(Message::LibraryPage(p.page + 1))),
            ]
            .spacing(12)
            .align_y(Alignment::Center);
            column![
                scrollable(
                    grid(tiles)
                        .fluid(170)
                        .spacing(14)
                        .height(grid::Sizing::AspectRatio(0.62))
                )
                .height(Fill),
                pager
            ]
            .spacing(10)
            .into()
        }
    };

    let mut content = row![container(body).width(Fill).height(Fill)].spacing(16);
    if let Some(d) = &l.detail {
        content = content.push(detail_panel(app, d));
    } else if l.detail_loading.is_some() {
        content = content.push(card(text("Loading…")).width(460).height(Fill));
    }
    column![header, chips, alpha_bar, content]
        .spacing(10)
        .into()
}

/// The Plex poster, or a coloured tile with initials.
fn poster<'a>(app: &'a App, title_id: &str, title: &str, size: f32) -> Element<'a, Message> {
    match app.posters.get(title_id) {
        Some(Some(h)) => image(h.clone())
            .content_fit(ContentFit::Cover)
            .width(Fill)
            .height(Fill)
            .into(),
        _ => container(text(format::initials(title)).size(size))
            .center(Fill)
            .height(Fill)
            .style(style::fill(style::tile_color(title_id)))
            .into(),
    }
}

fn tile<'a>(app: &'a App, t: &'a TitleSummary, selected: bool) -> Element<'a, Message> {
    let poster = poster(app, &t.title_id, &t.title, 40.0);
    let sub = match t.kind {
        TitleKind::Movie => t
            .year
            .map(|y| y.to_string())
            .unwrap_or_else(|| "no year".into()),
        TitleKind::Show => format!(
            "{} season{}",
            t.season_count,
            if t.season_count == 1 { "" } else { "s" }
        ),
    };
    let mut meta = row![
        text(sub).size(12).style(text::secondary),
        Space::new().width(Fill),
        drive_badge(&t.drive_badge)
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    if t.problem_count > 0 {
        meta = meta.push(badge(t.problem_count.to_string(), super::color(0xe0a43a)));
    }
    button(
        column![
            poster,
            container(
                text(&t.title)
                    .size(14)
                    .wrapping(text::Wrapping::WordOrGlyph)
            )
            .height(38)
            .clip(true),
            meta
        ]
        .spacing(6),
    )
    .padding(6)
    .style(style::row_button(selected))
    .on_press(Message::OpenTitle(t.title_id.clone()))
    .into()
}

fn detail_panel<'a>(app: &'a App, d: &'a TitleDetail) -> Element<'a, Message> {
    let l = &app.library;
    let s = &d.summary;
    let year = s.year.map(|y| format!(" ({y})")).unwrap_or_default();
    let kind = match s.kind {
        TitleKind::Movie => "Movie".to_string(),
        TitleKind::Show => {
            format!(
                "Show · {} season{} · {} episode files",
                s.season_count,
                if s.season_count == 1 { "" } else { "s" },
                s.video_count
            )
        }
    };
    let mut about = column![
        row![
            text(format!("{}{year}", s.title)).size(20).width(Fill),
            button(text("✕"))
                .style(button::text)
                .on_press(Message::CloseDetail)
        ]
        .align_y(Alignment::Center),
        text(format!(
            "{kind} · {} · on {}",
            format::bytes(s.size_bytes),
            s.drives.join(", ")
        ))
        .size(13)
        .style(text::secondary),
    ]
    .spacing(6)
    .width(Fill);
    if let Some(p) = &d.plex {
        about = about.push(text(plex_line(s.kind, p)).size(13).style(text::secondary));
    }
    let header: Element<'a, Message> = if d.has_poster {
        row![
            container(poster(app, &s.title_id, &s.title, 24.0))
                .width(84)
                .height(126),
            about
        ]
        .spacing(12)
        .into()
    } else {
        about.into()
    };
    let mut col = column![header].spacing(10);

    for p in &d.problems {
        col = col.push(
            row![
                badge(format::problem_kind(p.kind), style::problem_color(p.kind)),
                text(&p.detail)
                    .size(12)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }

    // Season chips with the drive each season is on.
    let files: Vec<&FileInfo> = if s.kind == TitleKind::Show && !d.seasons.is_empty() {
        let mut chips = row![].spacing(6);
        for season in &d.seasons {
            let label = format!("S{:02} · {}", season.season, season.drives.join("+"));
            chips = chips.push(
                button(text(label).size(12))
                    .padding([4, 10])
                    .style(style::nav(l.season == Some(season.season)))
                    .on_press(Message::SelectSeason(season.season)),
            );
        }
        col = col.push(
            scrollable(chips).direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            )),
        );
        d.files
            .iter()
            .filter(|f| f.season == l.season || (f.season.is_none() && l.season.is_none()))
            .collect()
    } else {
        d.files.iter().collect()
    };

    let mut list = column![].spacing(4);
    for f in &files {
        list = list.push(file_row(f, l.selected_file == Some(f.id)));
    }
    if !d.orphan_subtitles.is_empty() {
        list = list.push(
            text("Subtitles with no matching video")
                .size(12)
                .style(text::secondary),
        );
        for f in &d.orphan_subtitles {
            list = list.push(file_row(f, l.selected_file == Some(f.id)));
        }
    }
    col = col.push(scrollable(list).height(Fill));

    // The selected file's full path, copyable.
    let selected = d
        .files
        .iter()
        .chain(&d.orphan_subtitles)
        .find(|f| Some(f.id) == l.selected_file);
    if let Some(f) = selected {
        let mut actions = row![
            button(text("Copy full path").size(13)).on_press(Message::CopyPath(f.abs_path.clone())),
        ]
        .spacing(8);
        if app.folder_target(&f.abs_path).is_some() {
            actions = actions.push(
                button(text("Open folder").size(13))
                    .style(button::secondary)
                    .on_press(Message::OpenFolder(f.abs_path.clone())),
            );
        }
        if app.file_target(&f.abs_path).is_some() {
            actions = actions.push(Space::new().width(Fill));
            if l.confirm_trash == Some(f.id) {
                actions = actions
                    .push(
                        button(
                            text(if l.trashing {
                                "Trashing…"
                            } else {
                                "Confirm Trash"
                            })
                            .size(13),
                        )
                        .style(button::danger)
                        .on_press_maybe(
                            (!l.trashing).then_some(Message::ConfirmTrash(f.abs_path.clone())),
                        ),
                    )
                    .push(
                        button(text("Cancel").size(13))
                            .style(button::secondary)
                            .on_press_maybe((!l.trashing).then_some(Message::CancelTrash)),
                    );
            } else {
                actions = actions.push(
                    button(text("Move to Trash").size(13))
                        .style(button::danger)
                        .on_press(Message::RequestTrash(f.id)),
                );
            }
        }
        col = col.push(
            container(
                column![
                    text("Full path").size(12).style(text::secondary),
                    text_input("", &f.abs_path)
                        .on_input(|_| Message::Noop)
                        .size(13)
                        .padding(6),
                    actions
                ]
                .spacing(6),
            )
            .padding(10)
            .style(style::path_box),
        );
    }
    card(col).width(460).height(Fill).into()
}

fn file_row(f: &FileInfo, selected: bool) -> Element<'_, Message> {
    let ep = match (f.season, f.episode, f.episode_end) {
        (Some(s), Some(e), Some(end)) => format!("S{s:02}E{e:02}-E{end:02}  "),
        (Some(s), Some(e), None) => format!("S{s:02}E{e:02}  "),
        _ => String::new(),
    };
    let mut details = vec![
        format::bytes(f.size_bytes),
        format!("modified {}", format::mtime(f.mtime)),
    ];
    if let Some(q) = &f.quality {
        details.push(q.clone());
    }
    if !f.subtitles.is_empty() {
        details.push(format!(
            "{} subtitle{}",
            f.subtitles.len(),
            if f.subtitles.len() == 1 { "" } else { "s" }
        ));
    }
    if !f.drive_mounted {
        details.push("drive offline".into());
    }
    if f.in_plex == Some(false) {
        details.push("not in Plex".into());
    }
    let mut info = column![
        text(format!("{ep}{}", format::file_name(&f.rel_path)))
            .size(13)
            .wrapping(text::Wrapping::WordOrGlyph),
        text(format::parent(&f.abs_path).to_string())
            .size(11)
            .style(text::secondary)
            .wrapping(text::Wrapping::WordOrGlyph),
        row![
            drive_badge(&f.drive),
            text(details.join(" · ")).size(11).style(text::secondary)
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(3);
    if selected {
        for sub in &f.subtitles {
            info = info.push(
                text(format!("+ {}", format::file_name(sub)))
                    .size(11)
                    .style(text::secondary),
            );
        }
    }
    button(info)
        .width(Fill)
        .padding(8)
        .style(style::row_button(selected))
        .on_press(Message::SelectFile(f.id))
        .into()
}

/// "Plex: watched · 3 plays · last 2024-05-01" or "Plex: 4 of 10 episodes watched · …".
fn plex_line(kind: TitleKind, p: &PlexInfo) -> String {
    let mut parts = vec![match kind {
        TitleKind::Movie if p.watched > 0 => "Plex: watched".to_string(),
        TitleKind::Movie => "Plex: not watched".to_string(),
        TitleKind::Show => format!("Plex: {} of {} episodes watched", p.watched, p.items),
    }];
    if p.view_count > 1 || (kind == TitleKind::Show && p.view_count > 0) {
        parts.push(format::count(p.view_count, "play"));
    }
    if let Some(t) = p.last_viewed_at {
        parts.push(format!("last {}", format::mtime(t)));
    }
    parts.join(" · ")
}
