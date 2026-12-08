//! Drive detection (docs/BUILD_SPEC.md, "Drive detection").

use std::path::Path;

use mediaorg_api::settings::{DriveSetting, LibrarySettings};
use mediaorg_api::{DriveCandidate, DriveRole, Settings};
use mediaorg_core::FileKind;
use mediaorg_core::parser::{ParseRules, VIDEO_EXTS, parse_path};
use walkdir::WalkDir;

use crate::platform::Mount;

/// Filesystems that can hold a media library.
const DATA_FS: &[&str] = &[
    "ext4", "ext3", "ext2", "xfs", "btrfs", "ntfs", "ntfs3", "fuseblk", "exfat", "vfat", "f2fs",
    "zfs",
];

/// System mount points that are never media drives.
const SYSTEM_MOUNTS: &[&str] = &[
    "/",
    "/boot",
    "/boot/efi",
    "/home",
    "/var",
    "/tmp",
    "/usr",
    "/opt",
    "/srv",
    "/root",
];
const SYSTEM_PREFIXES: &[&str] = &[
    "/proc", "/sys", "/dev", "/run", "/snap", "/var/lib", "/boot", "/efi",
];

/// Video files sampled in the top levels before deciding.
const SAMPLE_LIMIT: u32 = 2000;
/// A mount with no library folders needs this many videos to count.
const MIN_VIDEOS: u32 = 100;

/// Mounts worth inspecting: data filesystems outside system locations,
/// whole filesystems only (no bind mounts), each device once.
pub fn candidate_mounts(mounts: &[Mount]) -> Vec<&Mount> {
    let mut seen = std::collections::HashSet::new();
    mounts
        .iter()
        .filter(|m| DATA_FS.contains(&m.fstype.as_str()))
        .filter(|m| m.fs_root == "/")
        .filter(|m| !SYSTEM_MOUNTS.contains(&m.mount_point.as_str()))
        .filter(|m| {
            // GNOME mounts removable drives under /run/media/<user>/.
            m.mount_point.starts_with("/run/media/")
                || !SYSTEM_PREFIXES
                    .iter()
                    .any(|p| m.mount_point == *p || m.mount_point.starts_with(&format!("{p}/")))
        })
        .filter(|m| seen.insert(m.source.clone()))
        .collect()
}

/// What a quick look at the top of a drive finds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inspection {
    pub movie_dirs: Vec<String>,
    pub tv_dirs: Vec<String>,
    pub videos: u32,
    pub episodes: u32,
}

impl Inspection {
    pub fn looks_like_media(&self) -> bool {
        !self.movie_dirs.is_empty() || !self.tv_dirs.is_empty() || self.videos > MIN_VIDEOS
    }

    pub fn suggested_role(&self) -> DriveRole {
        match (self.movie_dirs.is_empty(), self.tv_dirs.is_empty()) {
            (false, true) => DriveRole::Movies,
            (true, false) => DriveRole::Tv,
            (false, false) => DriveRole::Mixed,
            (true, true) if self.videos == 0 => DriveRole::Mixed,
            (true, true) => {
                let share = self.episodes * 100 / self.videos;
                if share >= 80 {
                    DriveRole::Tv
                } else if share <= 20 {
                    DriveRole::Movies
                } else {
                    DriveRole::Mixed
                }
            }
        }
    }
}

/// Look at the first levels of `root`: library folder names (depth 1 and 2)
/// and a sample of video files (depth 4, the depth of
/// `TV Shows/Show/Season 1/file.mkv`).
pub fn inspect(root: &Path, lib: &LibrarySettings) -> Inspection {
    let rules = ParseRules::new(lib.movie_dirs.clone(), lib.tv_dirs.clone());
    let mut found = Inspection::default();
    let is_one_of = |name: &str, list: &[String]| list.iter().any(|d| d.eq_ignore_ascii_case(name));
    for entry in WalkDir::new(root)
        .min_depth(1)
        .max_depth(4)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy();
        if entry.file_type().is_dir() {
            if entry.depth() <= 2 {
                if is_one_of(&name, &lib.movie_dirs)
                    && !found.movie_dirs.contains(&name.to_string())
                {
                    found.movie_dirs.push(name.to_string());
                } else if is_one_of(&name, &lib.tv_dirs)
                    && !found.tv_dirs.contains(&name.to_string())
                {
                    found.tv_dirs.push(name.to_string());
                }
            }
            continue;
        }
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        if entry.file_type().is_file() && VIDEO_EXTS.contains(&ext.as_str()) {
            found.videos += 1;
            let rel = entry
                .path()
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            if parse_path(&rel, &rules).kind == FileKind::Episode {
                found.episodes += 1;
            }
            if found.videos >= SAMPLE_LIMIT {
                break;
            }
        }
    }
    found
}

/// True if a Plex path mapping points into this mount (Plex sees container
/// paths, so only the mapped host folders say where its libraries are).
fn holds_plex_folder(mount_point: &str, settings: &Settings) -> bool {
    if !settings.plex.enabled {
        return false;
    }
    let mp = mount_point.trim_end_matches('/');
    if mp.is_empty() {
        return false; // the root filesystem holds everything
    }
    settings.plex.path_map.iter().any(|m| {
        let host = m.host.trim_end_matches('/');
        host == mp || host.starts_with(&format!("{mp}/"))
    })
}

/// Detect media drives among `mounts`. `uuid_of` resolves a device to its
/// filesystem UUID (injected for tests).
pub fn detect(
    mounts: &[Mount],
    settings: &Settings,
    uuid_of: impl Fn(&str) -> Option<String>,
) -> Vec<DriveCandidate> {
    let mut out = Vec::new();
    for m in candidate_mounts(mounts) {
        let found = inspect(Path::new(&m.mount_point), &settings.library);
        if !found.looks_like_media() && !holds_plex_folder(&m.mount_point, settings) {
            continue;
        }
        let uuid = uuid_of(&m.source);
        let known_label = settings
            .drives
            .iter()
            .find(|d| (uuid.is_some() && d.uuid == uuid) || d.root == m.mount_point)
            .map(|d| d.label.clone());
        out.push(DriveCandidate {
            root: m.mount_point.clone(),
            uuid,
            fstype: m.fstype.clone(),
            suggested_role: found.suggested_role(),
            movie_dirs: found.movie_dirs.clone(),
            tv_dirs: found.tv_dirs.clone(),
            video_files_sampled: found.videos,
            known_label,
        });
    }
    out
}

/// Detect the filesystems backing `paths` (used for `roles.games`, including
/// `/home` and Fedora Btrfs subvolumes where `fs_root` is `/home`).
pub fn detect_mounts_for_paths(
    mounts: &[Mount],
    paths: &[std::path::PathBuf],
    uuid_of: impl Fn(&str) -> Option<String>,
) -> Vec<DriveSetting> {
    let mut out = Vec::new();
    let mut seen_roots = std::collections::HashSet::new();
    for p in paths {
        let s = p.to_string_lossy();
        let Some(m) = mounts
            .iter()
            .filter(|m| DATA_FS.contains(&m.fstype.as_str()))
            .filter(|m| {
                let mp = m.mount_point.trim_end_matches('/');
                mp.is_empty()
                    || s.as_ref() == m.mount_point
                    || s.starts_with(&format!("{mp}/"))
            })
            .max_by_key(|m| m.mount_point.len())
        else {
            continue;
        };
        if !seen_roots.insert(m.mount_point.clone()) {
            continue;
        }
        let base_label = if m.mount_point == "/" {
            "root".to_string()
        } else {
            Path::new(&m.mount_point)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("disk")
                .to_string()
        };
        let mut label = base_label.clone();
        let mut n = 2;
        while out.iter().any(|d: &DriveSetting| d.label == label) {
            label = format!("{base_label}{n}");
            n += 1;
        }
        out.push(DriveSetting {
            label,
            root: m.mount_point.clone(),
            uuid: uuid_of(&m.source),
            role: DriveRole::Mixed,
            removable: m.mount_point.starts_with("/run/media/"),
        });
    }
    out
}

/// Add new candidates to the settings as `driveN`. Returns the labels added.
pub fn add_candidates(settings: &mut Settings, candidates: &[DriveCandidate]) -> Vec<String> {
    let mut added = Vec::new();
    for c in candidates.iter().filter(|c| c.known_label.is_none()) {
        let mut n = settings.drives.len() + 1;
        while settings
            .drives
            .iter()
            .any(|d| d.label == format!("drive{n}"))
        {
            n += 1;
        }
        let label = format!("drive{n}");
        settings.drives.push(DriveSetting {
            label: label.clone(),
            root: c.root.clone(),
            uuid: c.uuid.clone(),
            role: c.suggested_role,
            removable: c.root.starts_with("/run/media/"),
        });
        added.push(label);
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(point: &str, fstype: &str, source: &str) -> Mount {
        Mount {
            mount_point: point.into(),
            fstype: fstype.into(),
            source: source.into(),
            fs_root: "/".into(),
        }
    }

    #[test]
    fn filters_system_and_duplicate_mounts() {
        let mut bind = mount("/srv/movies", "ext4", "/dev/sdb1");
        bind.fs_root = "/Movies".into();
        let mounts = vec![
            mount("/", "btrfs", "/dev/nvme0n1p3"),
            mount("/home", "btrfs", "/dev/nvme0n1p3"),
            mount("/boot", "ext4", "/dev/nvme0n1p2"),
            mount("/boot/efi", "vfat", "/dev/nvme0n1p1"),
            mount("/proc", "proc", "proc"),
            mount("/run/user/1000", "tmpfs", "tmpfs"),
            mount("/var/lib/docker/overlay2/x", "ext4", "/dev/sde1"),
            mount("/mnt/media1", "ext4", "/dev/sdb1"),
            mount("/mnt/media2", "xfs", "/dev/sdc1"),
            mount("/mnt/media2-again", "xfs", "/dev/sdc1"),
            mount("/run/media/owner/Backup", "exfat", "/dev/sdd1"),
            bind,
        ];
        let points: Vec<&str> = candidate_mounts(&mounts)
            .iter()
            .map(|m| m.mount_point.as_str())
            .collect();
        assert_eq!(
            points,
            ["/mnt/media1", "/mnt/media2", "/run/media/owner/Backup"]
        );
    }

    fn touch(root: &Path, rel: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn inspects_and_detects_roles() {
        let movies = tempfile::tempdir().unwrap();
        touch(movies.path(), "Movies/Alien (1979)/Alien (1979).mkv");
        let tv = tempfile::tempdir().unwrap();
        touch(tv.path(), "TV Shows/Lost/Season 1/Lost - S01E01.mkv");
        let other = tempfile::tempdir().unwrap();
        touch(other.path(), "documents/letter.txt");
        let loose = tempfile::tempdir().unwrap();
        for i in 1..=120 {
            touch(
                loose.path(),
                &format!("stuff/Show {i}/Show {i} - S01E01.mkv"),
            );
        }

        let lib = LibrarySettings::default();
        assert_eq!(
            inspect(movies.path(), &lib).suggested_role(),
            DriveRole::Movies
        );
        assert_eq!(inspect(tv.path(), &lib).suggested_role(), DriveRole::Tv);
        assert!(!inspect(other.path(), &lib).looks_like_media());
        let l = inspect(loose.path(), &lib);
        assert!(l.looks_like_media());
        assert_eq!(l.suggested_role(), DriveRole::Tv);

        let s = |p: &tempfile::TempDir| p.path().to_string_lossy().into_owned();
        let mounts = vec![
            mount(&s(&movies), "ext4", "/dev/sdb1"),
            mount(&s(&tv), "ext4", "/dev/sdc1"),
            mount(&s(&other), "ext4", "/dev/sdd1"),
        ];
        let mut settings = Settings::default();
        let found = detect(&mounts, &settings, |src| {
            Some(format!("uuid-{}", &src[5..]))
        });
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].uuid.as_deref(), Some("uuid-sdb1"));
        assert_eq!(found[0].movie_dirs, ["Movies"]);
        assert_eq!(found[1].suggested_role, DriveRole::Tv);

        assert_eq!(add_candidates(&mut settings, &found), ["drive1", "drive2"]);
        assert_eq!(settings.drives[1].role, DriveRole::Tv);
        // Detecting again recognizes them.
        let again = detect(&mounts, &settings, |src| {
            Some(format!("uuid-{}", &src[5..]))
        });
        assert_eq!(again[0].known_label.as_deref(), Some("drive1"));
        assert!(add_candidates(&mut settings, &again).is_empty());
    }
}
