//! Catalog tests: migrations, drives, files, unmounted-drive safety, activity.

use mediaorg_core::catalog::{NewDrive, SCHEMA_VERSION};
use mediaorg_core::model::{DriveRole, FileKind, NewFile};
use mediaorg_core::parser::{ParseRules, parse_path};
use mediaorg_core::{Catalog, Error};

fn drive(label: &str, root: &str, uuid: &str, role: DriveRole) -> NewDrive {
    NewDrive {
        label: label.into(),
        root: root.into(),
        uuid: Some(uuid.into()),
        role,
        mounted: true,
    }
}

fn file(drive_id: i64, rel_path: &str, size: i64, mtime: i64) -> NewFile {
    let p = parse_path(rel_path, &ParseRules::default());
    NewFile {
        drive_id,
        rel_path: rel_path.into(),
        size_bytes: size,
        mtime,
        ext: p.ext,
        kind: p.kind,
        title_key: p.title_key,
        title_id: p.title_id,
        title: p.title,
        year: p.year,
        season: p.season,
        episode: p.episode,
        episode_end: p.episode_end,
    }
}

#[test]
fn migrates_fresh_and_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    {
        let c = Catalog::open(&path).unwrap();
        assert_eq!(c.schema_version().unwrap(), SCHEMA_VERSION);
        c.add_drive(&drive("drive1", "/mnt/media1", "u1", DriveRole::Movies))
            .unwrap();
    }
    // Reopening runs no migration again and keeps the data.
    let c = Catalog::open(&path).unwrap();
    assert_eq!(c.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(c.drives().unwrap().len(), 1);
}

#[test]
fn refuses_newer_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    drop(Catalog::open(&path).unwrap());
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
    }
    match Catalog::open(&path) {
        Err(Error::SchemaTooNew { found, supported }) => {
            assert_eq!(found, SCHEMA_VERSION + 1);
            assert_eq!(supported, SCHEMA_VERSION);
        }
        other => panic!("expected SchemaTooNew, got {:?}", other.err()),
    }
}

#[test]
fn drives_roundtrip() {
    let c = Catalog::open_in_memory().unwrap();
    let id = c
        .add_drive(&drive("drive1", "/mnt/media1/", "u1", DriveRole::Movies))
        .unwrap();
    c.add_drive(&drive("drive2", "/mnt/media2", "u2", DriveRole::Tv))
        .unwrap();

    let d = c.drive(id).unwrap().unwrap();
    assert_eq!(d.role, DriveRole::Movies);
    assert!(d.mounted);
    assert_eq!(
        d.abs_path("Movies/Alien (1979)/Alien (1979).mkv"),
        "/mnt/media1/Movies/Alien (1979)/Alien (1979).mkv"
    );

    // Mount point changed after a reboot: found by UUID, root updated.
    let by_uuid = c.drive_by_uuid("u2").unwrap().unwrap();
    c.set_drive_root(by_uuid.id, "/run/media/owner/media2")
        .unwrap();
    c.set_drive_space(by_uuid.id, 4_000, 1_000).unwrap();
    let d2 = c.drive(by_uuid.id).unwrap().unwrap();
    assert_eq!(d2.root, "/run/media/owner/media2");
    assert_eq!((d2.total_bytes, d2.free_bytes), (Some(4_000), Some(1_000)));

    // Labels are unique, while multiple subvolume mounts may share a UUID.
    assert!(
        c.add_drive(&drive("drive1", "/x", "u3", DriveRole::Mixed))
            .is_err()
    );
    assert!(
        c.add_drive(&drive("drive3", "/home", "u1", DriveRole::Mixed))
            .is_ok()
    );
}

#[test]
fn upsert_updates_and_clears_hash_on_change() {
    let c = Catalog::open_in_memory().unwrap();
    let d = c
        .add_drive(&drive("drive1", "/mnt/media1", "u1", DriveRole::Movies))
        .unwrap();
    let path = "Movies/Alien (1979)/Alien (1979).mkv";

    let id = c
        .upsert_file(&file(d, path, 100, 1), "2026-12-01T03:00:00Z")
        .unwrap();
    c.set_quick_hash(id, "abc").unwrap();

    // Unchanged size and mtime keep the hash and the id.
    let id2 = c
        .upsert_file(&file(d, path, 100, 1), "2026-12-02T03:00:00Z")
        .unwrap();
    assert_eq!(id, id2);
    let f = c.file(d, path).unwrap().unwrap();
    assert_eq!(f.quick_hash.as_deref(), Some("abc"));
    assert_eq!(f.kind, FileKind::Movie);
    assert_eq!(f.title_id.as_deref(), Some("m-alien-1979"));
    assert_eq!(f.last_seen, "2026-12-02T03:00:00Z");

    // Changed size clears it.
    c.upsert_file(&file(d, path, 200, 1), "2026-12-03T03:00:00Z")
        .unwrap();
    let f = c.file(d, path).unwrap().unwrap();
    assert_eq!(f.quick_hash, None);
    assert_eq!(f.size_bytes, 200);
}

#[test]
fn files_for_title_across_drives() {
    let c = Catalog::open_in_memory().unwrap();
    let d1 = c
        .add_drive(&drive("drive1", "/mnt/media1", "u1", DriveRole::Movies))
        .unwrap();
    let d2 = c
        .add_drive(&drive("drive2", "/mnt/media2", "u2", DriveRole::Tv))
        .unwrap();
    let t = "2026-12-01T03:00:00Z";
    c.upsert_file(
        &file(d2, "TV Shows/Lost/Season 2/Lost - S02E01.mkv", 1, 1),
        t,
    )
    .unwrap();
    c.upsert_file(
        &file(d2, "TV Shows/Lost/Season 1/Lost - S01E02.mkv", 1, 1),
        t,
    )
    .unwrap();
    c.upsert_file(
        &file(d1, "TV Shows/Lost/Season 1/Lost - S01E01.mkv", 1, 1),
        t,
    )
    .unwrap();

    let files = c.files_for_title("s-lost").unwrap();
    let eps: Vec<_> = files
        .iter()
        .map(|f| (f.season, f.episode, f.drive_id))
        .collect();
    assert_eq!(
        eps,
        vec![
            (Some(1), Some(1), d1),
            (Some(1), Some(2), d2),
            (Some(2), Some(1), d2)
        ]
    );
    assert_eq!(c.files_for_drive(d2).unwrap().len(), 2);
    assert_eq!(c.file_count(None).unwrap(), 3);
    assert_eq!(c.file_count(Some(d1)).unwrap(), 1);
}

#[test]
fn remove_unseen_respects_unmounted_drive() {
    let c = Catalog::open_in_memory().unwrap();
    let d = c
        .add_drive(&drive("drive1", "/mnt/media1", "u1", DriveRole::Movies))
        .unwrap();
    c.upsert_file(
        &file(d, "Movies/A (2000).mkv", 1, 1),
        "2026-12-01T03:00:00Z",
    )
    .unwrap();
    c.upsert_file(
        &file(d, "Movies/B (2001).mkv", 1, 1),
        "2026-12-01T03:00:00Z",
    )
    .unwrap();

    // Next scan sees only A.
    let scan = "2026-12-02T03:00:00Z";
    assert!(c.touch_file(d, "Movies/A (2000).mkv", scan).unwrap());

    // Drive unplugged: nothing is removed.
    c.set_drive_mounted(d, false).unwrap();
    assert_eq!(c.remove_unseen(d, scan).unwrap(), 0);
    assert_eq!(c.file_count(Some(d)).unwrap(), 2);

    // Mounted again: B is removed.
    c.set_drive_mounted(d, true).unwrap();
    assert_eq!(c.remove_unseen(d, scan).unwrap(), 1);
    assert!(c.file(d, "Movies/B (2001).mkv").unwrap().is_none());
    assert!(c.remove_file(d, "Movies/A (2000).mkv").unwrap());
    assert_eq!(c.file_count(Some(d)).unwrap(), 0);
}

#[test]
fn activity_and_secrets() {
    let c = Catalog::open_in_memory().unwrap();
    c.log_activity("2026-09-01T00:00:00Z", "scan", "old")
        .unwrap();
    c.log_activity("2026-12-01T00:00:00Z", "scan", "full scan done")
        .unwrap();
    c.log_activity("2026-12-02T00:00:00Z", "drive", "drive2 unmounted")
        .unwrap();

    let recent = c.recent_activity(2).unwrap();
    assert_eq!(
        recent
            .iter()
            .map(|a| a.message.as_str())
            .collect::<Vec<_>>(),
        ["drive2 unmounted", "full scan done"]
    );

    assert_eq!(c.prune_activity("2026-11-01T00:00:00Z").unwrap(), 1);
    assert_eq!(c.recent_activity(10).unwrap().len(), 2);

    assert_eq!(c.secret("plex_token").unwrap(), None);
    c.set_secret("plex_token", "a").unwrap();
    c.set_secret("plex_token", "b").unwrap();
    assert_eq!(c.secret("plex_token").unwrap().as_deref(), Some("b"));
}

#[test]
fn backup_has_no_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let c = Catalog::open(dir.path().join("catalog.db")).unwrap();
    c.set_secret("plex_token", "secret").unwrap();
    c.log_activity("2026-12-05T00:00:00Z", "scan", "hello")
        .unwrap();
    assert!(c.size_bytes().unwrap() > 0);
    let dest = dir.path().join("backup.db");
    c.backup_to(&dest).unwrap();
    let copy = Catalog::open(&dest).unwrap();
    assert_eq!(copy.secret("plex_token").unwrap(), None);
    assert_eq!(copy.recent_activity(10).unwrap().len(), 1);
    // The live catalog keeps its token.
    assert_eq!(c.secret("plex_token").unwrap().as_deref(), Some("secret"));
}
