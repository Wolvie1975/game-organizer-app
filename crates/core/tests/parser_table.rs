//! Table-driven parser tests with real-world style names.

use mediaorg_core::model::FileKind::{self, Episode, Movie, Subtitle, Unknown};
use mediaorg_core::parser::{Area, ParseRules, parse_path};

struct Case {
    path: &'static str,
    kind: FileKind,
    title: Option<&'static str>,
    year: Option<i32>,
    season: Option<i32>,
    episode: Option<i32>,
    episode_end: Option<i32>,
}

const fn movie(path: &'static str, title: &'static str, year: Option<i32>) -> Case {
    Case {
        path,
        kind: Movie,
        title: Some(title),
        year,
        season: None,
        episode: None,
        episode_end: None,
    }
}

const fn ep(path: &'static str, show: &'static str, season: i32, episode: i32) -> Case {
    Case {
        path,
        kind: Episode,
        title: Some(show),
        year: None,
        season: Some(season),
        episode: Some(episode),
        episode_end: None,
    }
}

const fn multi(path: &'static str, show: &'static str, season: i32, first: i32, last: i32) -> Case {
    Case {
        path,
        kind: Episode,
        title: Some(show),
        year: None,
        season: Some(season),
        episode: Some(first),
        episode_end: Some(last),
    }
}

const fn unknown(path: &'static str) -> Case {
    Case {
        path,
        kind: Unknown,
        title: None,
        year: None,
        season: None,
        episode: None,
        episode_end: None,
    }
}

const fn with_kind(mut c: Case, kind: FileKind) -> Case {
    c.kind = kind;
    c
}

const CASES: &[Case] = &[
    // Movies: Plex-style folders
    movie("Movies/Alien (1979)/Alien (1979).mkv", "Alien", Some(1979)),
    movie("Movies/Dune (1984).mkv", "Dune", Some(1984)),
    movie("Movies/Dune [2021].mkv", "Dune", Some(2021)),
    movie("Movies/Apollo 13 (1995).m4v", "Apollo 13", Some(1995)),
    movie("Movies/Amélie (2001).mkv", "Amélie", Some(2001)),
    movie(
        "Movies/Mr. & Mrs. Smith (2005).mkv",
        "Mr. & Mrs. Smith",
        Some(2005),
    ),
    movie(
        "Movies/Ocean's Eleven (2001) [1080p].mkv",
        "Ocean's Eleven",
        Some(2001),
    ),
    movie(
        "Movies/Collection/The Godfather Part II (1974).mkv",
        "The Godfather Part II",
        Some(1974),
    ),
    movie(
        "Movies/Star Wars Episode IV - A New Hope (1977).mkv",
        "Star Wars Episode IV - A New Hope",
        Some(1977),
    ),
    // Movies: titles that contain years
    movie(
        "Movies/2001 A Space Odyssey (1968)/2001 A Space Odyssey (1968).mkv",
        "2001 A Space Odyssey",
        Some(1968),
    ),
    movie("Movies/1917 (2019)/1917 (2019).mp4", "1917", Some(2019)),
    movie(
        "Movies/1917.2019.2160p.UHD.BluRay.x265.mkv",
        "1917",
        Some(2019),
    ),
    movie(
        "Movies/Blade.Runner.2049.2017.1080p.WEB-DL.mkv",
        "Blade Runner 2049",
        Some(2017),
    ),
    movie(
        "Movies/Wonder Woman 1984 (2020)/Wonder Woman 1984 (2020).mkv",
        "Wonder Woman 1984",
        Some(2020),
    ),
    // Movies: scene-style names
    movie(
        "Movies/The.Matrix.1999.1080p.BluRay.x264-GROUP.mkv",
        "The Matrix",
        Some(1999),
    ),
    movie(
        "Movies/Back_to_the_Future_1985.mkv",
        "Back to the Future",
        Some(1985),
    ),
    movie(
        "Movies/Se7en (1995)/Se7en.1995.REMASTERED.1080p.mkv",
        "Se7en",
        Some(1995),
    ),
    movie(
        "Movies/Inception.2010.720p.BRRip.avi",
        "Inception",
        Some(2010),
    ),
    // Movies: year from the folder
    movie("Movies/Alien (1979)/alien-bluray.mkv", "Alien", Some(1979)),
    // Movies: no year (naming problem, still a movie inside a movie folder)
    movie("Movies/Some Home Video.mkv", "Some Home Video", None),
    movie("Movies/Charlotte's Web.avi", "Charlotte's Web", None),
    movie("Movies/Untitled 1080p x264.mkv", "Untitled", None),
    movie(
        "Movies/Future Movie (2099).mkv",
        "Future Movie (2099)",
        None,
    ),
    // Separators and case
    movie(
        "Movies\\Alien (1979)\\Alien (1979).mkv",
        "Alien",
        Some(1979),
    ),
    movie("movies/Heat (1995).MKV", "Heat", Some(1995)),
    // Subtitles
    with_kind(
        movie(
            "Movies/Alien (1979)/Alien (1979).en.srt",
            "Alien",
            Some(1979),
        ),
        Subtitle,
    ),
    with_kind(
        movie(
            "Movies/Alien (1979)/Alien (1979).eng.forced.srt",
            "Alien",
            Some(1979),
        ),
        Subtitle,
    ),
    with_kind(
        movie("Movies/Alien (1979)/Alien (1979).idx", "Alien", Some(1979)),
        Subtitle,
    ),
    with_kind(
        ep(
            "TV Shows/Breaking Bad/Season 01/Breaking Bad - S01E01.en.srt",
            "Breaking Bad",
            1,
            1,
        ),
        Subtitle,
    ),
    // Episodes: Plex-style folders, show from the show folder
    ep(
        "TV Shows/Breaking Bad/Season 01/Breaking Bad - S01E01 - Pilot.mkv",
        "Breaking Bad",
        1,
        1,
    ),
    ep(
        "TV Shows/Breaking Bad/Season 01/breaking.bad.s01e02.720p.hdtv.mkv",
        "Breaking Bad",
        1,
        2,
    ),
    ep(
        "TV Shows/Breaking Bad/Season 1/Breaking Bad 1x03.mkv",
        "Breaking Bad",
        1,
        3,
    ),
    ep("TV Shows/Lost/Season 1/Lost s1e2.avi", "Lost", 1, 2),
    ep("TV Shows/Fargo/Season 2/S02E03.mkv", "Fargo", 2, 3),
    ep("TV Shows/Fargo/Specials/Fargo - S00E01.mkv", "Fargo", 0, 1),
    ep(
        "TV Shows/Doctor Who (2005)/Season 01/Doctor.Who.2005.S01E01.mkv",
        "Doctor Who (2005)",
        1,
        1,
    ),
    ep("TV Shows/1883/Season 1/1883.S01E01.1080p.mkv", "1883", 1, 1),
    ep(
        "TV Shows/Show Name/Season 10/Show Name - S10E100.mkv",
        "Show Name",
        10,
        100,
    ),
    ep(
        "TV Shows/Law & Order/Season 05/Law & Order - 5x12.mkv",
        "Law & Order",
        5,
        12,
    ),
    ep(
        "TV Shows/Show/Season 01/Show.S01E04.1920x1080.mkv",
        "Show",
        1,
        4,
    ),
    // Episodes: multi-episode files
    multi(
        "TV Shows/The Office (US)/Season 02/The.Office.US.S02E01E02.mkv",
        "The Office (US)",
        2,
        1,
        2,
    ),
    multi(
        "TV Shows/Friends/Season 03/Friends - S03E01-E02.mkv",
        "Friends",
        3,
        1,
        2,
    ),
    multi(
        "TV Shows/Friends/Season 03/Friends - S03E05-06.mkv",
        "Friends",
        3,
        5,
        6,
    ),
    multi(
        "TV Shows/Friends/Season 03/Friends 3x07-08.mkv",
        "Friends",
        3,
        7,
        8,
    ),
    // Episode with no code: show and season from folders
    Case {
        path: "TV Shows/Fargo/Season 2/03 - Episode Title.mkv",
        kind: Episode,
        title: Some("Fargo"),
        year: None,
        season: Some(2),
        episode: None,
        episode_end: None,
    },
    // Outside the movie and TV folders
    ep(
        "Downloads/Some.Show.S04E10.1080p.WEB.h264.mkv",
        "Some Show",
        4,
        10,
    ),
    ep(
        "Downloads/Planet Earth/Season 1/S01E03.mkv",
        "Planet Earth",
        1,
        3,
    ),
    movie(
        "Downloads/Inception.2010.1080p.mkv",
        "Inception",
        Some(2010),
    ),
    unknown("Downloads/random clip.mp4"),
    unknown("Downloads/Video.1920x1080.mkv"),
    unknown("Movies/readme.txt"),
];

fn rules() -> ParseRules {
    ParseRules {
        movie_dirs: vec!["Movies".into()],
        tv_dirs: vec!["TV Shows".into()],
        max_year: 2027,
    }
}

#[test]
fn parser_table() {
    assert!(CASES.len() >= 40, "spec asks for 40+ cases");
    let rules = rules();
    let mut failures = Vec::new();
    for c in CASES {
        let p = parse_path(c.path, &rules);
        let got = (
            p.kind,
            p.title.as_deref(),
            p.year,
            p.season,
            p.episode,
            p.episode_end,
        );
        let want = (c.kind, c.title, c.year, c.season, c.episode, c.episode_end);
        if got != want {
            failures.push(format!("{}\n    got  {got:?}\n    want {want:?}", c.path));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases failed:\n{}",
        failures.len(),
        CASES.len(),
        failures.join("\n")
    );
}

#[test]
fn keys_and_ids() {
    let rules = rules();
    let id = |path: &str| parse_path(path, &rules).title_id;
    assert_eq!(
        id("Movies/The.Matrix.1999.1080p.mkv").as_deref(),
        Some("m-matrix-1999")
    );
    assert_eq!(id("Movies/Dune (1984).mkv").as_deref(), Some("m-dune-1984"));
    assert_eq!(id("Movies/Dune (2021).mkv").as_deref(), Some("m-dune-2021"));
    assert_eq!(
        id("Movies/Some Home Video.mkv").as_deref(),
        Some("m-some-home-video-0")
    );
    assert_eq!(
        id("TV Shows/The Office (US)/Season 02/x S02E01.mkv").as_deref(),
        Some("s-office-us")
    );
    assert_eq!(
        id("TV Shows/Law & Order/Season 05/x 5x12.mkv").as_deref(),
        Some("s-law-and-order")
    );
    // Same show with and without a year in the folder name matches.
    assert_eq!(
        id("TV Shows/Doctor Who (2005)/Season 01/a S01E01.mkv"),
        id("TV Shows/Doctor Who/Season 01/b S01E01.mkv")
    );
    // A subtitle groups with its title.
    assert_eq!(
        id("Movies/Alien (1979)/Alien (1979).en.srt").as_deref(),
        Some("m-alien-1979")
    );
    assert_eq!(id("Downloads/random clip.mp4"), None);
}

#[test]
fn quality_ext_and_area() {
    let rules = rules();
    let p = parse_path("Movies/The.Matrix.1999.1080p.BluRay.x264.MKV", &rules);
    assert_eq!(p.quality.as_deref(), Some("1080p"));
    assert_eq!(p.ext, "mkv");
    assert_eq!(p.area, Area::Movies);

    let p = parse_path("Movies/1917.2019.UHD.BluRay.x265.mkv", &rules);
    assert_eq!(p.quality.as_deref(), Some("2160p"));

    assert_eq!(
        parse_path("TV Shows/A/Season 1/A S01E01.mkv", &rules).area,
        Area::Tv
    );
    assert_eq!(parse_path("Downloads/x.mkv", &rules).area, Area::Other);
    assert_eq!(parse_path("Movies/Heat (1995).mkv", &rules).quality, None);
}
