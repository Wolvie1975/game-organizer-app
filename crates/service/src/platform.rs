//! Platform layer: mount table, filesystem UUIDs and mount checks.
//!
//! The mountinfo parser is plain text processing and is tested on every OS.
//! Reading the real mount table and `/dev/disk/by-uuid` only happens on
//! Linux; elsewhere (Windows development) there are no mounts to detect and a
//! drive counts as mounted when its root folder exists and is not empty.

use std::path::Path;
use std::sync::Arc;

/// One line of `/proc/self/mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub mount_point: String,
    pub fstype: String,
    /// Device, e.g. `/dev/sdb1`.
    pub source: String,
    /// Root of the mount within its filesystem; not `/` for bind mounts and
    /// btrfs subvolumes.
    pub fs_root: String,
}

/// Parse `/proc/self/mountinfo` text. Format (man 5 proc):
/// `36 35 98:0 /fsroot /mnt/point rw,noatime master:1 - ext4 /dev/sdb1 rw`
pub fn parse_mountinfo(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (pre, post) = line.split_once(" - ")?;
            let pre: Vec<&str> = pre.split(' ').collect();
            let mut post = post.split(' ');
            let fstype = post.next()?;
            let source = post.next()?;
            Some(Mount {
                fs_root: unescape(pre.get(3)?),
                mount_point: unescape(pre.get(4)?),
                fstype: fstype.to_string(),
                source: unescape(source),
            })
        })
        .collect()
}

/// mountinfo escapes space, tab, newline and backslash as `\ooo` octal.
fn unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..i + 4]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let v = (bytes[i + 1] - b'0') * 64 + (bytes[i + 2] - b'0') * 8 + (bytes[i + 3] - b'0');
            out.push(v);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The system's mounts (empty when not on Linux).
pub fn read_mounts() -> Vec<Mount> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/self/mountinfo")
            .map(|t| parse_mountinfo(&t))
            .unwrap_or_default()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

/// Filesystem UUID of a block device, from `/dev/disk/by-uuid`.
pub fn uuid_of_device(source: &str) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let dev = std::fs::canonicalize(source).ok()?;
        std::fs::read_dir("/dev/disk/by-uuid")
            .ok()?
            .flatten()
            .find_map(|e| {
                let target = std::fs::canonicalize(e.path()).ok()?;
                (target == dev).then(|| e.file_name().to_string_lossy().into_owned())
            })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = source;
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MountState {
    /// Mounted at `root` (which may differ from the configured root when the
    /// mount point changed).
    Mounted {
        root: String,
    },
    NotMounted,
}

/// Decides whether a drive is present. Injected so tests can use temp dirs.
pub trait MountProbe: Send + Sync {
    fn probe(&self, root: &str, uuid: Option<&str>) -> MountState;
}

/// Mounted when the root exists and is a non-empty directory. Used on
/// Windows, in tests, and on Linux for drives with no UUID.
pub struct ExistsProbe;

impl MountProbe for ExistsProbe {
    fn probe(&self, root: &str, _uuid: Option<&str>) -> MountState {
        let non_empty = std::fs::read_dir(root)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false);
        if non_empty {
            MountState::Mounted {
                root: root.to_string(),
            }
        } else {
            MountState::NotMounted
        }
    }
}

/// Linux: a drive with a UUID is mounted when a mount's device has that
/// UUID. An unplugged drive leaves an empty mount point folder behind, so
/// checking that the folder exists is not enough.
#[cfg(target_os = "linux")]
pub struct MountInfoProbe;

#[cfg(target_os = "linux")]
impl MountProbe for MountInfoProbe {
    fn probe(&self, root: &str, uuid: Option<&str>) -> MountState {
        let Some(uuid) = uuid else {
            return ExistsProbe.probe(root, None);
        };
        let link = Path::new("/dev/disk/by-uuid").join(uuid);
        let Ok(dev) = std::fs::canonicalize(&link) else {
            return MountState::NotMounted;
        };
        let mounts = read_mounts();
        let on_dev: Vec<&Mount> = mounts
            .iter()
            .filter(|m| std::fs::canonicalize(&m.source).is_ok_and(|s| s == dev))
            .collect();
        // Prefer the configured root, then a whole-filesystem mount.
        let best = on_dev
            .iter()
            .find(|m| m.mount_point == root)
            .or_else(|| on_dev.iter().find(|m| m.fs_root == "/"))
            .or_else(|| on_dev.first());
        match best {
            Some(m) => MountState::Mounted {
                root: m.mount_point.clone(),
            },
            None => MountState::NotMounted,
        }
    }
}

pub fn default_probe() -> Arc<dyn MountProbe> {
    #[cfg(target_os = "linux")]
    {
        Arc::new(MountInfoProbe)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Arc::new(ExistsProbe)
    }
}

/// (total, available) bytes of the filesystem holding `path`.
pub fn space(path: &Path) -> Option<(i64, i64)> {
    let s = fs4::statvfs(path).ok()?;
    Some((
        i64::try_from(s.total_space()).ok()?,
        i64::try_from(s.available_space()).ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
22 1 0:21 / / rw,relatime shared:1 - btrfs /dev/nvme0n1p3 rw,seclabel,compress=zstd:1,subvol=/root
23 22 0:5 / /dev rw,nosuid shared:2 - devtmpfs devtmpfs rw,size=4096k
24 22 0:21 /home /home rw,relatime shared:3 - btrfs /dev/nvme0n1p3 rw,subvol=/home
25 22 0:22 / /proc rw,nosuid,nodev,noexec,relatime shared:4 - proc proc rw
26 22 259:1 / /boot rw,relatime shared:5 - ext4 /dev/nvme0n1p2 rw
27 22 8:17 / /mnt/media1 rw,relatime shared:6 - ext4 /dev/sdb1 rw
28 22 8:33 / /mnt/media\\0402 rw,relatime shared:7 - xfs /dev/sdc1 rw
29 22 0:30 / /run/user/1000 rw shared:8 - tmpfs tmpfs rw
30 22 8:49 / /run/media/owner/Backup rw shared:9 - exfat /dev/sdd1 rw
31 22 8:17 /Movies /srv/movies rw shared:6 - ext4 /dev/sdb1 rw
";

    #[test]
    fn parses_sample() {
        let m = parse_mountinfo(SAMPLE);
        assert_eq!(m.len(), 10);
        assert_eq!(
            m[5],
            Mount {
                mount_point: "/mnt/media1".into(),
                fstype: "ext4".into(),
                source: "/dev/sdb1".into(),
                fs_root: "/".into()
            }
        );
        assert_eq!(m[6].mount_point, "/mnt/media 2");
        assert_eq!(m[2].fs_root, "/home");
        assert_eq!(m[9].fs_root, "/Movies");
    }

    #[test]
    fn exists_probe() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        assert_eq!(
            ExistsProbe.probe(&root, None),
            MountState::NotMounted,
            "empty folder = unplugged"
        );
        std::fs::write(dir.path().join("x"), b"").unwrap();
        assert_eq!(
            ExistsProbe.probe(&root, None),
            MountState::Mounted { root: root.clone() }
        );
        assert_eq!(
            ExistsProbe.probe(&format!("{root}/missing"), None),
            MountState::NotMounted
        );
    }
}
