# Setting up Media Organizer on the Fedora server

A step-by-step guide for the first install on the Plex server (Fedora with
GNOME). Allow about 30 minutes, most of it for the first build.

What you end up with:

- **`mediaorgd`**, a background service that catalogs the media drives
  (read-only), watches them for changes and reads Plex.
- **Media Organizer**, the desktop app, in the GNOME app grid.

Nothing here moves, renames or deletes media files. The service can't write
to the drives: systemd blocks it.

---

## 1. Before you start

- Both media drives are **mounted** (e.g. under `/mnt` via `/etc/fstab`; drives
  automounted under `/run/media/<you>` only mount after desktop login, not at
  boot).
- You can use `sudo`.
- Plex runs in Docker with **host networking** or **port 32400 published**,
  so the service can reach it at `http://localhost:32400`. Check with:

  ```bash
  curl -s http://localhost:32400/identity
  ```

  Any XML reply means it's reachable. "Connection refused" means the
  container doesn't publish the port.

---

## 2. Get the code

If `git` isn't installed yet: `sudo dnf install git`.

```bash
cd ~
git clone https://github.com/Wolvie1975/Media-Organizer-App.git
cd Media-Organizer-App
git checkout development
```

Already cloned? Update instead:

```bash
cd ~/Media-Organizer-App
git checkout development
git pull
```

---

## 3. Install build tools

```bash
sudo dnf install rust cargo gcc pkgconf-pkg-config acl openssl \
  libxkbcommon-devel wayland-devel fontconfig-devel
```

Check the Rust version: it needs **1.85 or newer**.

```bash
rustc --version
```

If it's older, or step 4 fails with "requires rustc 1.xx", remove the distro
packages, install current Rust with rustup, and open a new terminal:

```bash
sudo dnf remove rust cargo
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

---

## 4. Run the tests

This is the first time the Linux-only code runs (drive detection by
filesystem UUID, file watching), so test before installing:

```bash
cargo test
```

Every line should end in `test result: ok`. **If anything fails, stop here
and send me the output.**

---

## 5. Build

```bash
cargo build --release
```

The first build takes several minutes. Run it as your normal user, not
with `sudo`.

---

## 6. Install

```bash
sudo packaging/install.sh
```

Add `--lan` if you also want to use the app from another PC on your
network:

```bash
sudo packaging/install.sh --lan
```

What the script does:

1. Creates a `mediaorg` system user and `/var/lib/mediaorg`.
2. Writes `/etc/mediaorg/config.toml` with a random access token.
3. Raises the Linux file-watch limit (needed to watch thousands of folders).
4. **Asks about each drive it finds:**

   ```
   Let the service read /mnt/media1? [y/N]
   ```

   Answer **y** for both media drives. Granting access on a big drive takes
   a minute or so.
5. Installs and starts the `mediaorgd` service.
6. Installs the app, its icon and launcher for your account, already
   connected to the service.

At the end it prints a summary with the **token**. Keep it if you'll use
the app from another PC.

The script is safe to run again at any time.

---

## 7. Check the service

```bash
systemctl status mediaorgd
```

It should say **active (running)**. To follow its log:

```bash
journalctl -u mediaorgd -f
```

You should see it detect the drives and start a full scan.

---

## 8. Open the app

Open **Media Organizer** from the GNOME app grid (press the Super key and
type "media").

Check, in this order:

1. **Settings → Drives:** both drives are listed and **mounted**, with the
   right role (**movies** for the movie drive, **tv** for the TV drive).
   Fix a wrong role or label, then click **Save service settings**.
   - A drive missing? Click **Detect drives**, then **Add** next to it,
     then **Save service settings**.
2. **Overview:** wait for the first scan to finish (the bottom-left corner
   shows "Scanning…" until then). Then compare the movie and show counts
   with Plex.
3. **Library:** search for a title, click it, and check that the drive and
   folder are right.

---

## 9. Connect Plex

You need your Plex token. In Plex Web: open any movie, click **⋯ → Get
Info → View XML**. The token is the `X-Plex-Token=` value at the end of the
address that opens.

In the app, go to **Settings → Plex**:

1. Turn on **Use Plex**. Leave the address as `http://localhost:32400`.
2. Paste the token and click **Save token**.
3. Click **Save service settings** (at the bottom) to save the switch.
4. Click **Test connection**. It should show your server name and the Plex
   library folders, e.g. `/data/movies`.
5. Click **Sync now**.
6. Plex runs in Docker, so it sees folders such as `/data/movies` rather
   than `/mnt/media1/Movies`. If the status says some files "have no host
   path":
   - Click **Suggest**. The app matches Plex's files to files on your
     drives and proposes each mapping.
   - Click **Use** for each suggestion that looks right, then **Save
     service settings**.

   If Suggest finds nothing, look up the folder mappings with
   `docker inspect <plex-container> | grep -A3 '"Source"'` and enter them
   by hand under **Path mappings**.

After that, the Library shows Plex posters, and **Problems** lists files
Plex hasn't matched ("Not in Plex") and Plex entries whose file is gone
("Missing from disk").

---

## 10. Quick tests

- **Live watching:** copy, rename or delete a file on a media drive. It
  appears in **Activity** within a few seconds.
- **Reports:** Problems → **Export → HTML** saves a report to `~/Downloads`.
  Click **Open** to view it.
- **Restart survives:** `sudo systemctl restart mediaorgd`, then reopen the
  app. Everything is still there.

---

## Using the app from another PC (optional)

1. Install with `--lan` (step 6). You can re-run the script with `--lan` on
   an existing install.
2. Open port 8740 to your home network only. Adjust the subnet to match
   yours:

   ```bash
   sudo firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address=192.168.1.0/24 port port=8740 protocol=tcp accept'
   sudo firewall-cmd --reload
   ```

3. On the other PC, start the app and enter `http://<server-ip>:8740` and
   the token. To find the token again:

   ```bash
   sudo grep token /etc/mediaorg/config.toml
   ```

---

## Updating later

```bash
cd ~/Media-Organizer-App
git pull
cargo build --release
sudo packaging/install.sh
```

The catalog, settings and Plex token are kept.

**After adding a new drive:** mount it, re-run `sudo packaging/install.sh`
(answer **y** for the new drive), then click **Detect drives** in Settings.

---

## Troubleshooting

**The service won't start.**
Run `journalctl -u mediaorgd -n 50`. The last lines say why.

**A drive shows "not mounted" but it is mounted.**
The service recognizes drives by filesystem UUID. Check that the drive's
UUID matches the one in Settings → Drives (`lsblk -f` shows UUIDs). If you
reformatted or replaced the drive, remove it in Settings and click
**Detect drives**.

**A drive is empty in the app, or the log says "permission denied".**
Re-run `sudo packaging/install.sh` and answer **y** for that drive. To check
access by hand:

```bash
sudo -u mediaorg ls /mnt/media1
```

**The installer warns a drive "does not support ACLs".**
The drive is NTFS or exFAT. Those need a mount option that lets other users
read it (e.g. `umask=022` in `/etc/fstab`). Send me the drive's line from
`/etc/fstab` and I'll give you the exact change.

**Plex: "cannot reach Plex at http://localhost:32400".**
The Docker container doesn't publish port 32400. Add `-p 32400:32400/tcp`
(or use `--network host`) and recreate the container.

**Plex: "Plex rejected the token".**
Get a fresh token (step 9) and save it again.

**Live changes don't show up, and the log mentions inotify or watches.**
Check the limit is applied: `sysctl fs.inotify.max_user_watches` should
print `524288`. If not: `sudo sysctl --system`.

**SELinux.**
The service doesn't need any SELinux changes. If you suspect it anyway:
`sudo ausearch -m avc -ts recent | grep mediaorg`.

**The app won't open from the app grid.**
Start it from a terminal to see the error: `~/.local/bin/mediaorg`.

**Removing everything:** see "Uninstall" in the README.

---

## Gaming PC (Fedora)

> **No Plex needed:** On the gaming PC, skip all Plex setup steps above—Plex is only for the media server.

To scan PC and emulated games on a second Fedora machine:

1. **Install or upgrade the RPM** (built with `packaging/build-rpm.sh`):

   First install:

   ```bash
   sudo dnf install ./media-organizer-0.2.4-1.fc45.x86_64.rpm
   ```

   Upgrading an existing install (keeps `/etc/mediaorg/config.toml` and `/var/lib/mediaorg/`, and restarts `mediaorgd`):

   ```bash
   sudo dnf upgrade ./media-organizer-0.2.4-1.fc45.x86_64.rpm
   ```

2. **Configure the games role and read-only ACLs** (replace `/mnt/roms` if your ROMs live elsewhere):

   ```bash
   sudo mediaorg-setup --role games --lan --rom-root /mnt/roms
   ```

   This writes `[roles]` (`media = false`, `games = true`), sets `listen = "0.0.0.0:8740"` in `/etc/mediaorg/config.toml`, grants `mediaorg` read-only (`rX`) ACLs to your Steam, Heroic, Faugus, RetroArch, ES-DE, and ROM folders, and prints the service token.

   > **SELinux note:** Home folders are labeled `user_home_t`, and `/usr/bin/mediaorgd` from the RPM runs unconfined, so POSIX ACLs are enough.

3. **Open port 8740 to your home network only:**

   ```bash
   sudo firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address=192.168.1.0/24 port port=8740 protocol=tcp accept'
   sudo firewall-cmd --reload
   ```

4. **Add the gaming PC in the desktop app:** open **Settings → Machines**, add the gaming PC's address (e.g. `http://gamerig.local:8740`) and the token printed in step 2, then click **Add machine**.

---

## Using the app on both machines

See [USER_GUIDE.md](USER_GUIDE.md) for a complete walkthrough of connecting both machines and using **Overview**, **Library**, **Drives**, **Games**, **Problems**, **Activity**, and **Settings**.

---

## Send me after the first run

- The output of `cargo test` (or just "all ok").
- Anything that failed, with its output.
- The movie and show counts in the app and in Plex.
- Anything that looks wrong in Library, Drives or Problems.
