# Media Organizer User Guide

Media Organizer lets you view and inspect your **Plex media server** and **Fedora gaming PC** from one desktop app (`mediaorg`), running on either machine or both.

> **Read-only:** The `mediaorgd` service never launches, moves, renames, or deletes your media, games, or ROMs. The only file action in the app is **Move to Trash** on individual media files (behind a confirmation step).

---

## 1. Connecting both machines

1. **First launch:**
   - Enter the local service address (`http://localhost:8740`) and the API token from `/etc/mediaorg/config.toml` (`sudo grep token /etc/mediaorg/config.toml`).
   - Or click **Skip for now** to jump straight to **Settings → Machines**.
2. **Add a second machine:**
   - Open **Settings → Machines**.
   - Enter a name (e.g. `plexbox` or `gamerig`), its LAN address (`http://<hostname-or-ip>:8740`), and its token.
   - Click **Add machine**, then **Test** to verify the connection and see its capabilities (`media` or `games`).
   - Config is saved on your PC at `~/.config/mediaorg/app.toml`.

If one machine is powered off or unreachable, its screens still show the last loaded data with an **Offline since …** indicator.

---

## 2. Screens

The sidebar only shows screens supported by your connected machines:

### Overview
- One status card per machine showing online/offline state, capabilities (`media` / `games`), last scan time, and counts (movies/shows/files or games/ROMs). While a scan is running, a **Stop scan** button appears next to `Scanning…` (and a **Stop** button appears in the sidebar footer) to cancel it safely without writing partial data.
- Quick search bar for media titles, drive cards for both machines, and combined problem counts.

### Library *(media machine)*
- Search and filter movies and TV shows (**All**, **Movies**, **TV**, per-drive chips, **Has problems**, and **A–Z**).
- Click any title to open the detail panel with exact folder/file paths, **Copy full path**, **Open folder**, and **Move to Trash** (with confirmation).

### Drives
- Usage bars and space-by-show block maps for all drives/disks across connected machines.
- **Needs attention** sidebar for split shows, misplaced titles, and exact duplicates, plus recent activity.

### Games *(gaming PC)*
Three tabs at the top (your selected tab is remembered):

- **Library:**
  - Search by title, filter by **All / PC / Emulated**, launcher source (**Steam**, **Heroic (Epic/GOG/Amazon)**, **Faugus**, **ROM**, **Loose**), **Has problems**, **System** dropdown, **A–Z** bar, and sort (**Title**, **Size**, **Last played**).
  - Shows cached launcher cover art when available, or a colored tile with initials.
- **Shelves:**
  - Counts and total size grouped by PC launcher source and emulated system. Click **See all →** to jump into the **Library** tab filtered to that shelf.
- **Storage:**
  - Per-disk usage bars split by source, searchable/sortable table with full install paths, and a **Needs attention** panel listing leftover Proton/Faugus prefixes, duplicate installs, broken entries, and unknown ROMs.
- **Detail panel (all tabs):**
  - Click any game to see every install of that title, its full path, runner/platform, Proton/Wine prefix, playtime, and every file in a ROM set, with **Copy full path** and **Open folder**.
- **Export:**
  - Click **CSV** or **HTML** in the top-right to download a full games inventory report to `~/Downloads`.

### Problems & Activity
- Both screens merge items from all connected machines, with a machine badge on each row and a machine dropdown filter.
- **Dismiss** on a problem routes to whichever machine owns that problem.
- **Export (CSV / HTML)** on Problems downloads a report to `~/Downloads`.

### Settings
- **Machines:** Add, rename, edit, test, or remove machines.
- **Service settings for:** When multiple machines are connected, use the tabs to switch which machine's service settings you are editing.
  - **Drives** and **Background service** (live watching, daily scan time, activity retention, **Rescan now**, and **Stop scan** while scanning) appear for every machine.
  - **Library rules** and **Plex** appear only for machines with the `media` role.
  - **Open folder from another PC:** Map server paths to local/network paths (e.g. `/mnt/media1` → `smb://plexbox/media1`) so **Open folder** works when viewing a remote machine.
  - **Reports & Backup:** Download reports or a SQLite catalog backup (without secrets).
- **Appearance:** Switch between Dark and Light themes.
