//! First launch: service address and token.

use iced::widget::{button, column, container, row, text, text_input};
use iced::{Element, Fill};

use crate::app::{App, Message};
use crate::style;

pub fn view(app: &App) -> Element<'_, Message> {
    let s = &app.settings;
    let connect = button(text(if app.connecting {
        "Connecting…"
    } else {
        "Connect"
    }))
    .padding([8, 20])
    .on_press_maybe((!app.connecting && !s.token.trim().is_empty()).then_some(Message::Connect));
    let skip = button(text("Skip for now"))
        .style(button::secondary)
        .padding([8, 16])
        .on_press(Message::SkipSetup);
    let mut form = column![
        text("Game Organizer").size(28),
        text("Connect to a Game Organizer service (gameorgd) on this PC or your home network.")
            .style(text::secondary),
        text("Service address").size(14),
        text_input("http://localhost:8741", &s.server)
            .on_input(Message::ServerChanged)
            .padding(8),
        text("Token").size(14),
        text_input("from /etc/gameorg/config.toml", &s.token)
            .on_input(Message::TokenChanged)
            .on_submit(Message::Connect)
            .secure(true)
            .padding(8),
        text("On the gaming PC, the token is in /etc/gameorg/config.toml (gameorg-setup prints it).")
            .size(12)
            .style(text::secondary),
        row![connect, skip].spacing(10),
    ]
    .spacing(10)
    .max_width(460);
    if let Some(e) = &app.error {
        form = form.push(
            container(text(e))
                .padding(10)
                .width(Fill)
                .style(style::error_banner),
        );
    }
    container(form).center(Fill).into()
}
