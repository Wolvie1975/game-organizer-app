//! Check rules and problem storage (fingerprints keep dismissals).

use mediaorg_core::catalog::NewDrive;
use mediaorg_core::checks::{ProblemKind, fingerprint, needs_hash, run_checks};
use mediaorg_core::model::{DriveRole, NewFile};
use mediaorg_core::parser::{ParseRules, parse_path};
use mediaorg_core::{Catalog, FileRecord};

const T: &str = "2026-12-01T03:00:00.000Z";

struct Lib {
    c: Catalog,
    movies: i64,
    tv: i64,
}

fn lib() -> Lib {
    let c = Catalog::open_in_memory().unwrap();
    let d = |label: &str, role| NewDrive {
        label: label.into(),
        root: format!("/mnt/{label}"),
        uuid: None,
        role,
        mounted: true,
    };
    let movies = c.add_drive(&d("drive1", DriveRole::Movies)).unwrap();
    let tv = c.add_drive(&d("drive2", DriveRole::Tv)).unwrap();
    Lib { c, movies, tv }
}

impl Lib {
    fn add(&self, drive_id: i64, rel: &str, size: i64) -> i64 {
        let p = parse_path(rel, &ParseRules::default());
        let f = NewFile {
            drive_id,
            rel_path: rel.into(),
            size_bytes: size,
            mtime: 1,
            ext: p.ext,
            kind: p.kind,
            title_key: p.title_key,
            title_id: p.title_id,
            title: p.title,
            year: p.year,
            season: p.season,
            episode: p.episode,
            episode_end: p.episode_end,
        };
        self.c.upsert_file(&f, T).unwrap()
    }

    fn files(&self) -> Vec<FileRecord> {
        self.c.all_files().unwrap()
    }

    fn check(&self) -> Vec<(ProblemKind, Option<String>, String)> {
        let drafts = run_checks(
            &self.files(),
            &self.c.drives().unwrap(),
            &ParseRules::default(),
        );
        drafts
            .into_iter()
            .map(|d| (d.kind, d.title_id, d.detail))
            .collect()
    }

    fn of(&self, kind: ProblemKind) -> Vec<(Option<String>, String)> {
        self.check()
            .into_iter()
            .filter(|p| p.0 == kind)
            .map(|p| (p.1, p.2))
            .collect()
    }
}

#[test]
fn clean_library_has_no_problems() {
    let l = lib();
    l.add(l.movies, "Movies/Alien (1979)/Alien (1979).mkv", 10);
    l.add(l.movies, "Movies/Alien (1979)/Alien (1979).en.srt", 1);
    l.add(l.tv, "TV Shows/Lost/Season 1/Lost - S01E01.mkv", 10);
    l.add(l.tv, "TV Shows/Lost/Season 1/Lost - S01E02-E03.mkv", 10);
    l.add(l.tv, "TV Shows/Lost/Season 1/Lost - S01E04.mkv", 10);
    assert_eq!(l.check(), vec![]);
}

#[test]
fn duplicates_and_exact_copies() {
    let l = lib();
    let a = l.add(l.movies, "Movies/Alien (1979)/Alien (1979).mkv", 10);
    let b = l.add(l.movies, "Movies/Alien/Alien.1979.1080p.mkv", 10);
    l.add(l.movies, "Movies/Heat (1995)/Heat (1995).mkv", 10);
    l.add(l.movies, "Movies/Heat (1995)/Heat (1995) copy.mkv", 99); // different size
    // Different years are different movies.
    l.add(l.movies, "Movies/Dune (1984)/Dune (1984).mkv", 10);
    l.add(l.movies, "Movies/Dune (2021)/Dune (2021).mkv", 10);

    // Only same-size files need hashing.
    assert_eq!(needs_hash(&l.files()), vec![a, b]);
    let dups = l.of(ProblemKind::Duplicate);
    assert_eq!(dups.len(), 2);
    assert!(dups.iter().all(|(_, d)| !d.contains("exact copy")));

    l.c.set_quick_hash(a, "h1").unwrap();
    l.c.set_quick_hash(b, "h1").unwrap();
    assert!(needs_hash(&l.files()).is_empty());
    let alien = l
        .of(ProblemKind::Duplicate)
        .into_iter()
        .find(|(id, _)| id.as_deref() == Some("m-alien-1979"))
        .unwrap();
    assert!(alien.1.contains("2 copies (exact copy)"), "{}", alien.1);
}

#[test]
fn episode_duplicates_include_multi_episode_files() {
    let l = lib();
    l.add(l.tv, "TV Shows/Lost/Season 1/Lost - S01E01-E02.mkv", 10);
    l.add(l.tv, "TV Shows/Lost/Season 1/Lost - S01E02.mkv", 5);
    let dups = l.of(ProblemKind::Duplicate);
    assert_eq!(dups.len(), 1);
    assert!(
        dups[0].1.starts_with("Lost S01E02: 2 copies"),
        "{}",
        dups[0].1
    );
}

#[test]
fn split_show_and_wrong_drive() {
    let l = lib();
    l.add(l.tv, "TV Shows/Lost/Season 1/Lost - S01E01.mkv", 10);
    l.add(l.movies, "TV Shows/Lost/Season 2/Lost - S02E01.mkv", 10);
    l.add(l.tv, "Movies/Heat (1995)/Heat (1995).mkv", 10);

    let split = l.of(ProblemKind::SplitShow);
    assert_eq!(
        split,
        vec![(
            Some("s-lost".into()),
            "Lost: episode files on 2 drives (1 on drive1, 1 on drive2)".into()
        )]
    );
    let wrong = l.of(ProblemKind::WrongDrive);
    assert_eq!(wrong.len(), 2);
    assert!(
        wrong
            .iter()
            .any(|(_, d)| d == "Heat (1995) is on drive2, a TV drive")
    );
    assert!(
        wrong
            .iter()
            .any(|(_, d)| d == "Lost: 1 episode file on drive1, a movie drive")
    );
}

#[test]
fn missing_episodes() {
    let l = lib();
    for e in [1, 2, 5] {
        l.add(
            l.tv,
            &format!("TV Shows/Lost/Season 1/Lost - S01E{e:02}.mkv"),
            10,
        );
    }
    l.add(l.tv, "TV Shows/Lost/Season 2/Lost - S02E01-E03.mkv", 10);
    l.add(l.tv, "TV Shows/Lost/Season 2/Lost - S02E04.mkv", 10);
    // Specials are ignored.
    l.add(l.tv, "TV Shows/Lost/Specials/Lost - S00E01.mkv", 10);
    l.add(l.tv, "TV Shows/Lost/Specials/Lost - S00E09.mkv", 10);
    assert_eq!(
        l.of(ProblemKind::MissingEpisode),
        vec![(
            Some("s-lost".into()),
            "Lost season 1: missing E03, E04".into()
        )]
    );
}

#[test]
fn naming_problems() {
    let l = lib();
    l.add(l.movies, "Movies/Untitled.mkv", 1);
    l.add(l.tv, "TV Shows/Fargo/Season 1/Pilot.mkv", 1);
    l.add(l.movies, "Downloads/Inception.2010.mkv", 1);
    l.add(l.movies, "Downloads/random clip.mkv", 1);
    l.add(l.movies, "Movies/Some.Show.S01E01.mkv", 1);
    let mut details: Vec<String> = l
        .of(ProblemKind::Naming)
        .into_iter()
        .map(|(_, d)| d)
        .collect();
    details.sort();
    assert_eq!(
        details,
        vec![
            "drive1: Downloads/Inception.2010.mkv: outside the movie and TV folders",
            "drive1: Downloads/random clip.mkv: not recognized as a movie or episode; outside the movie and TV folders",
            "drive1: Movies/Some.Show.S01E01.mkv: episode inside a movie folder",
            "drive1: Movies/Untitled.mkv: movie has no year",
            "drive2: TV Shows/Fargo/Season 1/Pilot.mkv: episode has no SxxEyy code",
        ]
    );
}

#[test]
fn orphan_subtitles() {
    let l = lib();
    l.add(l.movies, "Movies/Alien (1979)/Alien (1979).mkv", 1);
    l.add(
        l.movies,
        "Movies/Alien (1979)/Alien (1979).eng.forced.srt",
        1,
    );
    l.add(l.movies, "Movies/Alien (1979)/Alien (1979).idx", 1);
    l.add(l.movies, "Movies/Alien (1979)/Alien (1979).sub", 1);
    l.add(l.movies, "Movies/Heat (1995)/Heat (1995).en.srt", 1);
    // Same name in another folder does not count.
    l.add(l.movies, "Movies/Other/Alien (1979).srt", 1);
    let mut orphans: Vec<String> = l
        .of(ProblemKind::OrphanSubtitle)
        .into_iter()
        .map(|(_, d)| d)
        .collect();
    orphans.sort();
    assert_eq!(orphans.len(), 2, "{orphans:?}");
    assert!(orphans[0].starts_with("drive1: Movies/Heat (1995)/Heat (1995).en.srt"));
    assert!(orphans[1].starts_with("drive1: Movies/Other/Alien (1979).srt"));
}

#[test]
fn dismissals_survive_refresh_until_files_change() {
    let l = lib();
    l.add(l.movies, "Movies/Untitled.mkv", 1);
    let refresh = |l: &Lib| {
        let drafts = run_checks(&l.files(), &l.c.drives().unwrap(), &ParseRules::default());
        l.c.replace_problems(&ProblemKind::LOCAL, &drafts, T)
            .unwrap()
    };
    assert_eq!(refresh(&l), (1, 0));
    let p = &l.c.problems(None, false).unwrap()[0];
    assert!(l.c.dismiss_problem(p.id).unwrap());
    assert!(l.c.problems(None, false).unwrap().is_empty());

    // Same problem on the next refresh: stays dismissed, keeps its id.
    assert_eq!(refresh(&l), (0, 0));
    let all = l.c.problems(None, true).unwrap();
    assert_eq!(all.len(), 1);
    assert!(all[0].dismissed);
    assert_eq!(all[0].id, p.id);

    // A different file with the same problem is a new problem.
    l.add(l.movies, "Movies/Untitled 2.mkv", 1);
    assert_eq!(refresh(&l), (1, 0));
    assert_eq!(l.c.problems(None, false).unwrap().len(), 1);

    // Fixed: the problems go away.
    l.c.remove_file(l.movies, "Movies/Untitled.mkv").unwrap();
    l.c.remove_file(l.movies, "Movies/Untitled 2.mkv").unwrap();
    assert_eq!(refresh(&l), (0, 2));
    assert!(l.c.problems(None, true).unwrap().is_empty());
}

#[test]
fn plex_problems_are_not_replaced_by_local_checks() {
    let l = lib();
    let plex = mediaorg_core::checks::ProblemDraft {
        kind: ProblemKind::PlexMissing,
        title_id: None,
        fingerprint: fingerprint(ProblemKind::PlexMissing, None, &["x".into()]),
        detail: "x".into(),
        file_ids: vec![],
    };
    l.c.replace_problems(&[ProblemKind::PlexMissing], &[plex], T)
        .unwrap();
    l.c.replace_problems(&ProblemKind::LOCAL, &[], T).unwrap();
    assert_eq!(l.c.problems(None, false).unwrap().len(), 1);
}

#[test]
fn titles_query_and_usage() {
    use mediaorg_core::catalog::{TitleFilter, TitleKind};
    let l = lib();
    l.add(l.movies, "Movies/Dune (1984)/Dune (1984).mkv", 100);
    l.add(l.movies, "Movies/Dune (2021)/Dune (2021).mkv", 200);
    l.add(l.movies, "Movies/Dune (2021)/Dune (2021).en.srt", 1);
    l.add(l.tv, "TV Shows/Lost/Season 1/Lost - S01E01.mkv", 50);
    l.add(l.movies, "TV Shows/Lost/Season 2/Lost - S02E01.mkv", 50);
    l.add(l.movies, "Movies/Orphan/Orphan.srt", 1); // subtitle-only title: hidden

    let all = |f: TitleFilter| l.c.titles(&TitleFilter { limit: 100, ..f }).unwrap();
    let (rows, total) = all(TitleFilter::default());
    assert_eq!(total, 3);
    assert_eq!(
        rows.iter().map(|r| r.title_id.as_str()).collect::<Vec<_>>(),
        ["m-dune-1984", "m-dune-2021", "s-lost"]
    );
    let dune21 = &rows[1];
    assert_eq!((dune21.video_count, dune21.size_bytes), (1, 201));

    let (rows, total) = all(TitleFilter {
        q: Some("dune".into()),
        ..Default::default()
    });
    assert_eq!((rows.len(), total), (2, 2));
    let (rows, _) = all(TitleFilter {
        kind: Some(TitleKind::Show),
        ..Default::default()
    });
    assert_eq!(rows[0].season_count, 2);
    assert_eq!(rows[0].drive_ids.len(), 2);
    let (rows, _) = all(TitleFilter {
        drive_id: Some(l.tv),
        ..Default::default()
    });
    assert_eq!(rows.len(), 1);
    let (rows, total) =
        l.c.titles(&TitleFilter {
            limit: 1,
            offset: 1,
            ..Default::default()
        })
        .unwrap();
    assert_eq!((rows[0].title_id.as_str(), total), ("m-dune-2021", 3));

    let u = l.c.drive_usage(l.movies).unwrap();
    assert_eq!(
        (
            u.movie_count,
            u.show_count,
            u.movie_bytes,
            u.tv_bytes,
            u.other_bytes
        ),
        (2, 1, 300, 50, 2)
    );
    assert_eq!(u.shows[0].title, "Lost");
}
