//! `mediaorg`: the Media Organizer desktop app. Reads everything through
//! the `mediaorgd` HTTP API; never touches the drives or the catalog.

mod app;
mod client;
mod config;
mod format;
mod style;
mod ui;

use app::App;

fn window_settings() -> iced::window::Settings {
    #[allow(unused_mut)]
    let mut s = iced::window::Settings::default();
    #[cfg(target_os = "linux")]
    {
        // Matches `media-organizer.desktop`, so GNOME shows the launcher's
        // name and icon for the window.
        s.platform_specific.application_id = "media-organizer".to_string();
    }
    s
}

fn main() -> iced::Result {
    iced::application(App::boot, App::update, App::view)
        .window(window_settings())
        .title(App::title)
        .theme(App::theme)
        .subscription(App::subscription)
        .window_size((1320.0, 860.0))
        .centered()
        .run()
}
