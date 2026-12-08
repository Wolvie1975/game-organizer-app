//! Theme and widget styles.

use iced::widget::{button, container};
use iced::{Background, Border, Color, Theme, color};

/// The default dark theme.
pub fn dark_theme() -> Theme {
    Theme::custom(
        "Media Organizer Dark".to_string(),
        iced::theme::Palette {
            background: color!(0x15171c),
            text: color!(0xe6e8ee),
            primary: color!(0x5b8def),
            success: color!(0x3fb37f),
            warning: color!(0xe0a43a),
            danger: color!(0xe5534b),
        },
    )
}

pub fn card(theme: &Theme) -> container::Style {
    let p = theme.extended_palette();
    container::Style {
        background: Some(Background::Color(p.background.weak.color)),
        border: Border {
            radius: 10.0.into(),
            width: 1.0,
            color: p.background.strong.color,
        },
        ..Default::default()
    }
}

/// A card that opens something: the card look, with a highlighted border on hover.
pub fn card_button(theme: &Theme, status: button::Status) -> button::Style {
    let p = theme.extended_palette();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(Background::Color(p.background.weak.color)),
        text_color: p.background.base.text,
        border: Border {
            radius: 10.0.into(),
            width: 1.0,
            color: if hovered {
                p.primary.base.color
            } else {
                p.background.strong.color
            },
        },
        ..Default::default()
    }
}

/// A card picked from elsewhere (a drive opened from Overview).
pub fn card_focused(theme: &Theme) -> container::Style {
    let p = theme.extended_palette();
    container::Style {
        border: Border {
            radius: 10.0.into(),
            width: 2.0,
            color: p.primary.base.color,
        },
        ..card(theme)
    }
}

pub fn sidebar(theme: &Theme) -> container::Style {
    let p = theme.extended_palette();
    container::Style {
        background: Some(Background::Color(p.background.weakest.color)),
        ..Default::default()
    }
}

pub fn error_banner(theme: &Theme) -> container::Style {
    let p = theme.extended_palette();
    container::Style {
        background: Some(Background::Color(p.danger.weak.color)),
        text_color: Some(p.danger.weak.text),
        border: Border {
            radius: 6.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn path_box(theme: &Theme) -> container::Style {
    let p = theme.extended_palette();
    container::Style {
        background: Some(Background::Color(p.background.base.color)),
        border: Border {
            radius: 6.0.into(),
            width: 1.0,
            color: p.background.strong.color,
        },
        ..Default::default()
    }
}

/// A small coloured label (drive badge, problem kind).
pub fn badge(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(Color { a: 0.22, ..c })),
        text_color: Some(c),
        border: Border {
            radius: 4.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn fill(c: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c)),
        border: Border {
            radius: 3.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Sidebar and filter chips: highlighted when active.
pub fn nav(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let p = theme.extended_palette();
        let bg = match (active, status) {
            (true, _) => Some(Background::Color(p.primary.weak.color)),
            (false, button::Status::Hovered | button::Status::Pressed) => {
                Some(Background::Color(p.background.strong.color))
            }
            _ => None,
        };
        button::Style {
            background: bg,
            text_color: if active {
                p.primary.weak.text
            } else {
                p.background.base.text
            },
            border: Border {
                radius: 6.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

/// A clickable row or tile with a subtle hover.
pub fn row_button(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let p = theme.extended_palette();
        // Selection is a border plus a light background, so secondary text
        // stays readable.
        let bg = match (selected, status) {
            (true, _) | (false, button::Status::Hovered) => {
                Some(Background::Color(p.background.strong.color))
            }
            _ => None,
        };
        let border = if selected {
            Border {
                radius: 6.0.into(),
                width: 2.0,
                color: p.primary.base.color,
            }
        } else {
            Border {
                radius: 6.0.into(),
                ..Default::default()
            }
        };
        button::Style {
            background: bg,
            text_color: p.background.base.text,
            border,
            ..Default::default()
        }
    }
}

/// Stable colour for a title tile, from its id.
pub fn tile_color(id: &str) -> Color {
    let h = id.bytes().fold(2166136261u32, |acc, b| {
        (acc ^ u32::from(b)).wrapping_mul(16777619)
    });
    let hue = (h % 360) as f32;
    hsl(hue, 0.42, 0.36)
}

/// Colours for the drive block map.
pub fn block_color(index: usize, label: &str) -> Color {
    match label {
        "Movies" => color!(0x5b8def),
        "Other TV" => color!(0x6b7280),
        "Other files" => color!(0x4b5060),
        "Other data" => color!(0x3a3f4b),
        "Free" => Color::from_rgba(1.0, 1.0, 1.0, 0.08),
        _ => {
            const SHOWS: [u32; 8] = [
                0x3fb37f, 0xe0a43a, 0xb07cf0, 0x4fc3d9, 0xe57399, 0x9ccc65, 0xf28c48, 0x7986cb,
            ];
            let c = SHOWS[index % SHOWS.len()];
            Color::from_rgb8((c >> 16) as u8, (c >> 8) as u8, c as u8)
        }
    }
}

pub fn problem_color(kind: mediaorg_api::ProblemKind) -> Color {
    use mediaorg_api::ProblemKind::*;
    match kind {
        Duplicate => color!(0xe0a43a),
        SplitShow | WrongDrive => color!(0x4fc3d9),
        MissingEpisode => color!(0xe57399),
        Naming => color!(0xb07cf0),
        OrphanSubtitle => color!(0x9ca3af),
        PlexUnmatched | PlexMissing => color!(0xf28c48),
        GameDuplicate | GameBroken => color!(0xe0a43a),
        OrphanPrefix | RomUnknown => color!(0xb07cf0),
    }
}

fn hsl(h: f32, s: f32, l: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color::from_rgb(r + m, g + m, b + m)
}
