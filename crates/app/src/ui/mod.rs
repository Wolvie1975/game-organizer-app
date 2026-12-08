//! Views. `view` draws the window: sidebar, error banner and current screen.

mod activity;
mod drives;
mod games;
mod library;
mod overview;
mod problems;
mod settings;
mod setup;

use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Color, Element, Fill, Length};

use crate::app::{App, Message, Screen};
use crate::{format, style};

pub fn view(app: &App) -> Element<'_, Message> {
    if app.setup {
        return setup::view(app);
    }
    let body = match app.screen {
        Screen::Overview => overview::view(app),
        Screen::Library => library::view(app),
        Screen::Drives => drives::view(app),
        Screen::Games => games::view(app),
        Screen::Problems => problems::view(app),
        Screen::Activity => activity::view(app),
        Screen::Settings => settings::view(app),
    };
    let mut main = column![].spacing(12).padding(20).width(Fill).height(Fill);
    if let Some(e) = &app.error {
        main = main.push(error_banner(e));
    }
    main = main.push(body);
    row![sidebar(app), main].into()
}

fn sidebar(app: &App) -> Element<'_, Message> {
    let mut nav = column![
        row![
            text("Game Organizer").size(18),
            Space::new().width(Fill),
            text(format!("v{}", env!("CARGO_PKG_VERSION")))
                .size(11)
                .style(text::secondary),
        ]
        .align_y(Alignment::Center),
        Space::new().height(16),
    ]
    .spacing(4);
    for s in Screen::ALL {
        if s == Screen::Library && !app.has_media() {
            continue;
        }
        if s == Screen::Games && !app.has_games() {
            continue;
        }
        let mut label = row![text(s.label())].spacing(8).align_y(Alignment::Center);
        if s == Screen::Problems {
            let n = app.total_problem_count();
            if n > 0 {
                label = label
                    .push(Space::new().width(Fill))
                    .push(text(n.to_string()).size(12));
            }
        }
        nav = nav.push(
            button(label.width(Fill))
                .width(Fill)
                .padding([8, 12])
                .style(style::nav(app.screen == s))
                .on_press(Message::Navigate(s)),
        );
    }
    let mut footer = column![].spacing(4);
    for (idx, m) in app.machines.iter().enumerate() {
        let scanning = m.status.as_ref().is_some_and(|st| st.scanning);
        let (dot, state) = match &m.status {
            Some(st) if st.scanning => (color(0xe0a43a), "Scanning…".to_string()),
            Some(st) if st.watching => (color(0x3fb37f), "Watching live".to_string()),
            Some(_) => (color(0x9ca3af), "Connected".to_string()),
            None if m.offline_since.is_some() => (color(0xe5534b), "Offline".to_string()),
            None => (color(0x9ca3af), "Connecting…".to_string()),
        };
        let mut status_row = row![
            text("●").color(dot).size(11),
            text(format!("{}: {state}", m.config.name)).size(12),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if scanning {
            status_row = status_row.push(
                button(text("Stop").size(11))
                    .style(button::danger)
                    .padding([2, 6])
                    .on_press(Message::StopScan(idx)),
            );
        }
        footer = footer.push(status_row);
    }
    if let Some(m) = app.machines.first() {
        footer = footer.push(
            text(match &m.status {
                Some(s) => format!("service {} · app {}", s.version, env!("CARGO_PKG_VERSION")),
                None => format!("app {}", env!("CARGO_PKG_VERSION")),
            })
            .size(11)
            .style(text::secondary),
        );
    }
    container(column![nav, Space::new().height(Fill), footer].height(Fill))
        .width(200)
        .height(Fill)
        .padding(16)
        .style(style::sidebar)
        .into()
}

fn error_banner(e: &str) -> Element<'_, Message> {
    container(
        row![
            text(e).width(Fill),
            button(text("Dismiss").size(13))
                .style(button::text)
                .on_press(Message::DismissError)
        ]
        .align_y(Alignment::Center)
        .spacing(12),
    )
    .padding([8, 12])
    .width(Fill)
    .style(style::error_banner)
    .into()
}

// ----- shared pieces -----

pub fn color(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub fn heading(title: &str) -> Element<'_, Message> {
    text(title).size(24).into()
}

pub fn section(title: &str) -> Element<'_, Message> {
    text(title).size(16).style(text::secondary).into()
}

pub fn card<'a>(content: impl Into<Element<'a, Message>>) -> container::Container<'a, Message> {
    container(content).padding(16).style(style::card)
}

pub fn badge<'a>(label: impl text::IntoFragment<'a>, c: Color) -> Element<'a, Message> {
    container(text(label).size(12))
        .padding([2, 8])
        .style(style::badge(c))
        .into()
}

pub fn drive_badge(label: &str) -> Element<'_, Message> {
    let c = match label {
        "split" => color(0x4fc3d9),
        "both" => color(0xe0a43a),
        _ => color(0x9ca3af),
    };
    badge(label, c)
}

/// Used/total bar for a drive.
pub fn usage_bar<'a>(total: Option<i64>, free: Option<i64>) -> Element<'a, Message> {
    match (total, free) {
        (Some(t), Some(f)) if t > 0 => {
            let used = (t - f).max(0);
            column![
                iced::widget::progress_bar(0.0..=1.0, used as f32 / t as f32).girth(8),
                text(format!(
                    "{} used of {} · {} free",
                    format::bytes(used),
                    format::bytes(t),
                    format::bytes(f)
                ))
                .size(12)
                .style(text::secondary),
            ]
            .spacing(4)
            .into()
        }
        _ => text("Size unknown until the drive is scanned")
            .size(12)
            .style(text::secondary)
            .into(),
    }
}

pub fn empty<'a>(msg: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    container(text(msg).style(text::secondary))
        .padding(24)
        .width(Fill)
        .center_x(Length::Fill)
        .into()
}

/// "Saved to …" with Open / Show in folder, after an export or backup.
pub fn export_note(app: &App) -> Option<Element<'_, Message>> {
    let e = &app.export;
    if e.busy {
        return Some(text("Preparing the file…").size(13).into());
    }
    Some(match e.last.as_ref()? {
        Ok(path) => {
            let mut r = row![text(format!("Saved to {path}")).size(13)]
                .spacing(10)
                .align_y(Alignment::Center);
            if !path.ends_with(".db") {
                r = r.push(
                    button(text("Open").size(12))
                        .style(button::secondary)
                        .on_press(Message::OpenPath(path.clone())),
                );
            }
            r.push(
                button(text("Show in folder").size(12))
                    .style(button::text)
                    .on_press(Message::OpenPath(format::parent(path).to_string())),
            )
            .into()
        }
        Err(err) => text(format!("Export failed: {err}"))
            .size(13)
            .color(color(0xe5534b))
            .into(),
    })
}
