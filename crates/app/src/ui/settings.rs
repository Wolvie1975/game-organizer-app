//! Settings: connection, drives, background service, library rules, Plex,
//! open-folder mapping, reports, appearance.

use iced::widget::{
    Space, button, checkbox, column, pick_list, row, scrollable, text, text_input, toggler,
};
use iced::{Alignment, Element, Fill};
use mediaorg_api::{Capability, DriveRole, ReportFormat, ReportKind, Settings};

use super::{badge, card, empty, heading, section};
use crate::app::{App, Edit, Message};
use crate::config::ThemeChoice;
use crate::{format, style};

const ROLES: [DriveRole; 3] = [DriveRole::Movies, DriveRole::Tv, DriveRole::Mixed];

fn field<'a>(label: &'a str, input: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    row![text(label).size(14).width(170), input.into()]
        .spacing(12)
        .align_y(Alignment::Center)
        .into()
}

fn hint(s: &str) -> Element<'_, Message> {
    text(s).size(12).style(text::secondary).into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let s = &app.settings;
    let mut col = column![].spacing(16).padding(iced::Padding {
        right: 16.0,
        ..Default::default()
    });

    // Machines (app side).
    let mut machines_col = column![section("Machines")].spacing(10);
    for (i, m) in app.machines.iter().enumerate() {
        let mut status_row = row![].spacing(8).align_y(Alignment::Center);
        if let Some(st) = &m.status {
            for cap in &st.capabilities {
                let label = match cap {
                    Capability::Media => "media",
                    Capability::Games => "games",
                };
                status_row = status_row.push(badge(label, super::color(0x4fc3d9)));
            }
        }
        let contact = m
            .last_contact
            .as_deref()
            .map(|t| format!("last contact {}", format::ago(t)))
            .unwrap_or_else(|| "not contacted yet".into());
        status_row = status_row.push(text(contact).size(12).style(text::secondary));
        if let Some(res) = &m.test_result {
            let msg = match res {
                Ok(st) => format!("ok (v{})", st.version),
                Err(e) => format!("failed: {e}"),
            };
            status_row = status_row.push(text(msg).size(12).style(text::secondary));
        }

        let mut row_inputs = row![
            text_input("name", &m.config.name)
                .on_input(move |v| Message::MachineNameChanged(i, v))
                .padding(6)
                .width(120),
            text_input("http://host:8740", &m.config.server)
                .on_input(move |v| Message::MachineServerChanged(i, v))
                .padding(6)
                .width(Fill),
            text_input("token", &m.config.token)
                .on_input(move |v| Message::MachineTokenChanged(i, v))
                .secure(true)
                .padding(6)
                .width(160),
            button(text(if m.testing { "Testing…" } else { "Test" }).size(12))
                .style(button::secondary)
                .on_press_maybe((!m.testing).then_some(Message::TestMachine(i))),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if app.machines.len() > 1 {
            row_inputs = row_inputs.push(
                button(text("Remove").size(12))
                    .style(button::text)
                    .on_press(Message::RemoveMachine(i)),
            );
        }
        machines_col = machines_col.push(column![row_inputs, status_row].spacing(4));
    }

    machines_col = machines_col.push(
        row![
            text_input("new name", &s.new_machine.name)
                .on_input(Message::NewMachineName)
                .padding(6)
                .width(120),
            text_input("http://gamerig.local:8740", &s.new_machine.server)
                .on_input(Message::NewMachineServer)
                .padding(6)
                .width(Fill),
            text_input("token", &s.new_machine.token)
                .on_input(Message::NewMachineToken)
                .secure(true)
                .padding(6)
                .width(160),
            button(text("Add machine").size(12))
                .style(button::secondary)
                .on_press(Message::AddMachine),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    );

    let mut machines_actions = row![
        button(text("Save machines").size(13)).on_press(Message::SaveMachines),
        hint("Saved in ~/.config/mediaorg/app.toml on this computer."),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    if let Some(note) = &s.machines_note {
        machines_actions = machines_actions.push(hint(note));
    }
    machines_col = machines_col.push(machines_actions);
    col = col.push(card(machines_col).width(Fill));

    if app.machines.len() > 1 {
        let mut tabs = row![text("Service settings for:").size(13).style(text::secondary)]
            .spacing(8)
            .align_y(Alignment::Center);
        for (i, m) in app.machines.iter().enumerate() {
            tabs = tabs.push(
                button(text(&m.config.name).size(13))
                    .padding([6, 12])
                    .style(style::nav(app.active_settings_machine == i))
                    .on_press(Message::SelectSettingsMachine(i)),
            );
        }
        col = col.push(tabs);
    }

    let Some(draft) = &s.draft else {
        col = col.push(empty("Loading service settings…"));
        return column![heading("Settings"), scrollable(col).height(Fill)]
            .spacing(16)
            .into();
    };

    // Drives.
    let mut drives = column![section("Drives")].spacing(10);
    let active_drives = app
        .settings_machine()
        .and_then(|m| m.drives.as_ref());
    for (i, d) in draft.drives.iter().enumerate() {
        let live = active_drives.into_iter().flatten().find(|x| x.label == d.label);
        let state = match live {
            Some(x) if x.mounted => badge("mounted", super::color(0x3fb37f)),
            Some(_) => badge("not mounted", super::color(0xe5534b)),
            None => badge("new", super::color(0x9ca3af)),
        };
        drives = drives.push(
            row![
                text_input("label", &d.label)
                    .on_input(move |v| Message::Edit(Edit::DriveLabel(i, v)))
                    .padding(6)
                    .width(110),
                text_input("/mnt/media1", &d.root)
                    .on_input(move |v| Message::Edit(Edit::DriveRoot(i, v)))
                    .padding(6)
                    .width(Fill),
                pick_list(ROLES, Some(d.role), move |r| Message::Edit(
                    Edit::DriveRole(i, r)
                ))
                .width(110),
                checkbox(d.removable)
                    .label("may be unplugged")
                    .on_toggle(move |b| Message::Edit(Edit::DriveRemovable(i, b))),
                state,
                button(text("Remove").size(12))
                    .style(button::text)
                    .on_press(Message::Edit(Edit::RemoveDrive(i))),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
        if let Some(u) = &d.uuid {
            drives = drives.push(hint(u.as_str()));
        }
    }
    drives = drives.push(
        row![
            button(text("Detect drives").size(13)).style(button::secondary).on_press(Message::DetectDrives),
            hint("Role: movies or TV drive; a movie on the TV drive (or the reverse) is reported as a problem."),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    );
    if let Some(cands) = &s.candidates {
        if cands.is_empty() {
            drives = drives.push(hint("No drives found among the mounts (detection only works on the Linux server)."));
        }
        for (i, c) in cands.iter().enumerate() {
            let sampled = if c.video_files_sampled > 0 {
                format!(" · {} videos sampled", c.video_files_sampled)
            } else {
                String::new()
            };
            let what = format!(
                "{} · {} · suggested {}{}{}",
                c.root,
                c.fstype,
                format::role(c.suggested_role),
                sampled,
                c.known_label
                    .as_deref()
                    .map(|l| format!(" · already {l}"))
                    .unwrap_or_default()
            );
            let mut r = row![text(what).size(13).width(Fill)]
                .spacing(10)
                .align_y(Alignment::Center);
            if c.known_label.is_none() {
                r = r.push(button(text("Add").size(12)).on_press(Message::AddCandidate(i)));
            }
            drives = drives.push(r);
        }
    }
    col = col.push(card(drives).width(Fill));

    // Background service.
    let st = app.settings_machine().and_then(|m| m.status.as_ref());
    let manual = s.form.full_scan.trim() == "manual";
    let mut service = column![
        section("Background service"),
        field(
            "Status",
            text(match st {
                Some(x) if x.scanning => "scanning".to_string(),
                Some(x) => format!("running, up {}", uptime(x.uptime_secs)),
                None => "not connected".into(),
            })
        ),
        field(
            "Live watching",
            toggler(draft.scan.watch_live).on_toggle(|b| Message::Edit(Edit::WatchLive(b)))
        ),
        field(
            "Daily full scan",
            row![
                checkbox(!manual)
                    .label("at")
                    .on_toggle(|b| Message::Edit(Edit::ManualScan(!b))),
                text_input("03:00", if manual { "" } else { &s.form.full_scan })
                    .on_input_maybe((!manual).then_some(|v| Message::Edit(Edit::FullScan(v))))
                    .padding(6)
                    .width(80),
                hint("local time, HH:MM"),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        ),
    ]
    .spacing(10);
    service = service.push(field(
        "Last scan",
        text(
            st.and_then(|x| x.last_scan.as_deref())
                .map(format::timestamp)
                .unwrap_or_else(|| "never".into()),
        ),
    ));
    service = service.push(field(
        "Keep activity",
        row![
            text_input("90", &s.form.keep_days)
                .on_input(|v| Message::Edit(Edit::KeepDays(v)))
                .padding(6)
                .width(80),
            text("days")
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ));
    let settings_idx = app
        .active_settings_machine
        .min(app.machines.len().saturating_sub(1));
    let is_scanning = app
        .settings_machine()
        .is_some_and(|m| m.status.as_ref().is_some_and(|st| st.scanning));
    let mut scan_actions = row![
        button(text("Rescan now").size(13))
            .style(button::secondary)
            .on_press(Message::RescanNow),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if is_scanning {
        scan_actions = scan_actions.push(
            button(text("Stop scan").size(13))
                .style(button::danger)
                .on_press(Message::StopScan(settings_idx)),
        );
    }
    service = service.push(scan_actions);
    col = col.push(card(service).width(Fill));

    let is_media = app
        .settings_machine()
        .is_none_or(|m| m.status.is_none() || m.has_capability(Capability::Media));

    if is_media {
        // Library rules.
        col = col.push(
            card(
                column![
                    section("Library rules"),
                    field("Movie folders", text_input("Movies", &s.form.movie_dirs).on_input(|v| Message::Edit(Edit::MovieDirs(v))).padding(6)),
                    field("TV folders", text_input("TV Shows", &s.form.tv_dirs).on_input(|v| Message::Edit(Edit::TvDirs(v))).padding(6)),
                    field("File types", text_input("mkv, mp4, …", &s.form.extensions).on_input(|v| Message::Edit(Edit::Extensions(v))).padding(6)),
                    field("Ignore", text_input("**/Sample/**, …", &s.form.ignore).on_input(|v| Message::Edit(Edit::Ignore(v))).padding(6)),
                    hint("Comma-separated. Ignore patterns are globs matched against paths inside each drive."),
                ]
                .spacing(10),
            )
            .width(Fill),
        );

        col = col.push(card(plex_section(app, draft)).width(Fill));
    }

    // Open folder mapping.
    let mut maps = column![
        section("Open folder from another PC"),
        hint("When the app runs on another computer, map server folders to how this computer reaches them, e.g. /mnt/media1 → smb://plexbox/media1."),
    ]
    .spacing(10);
    for (i, m) in draft.open_folder.map.iter().enumerate() {
        maps = maps.push(
            row![
                text_input("/mnt/media1", &m.server)
                    .on_input(move |v| Message::Edit(Edit::MapServer(i, v)))
                    .padding(6),
                text("→"),
                text_input("smb://plexbox/media1", &m.client)
                    .on_input(move |v| Message::Edit(Edit::MapClient(i, v)))
                    .padding(6),
                button(text("Remove").size(12))
                    .style(button::text)
                    .on_press(Message::Edit(Edit::RemoveMap(i))),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    maps = maps.push(
        button(text("Add mapping").size(12))
            .style(button::secondary)
            .on_press(Message::Edit(Edit::AddMap)),
    );
    col = col.push(card(maps).width(Fill));

    col = col.push(card(reports_section(app, draft)).width(Fill));

    // Appearance (app side, applies immediately).
    let dark = app.config.theme == ThemeChoice::Dark;
    col = col.push(
        card(
            column![
                section("Appearance and about"),
                field(
                    "Dark theme",
                    toggler(dark).on_toggle(|b| Message::SetTheme(if b {
                        ThemeChoice::Dark
                    } else {
                        ThemeChoice::Light
                    }))
                ),
                field(
                    "Version",
                    text(format!(
                        "app {} · service {}",
                        env!("CARGO_PKG_VERSION"),
                        st.map(|x| x.version.as_str()).unwrap_or("?")
                    ))
                ),
                field(
                    "Catalog",
                    row![
                        text(
                            st.map(|x| format::bytes(x.catalog_bytes))
                                .unwrap_or_else(|| "?".into())
                        ),
                        button(text("Back up catalog").size(12))
                            .style(button::secondary)
                            .on_press_maybe((!app.export.busy).then_some(Message::BackupCatalog)),
                        hint("Saves a copy to your Downloads folder (without the Plex token)."),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center)
                ),
            ]
            .spacing(10),
        )
        .width(Fill),
    );

    // Save bar.
    let dirty = s.dirty();
    let mut bar = row![].spacing(12).align_y(Alignment::Center);
    if let Some(n) = &s.note {
        bar = bar.push(text(n).size(13));
    }
    bar = bar.push(Space::new().width(Fill));
    bar = bar.push(
        button(text("Revert").size(13))
            .style(button::text)
            .on_press_maybe(dirty.then_some(Message::RevertSettings)),
    );
    bar = bar.push(
        button(
            text(if s.saving {
                "Saving…"
            } else {
                "Save service settings"
            })
            .size(13),
        )
        .on_press_maybe((dirty && !s.saving).then_some(Message::SaveSettings)),
    );

    column![heading("Settings"), scrollable(col).height(Fill), bar]
        .spacing(12)
        .into()
}

fn plex_section<'a>(app: &'a App, draft: &'a Settings) -> Element<'a, Message> {
    let p = &app.settings.plex;
    let idle = p.busy.is_none();
    let st = p.status.as_ref();
    let token_set = st.is_some_and(|s| s.token_set);

    let mut col = column![
        section("Plex"),
        field(
            "Use Plex",
            toggler(draft.plex.enabled).on_toggle(|b| Message::Edit(Edit::PlexEnabled(b)))
        ),
        field(
            "Address",
            text_input("http://localhost:32400", &draft.plex.url)
                .on_input(|v| Message::Edit(Edit::PlexUrl(v)))
                .padding(6)
        ),
        field(
            "Token",
            row![
                text_input(
                    if token_set {
                        "saved on the server (type to replace)"
                    } else {
                        "X-Plex-Token"
                    },
                    &p.token
                )
                .on_input(Message::PlexTokenChanged)
                .secure(true)
                .padding(6),
                button(text("Save token").size(12))
                    .style(button::secondary)
                    .on_press_maybe((idle && !p.token.trim().is_empty()).then_some(Message::SavePlexToken)),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        ),
        hint("Find the token in Plex Web: open any item, ⋯ → Get Info → View XML; it is the X-Plex-Token in the address. It is stored on the server only."),
        row![
            button(text("Test connection").size(13))
                .style(button::secondary)
                .on_press_maybe(idle.then_some(Message::TestPlex)),
            button(text("Sync now").size(13))
                .style(button::secondary)
                .on_press_maybe(
                    (idle && token_set && app.settings.loaded.as_ref().is_some_and(|s| s.plex.enabled))
                        .then_some(Message::SyncPlex)
                ),
            text(p.busy.unwrap_or("")).size(13),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    ]
    .spacing(10);

    if let Some(t) = &p.test {
        if t.ok {
            col = col.push(
                text(format!(
                    "Connected to {}{}",
                    t.server_name.as_deref().unwrap_or("Plex"),
                    t.version
                        .as_deref()
                        .map(|v| format!(" (version {v})"))
                        .unwrap_or_default()
                ))
                .size(13),
            );
            for l in &t.locations {
                col = col.push(hint_owned(format!(
                    "{} ({}): {} → {}",
                    l.section,
                    l.kind,
                    l.container,
                    l.host.as_deref().unwrap_or("no host folder yet")
                )));
            }
        } else {
            col = col.push(badge_line(
                t.error.as_deref().unwrap_or("connection failed"),
            ));
        }
    }

    // Status of the last sync.
    if let Some(s) = st.filter(|s| s.enabled) {
        let last = match (&s.last_sync, s.syncing) {
            (_, true) => "syncing now".to_string(),
            (Some(t), _) => format!(
                "last sync {} · {} · {}",
                format::ago(t),
                format::count(s.items, "item"),
                format::count(s.parts, "file")
            ),
            (None, _) => "not synced yet".into(),
        };
        col = col.push(field("Status", text(last).size(13)));
        if let Some(e) = &s.error {
            col = col.push(badge_line(e));
        }
        if s.unmapped_parts > 0 {
            col = col.push(badge_line(&format!(
                "{} Plex files have no host path: set up the path mappings below (Suggest finds them).",
                s.unmapped_parts
            )));
        }
    }

    // Path mappings (Plex in Docker sees container paths).
    col = col.push(text("Path mappings").size(14));
    col = col.push(hint("Plex runs in Docker, so it reports container folders such as /data/movies. Map each to the folder on the server."));
    for (i, m) in draft.plex.path_map.iter().enumerate() {
        col = col.push(
            row![
                text_input("/data/movies", &m.container)
                    .on_input(move |v| Message::Edit(Edit::PathMapContainer(i, v)))
                    .padding(6),
                text("→"),
                text_input("/mnt/media1/Movies", &m.host)
                    .on_input(move |v| Message::Edit(Edit::PathMapHost(i, v)))
                    .padding(6),
                button(text("Remove").size(12))
                    .style(button::text)
                    .on_press(Message::Edit(Edit::RemovePathMap(i))),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    col = col.push(
        row![
            button(text("Add mapping").size(12))
                .style(button::secondary)
                .on_press(Message::Edit(Edit::AddPathMap)),
            button(text("Suggest").size(12))
                .style(button::secondary)
                .on_press_maybe(idle.then_some(Message::SuggestPathMaps)),
        ]
        .spacing(8),
    );
    for (i, s) in p.suggestions.iter().flatten().enumerate() {
        let mut r = row![
            text(format!(
                "{} → {}  ({} of {} sampled files agree)",
                s.container, s.host, s.matched, s.sampled
            ))
            .size(13)
            .width(Fill)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let in_draft = draft
            .plex
            .path_map
            .iter()
            .any(|m| m.container.trim_end_matches('/') == s.container && m.host == s.host);
        r = r.push(if in_draft {
            Element::from(text("in use").size(12).style(text::secondary))
        } else {
            button(text("Use").size(12))
                .on_press(Message::UseSuggestion(i))
                .into()
        });
        col = col.push(r);
    }
    if let Some(n) = &p.note {
        col = col.push(text(n).size(13));
    }
    col.into()
}

fn reports_section<'a>(app: &'a App, draft: &'a Settings) -> Element<'a, Message> {
    let idle = !app.export.busy;
    let mut col = column![
        section("Reports"),
        hint("Exports are saved to your Downloads folder. CSV opens in a spreadsheet; HTML is a page you can search and sort."),
    ]
    .spacing(10);
    for kind in [
        ReportKind::Inventory,
        ReportKind::Problems,
        ReportKind::Duplicates,
        ReportKind::SplitShows,
        ReportKind::MissingEpisodes,
        ReportKind::Naming,
        ReportKind::Plex,
        ReportKind::Space,
    ] {
        let btn = |label, format| {
            button(text(label).size(12))
                .style(button::secondary)
                .on_press_maybe(idle.then_some(Message::Export(kind, format, None)))
        };
        col = col.push(
            row![
                text(kind.title()).size(14).width(240),
                btn("CSV", ReportFormat::Csv),
                btn("HTML", ReportFormat::Html),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    if let Some(note) = super::export_note(app) {
        col = col.push(note);
    }
    col = col.push(
        checkbox(draft.reports.weekly_summary)
            .label("Write a weekly summary on the server")
            .on_toggle(|b| Message::Edit(Edit::WeeklySummary(b))),
    );
    col.push(hint("Once a week (from 06:00) the service writes summary-<date>.html to the reports folder in its data folder (/var/lib/mediaorg/reports); the last 26 are kept.")).into()
}

fn hint_owned<'a>(s: String) -> Element<'a, Message> {
    text(s).size(12).style(text::secondary).into()
}

/// A warning line in the problem amber.
fn badge_line<'a>(s: &str) -> Element<'a, Message> {
    text(s.to_string())
        .size(13)
        .color(super::color(0xe0a43a))
        .into()
}

fn uptime(secs: u64) -> String {
    match secs {
        0..=3599 => format!("{} min", secs / 60),
        3600..=86_399 => format!("{} h", secs / 3600),
        _ => format!("{} days", secs / 86_400),
    }
}
