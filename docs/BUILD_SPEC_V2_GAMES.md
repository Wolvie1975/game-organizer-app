# Media Organizer v2: Games Build Spec

As of 2026-12-06 · Builds on v1 ([BUILD_SPEC.md](BUILD_SPEC.md)) · Screen concepts: [Media Organizer concepts](https://claude.ai/artifact/KH8Tufp1VrhNbtBPxbZaoG), row "Games (v2)"

## 1. Summary

v2 adds Linux PC games, including emulated games, from a second Fedora machine (the gaming PC). The same `mediaorgd` service runs there with a games scanner, and the desktop app connects to both machines and gains a **Games** screen.

**v2 is done when** the owner opens the app, sees both machines, and can find any installed game or ROM, see its exact location, see what fills each disk on the gaming PC, and review games problems (duplicates, broken entries, leftover Proton prefixes, unknown ROMs).

### Rules carried over from v1

- The service is read-only. It never launches, installs, moves or deletes games.
- No internet lookups. Cover art is used only where a launcher already has it cached locally.
- The gaming PC scans only games; the Plex server scans only media.

### Not in v2

Launching games; installing or updating; cloud saves; achievements; non-Linux machines; standalone emulator libraries beyond what ROM folders, RetroArch and ES-DE expose; checksum matching against No-Intro/Redump DATs; game Move to Trash (may follow later, same confirm rules as v1).

## 2. How it fits

```
 Plex server (Fedora)                      Gaming PC (Fedora)
 mediaorgd  roles: media                   mediaorgd  roles: games
   drives, Plex, catalog                     Steam, Heroic, Faugus, ROMs, loose installs
        │                                          │
        └───── HTTP API + token, home network ─────┘
                           │
                 Desktop app (mediaorg)
          Overview · Library · Drives · Games · Problems · Activity · Settings
```

Both machines install the same `media-organizer` RPM. A role setting decides what each service scans.

## 3. Service changes (`mediaorgd`)

### 3.1 Roles

Add a `[roles]` table to the bootstrap config `/etc/mediaorg/config.toml`. Missing table = media only, so v1 installs keep working unchanged.

```toml
[roles]
media = false
games = true
```

- `GET /status` gains `capabilities: ["media"] | ["games"] | ["media","games"]` and, for games, `game_count`, `rom_count`.
- Media endpoints return `404 role_disabled` when media is off; games endpoints the same when games is off.
- A `Scanner` trait in `core` (`fn scan(&self, ctx) -> Result<ScanOutput>`) wraps the existing media scanner and each games source, so the scheduler, watcher and activity log are shared.

### 3.2 Games settings (service-writable `settings.toml`)

```toml
[games]
users = ["jason"]                 # home folders to read launchers from; detected on first start
steam = true
heroic = true
faugus = true
retroarch = true
esde = true
rom_roots = ["/mnt/roms"]          # each subfolder named after a system
loose_roots = ["~/Games"]          # each subfolder with an executable is one game
ignore = ["**/Proton*", "**/Steamworks Shared", "**/SteamLinuxRuntime*"]
```

First start: detect users with a home folder that contains `~/.local/share/Steam`, `~/.var/app/com.valvesoftware.Steam`, `~/.config/heroic`, `~/.var/app/com.heroicgameslauncher.hgl`, `~/.config/faugus-launcher` or `~/.var/app/io.github.Faugus.faugus-launcher`, and suggest ROM roots from mounts containing folders named after known systems. Standalone emulators (PCSX2, RPCS3, Xenia, Dolphin, Azahar/Citra) are covered through `rom_roots`. The owner confirms in Settings.

### 3.3 Sources

Each source is checked at both the native and the Flatpak path. All reads are read-only; SQLite files are opened with `?mode=ro&immutable=1` on a copy-free read.

| Source | Where | What is read |
| --- | --- | --- |
| **Steam** (native, Proton) | `~/.local/share/Steam`, `~/.var/app/com.valvesoftware.Steam/.local/share/Steam` | `steamapps/libraryfolders.vdf` lists every library path. In each library, `steamapps/appmanifest_<appid>.acf`: `appid`, `name`, `installdir` (under `steamapps/common/`), `SizeOnDisk`, `LastUpdated`. Proton prefixes: `steamapps/compatdata/<appid>/`. Playtime (minutes) and last played: `userdata/<id>/config/localconfig.vdf` (`apps/<appid>/LastPlayed`, `Playtime`) when present. Cover art: `appcache/librarycache/` (including `<appid>/<hash>/` subdirs in newer Steam builds) when present. Skip tools (Proton versions, Steam Linux Runtime, Steamworks Shared). |
| **Heroic** (Epic, GOG, Amazon) | `~/.config/heroic`, `~/.var/app/com.heroicgameslauncher.hgl/config/heroic` | Installed-games JSON per store: Legendary (Epic) `legendaryConfig/legendary/installed.json`, GOG `gog_store/installed.json`, Nile (Amazon) `nile_config/nile/installed.json`: title, install path, size, platform (linux/windows). Wine/Proton prefix from per-game settings in `GamesConfig/<app>.json` when present. Cover art from `images-cache/` when present. Verify each path at build time against the installed Heroic version and keep the paths in one table in code. |
| **Faugus Launcher** | `~/.config/faugus-launcher/games.json`, `~/.var/app/io.github.Faugus.faugus-launcher/config/faugus-launcher/games.json` | `games.json` entries: title, launch target/install path, runner/Proton version, and Wine/Proton prefix (default `~/Faugus/<game>`). Cover art/icons from `icons/` in the Faugus config dir when present. Size is measured by walking the install directory when present. Verify exact `games.json` field names against the installed Faugus version at build time. |
| **ROM folders** | `rom_roots` | Walk each root; the first folder level names the system (table 3.4). Title and region from names like `Super Metroid (USA).sfc`. Multi-file sets count as one game: `.m3u` playlists, `.cue` + `.bin`, `.gdi`, `(Disc N)` siblings. Extracted disc/game folders also count as one game (e.g. PS3 JB folders containing `PS3_GAME/PARAM.SFO`, Xbox 360 XEX/GOD folders containing `default.xex`) without scanning internal files. Archives (`.zip`, `.7z`) count as the ROM they hold, by name. |
| **RetroArch** | `~/.config/retroarch/playlists/*.lpl`, `~/.var/app/org.libretro.RetroArch/config/retroarch/playlists/*.lpl` | JSON playlists: `items[].path`, `label`, `core_name`, `db_name`. Used to name ROMs and record the core; entries whose file is missing become `game_broken`. |
| **ES-DE** | `~/ES-DE/gamelists/<system>/gamelist.xml` (older: `~/.emulationstation/gamelists/`) | `game/path`, `name`, `playcount`, `lastplayed`. Used for names and play stats. |
| **Loose installs** | `loose_roots` | Each subfolder that contains an ELF executable, an `.AppImage`, or `start.sh` (GOG offline installers) is one game. Name from the folder. |

Matching across sources: a ROM listed in RetroArch and ES-DE and found in a ROM root is **one** game with merged details. A PC game from two stores is two installs of one title (`title_key`), shown together in the detail panel.

### 3.4 Systems

Folder names (case-insensitive, common aliases) decide the system; extensions are a fallback only where they are unambiguous.

| System | Folder names | Extensions (fallback) |
| --- | --- | --- |
| NES | `nes`, `famicom` | `.nes` |
| SNES | `snes`, `sfc`, `superfamicom` | `.sfc`, `.smc` |
| N64 | `n64`, `nintendo64` | `.z64`, `.n64`, `.v64` |
| Game Boy / Color | `gb`, `gbc` | `.gb`, `.gbc` |
| GBA | `gba` | `.gba` |
| Nintendo DS | `nds` | `.nds` |
| Nintendo 3DS | `3ds`, `n3ds` | `.3ds`, `.cia`, `.cci`, `.cxi` |
| GameCube / Wii | `gc`, `gamecube`, `wii` | `.rvz`, `.wbfs`, `.gcz`, `.ciso`, `.wia`, `.gcm` (`.iso` is folder-only) |
| Genesis / Mega Drive | `genesis`, `megadrive`, `md` | `.md`, `.gen`, `.smd` |
| PS1 | `psx`, `ps1` | (folder only: `.cue`/`.bin`/`.chd` are shared) |
| PS2 | `ps2` | (folder only: `.iso`/`.chd`/`.cso`/`.bin`/`.cue` are shared) |
| PS3 | `ps3` | `.pkg`, `PS3_GAME/PARAM.SFO` folder (`.iso` is folder-only) |
| PSP | `psp` | `.cso` |
| Xbox 360 | `xbox360`, `x360`, `360` | `default.xex` folder (`.iso` is folder-only) |
| Dreamcast | `dreamcast`, `dc` | `.gdi` |
| Arcade | `arcade`, `mame`, `fbneo` | (folder only) |

Anything else becomes `system = 'unknown'` and a `rom_unknown` problem. The table lives in `core` and is easy to extend.

### 3.5 Watching and scanning

- Full games scan at startup, on the shared schedule, and on Rescan now. Target: under 60 s for about 2,000 games and 20,000 ROM files.
- Live watching: launcher manifests and databases (`steamapps/`, Heroic `installed.json` files, Faugus `games.json`, playlists, gamelists) and ROM roots, debounced 5 s. Game install folders themselves are not watched file by file.
- Missing roots (unmounted external ROM/game drive, launcher not installed) behave like v1 drives: external drives default to `removable = true`, marked offline/unavailable via v1's UUID + `mountinfo` check, rows kept.

### 3.6 Catalog additions

```sql
CREATE TABLE games (
  id INTEGER PRIMARY KEY,
  source TEXT NOT NULL,          -- steam | heroic-epic | heroic-gog | heroic-amazon | faugus | rom | loose
  source_id TEXT NOT NULL,       -- appid, app name, faugus id/slug, or ROM/folder path
  title TEXT NOT NULL,
  title_key TEXT NOT NULL,       -- normalized, shared with v1's normalizer
  kind TEXT NOT NULL,            -- pc | emulated
  system TEXT,                   -- 'pc' or e.g. 'snes'
  region TEXT,
  platform TEXT,                 -- linux | windows (runs via Proton/Wine)
  runner TEXT,                   -- native, proton, wine, retroarch core name, ...
  install_path TEXT NOT NULL,    -- absolute folder or main ROM file
  prefix_path TEXT,              -- Proton/Wine prefix, if any
  size_bytes INTEGER,
  disk_id INTEGER REFERENCES drives(id),
  playtime_min INTEGER, last_played INTEGER,
  cover_path TEXT,               -- local launcher cache only
  last_seen TEXT NOT NULL,
  UNIQUE (source, source_id)
);
CREATE TABLE game_files (        -- ROM sets: every file that belongs to one game
  game_id INTEGER NOT NULL REFERENCES games(id), abs_path TEXT NOT NULL, size_bytes INTEGER,
  PRIMARY KEY (game_id, abs_path)
);
CREATE INDEX idx_games_title ON games(title_key);
CREATE INDEX idx_games_system ON games(system);
```

`drives` is reused for the gaming PC's disks (system/home SSD, games SSD, external ROM drive), detected the v1 way—except when `roles.games = true`, drive detection also includes the filesystem backing `games.users` home folders (including Fedora Btrfs `/home` subvolumes) and any mount holding a Steam library, `rom_roots`, or `loose_roots`, so `disk_id` is populated for games installed under `/home`. `~/` in `loose_roots` and Faugus prefixes expands against each user in `games.users`. `GET /games/covers/{id}` serves the file at `cover_path` read-only (or caches a resized copy in `<data_dir>/covers/`).

### 3.7 Games checks (added to `problems`)

| Kind | Rule |
| --- | --- |
| `game_duplicate` | Same `title_key` installed from two PC sources, or the same ROM title + system + region in two places. Different regions are not duplicates. |
| `game_broken` | A launcher, playlist or gamelist entry whose install folder or file is missing. |
| `orphan_prefix` | Steam `compatdata/<appid>` or unused Faugus prefix in `~/Faugus/` with no matching installed game, with its size. |
| `rom_unknown` | ROM whose system can't be determined. |

`game_big_unplayed` (installs over 20 GB never played or not played in a year) is report-only, off by default, and toggled via a query flag on `GET /reports/games-inventory` (e.g. `?big_unplayed=true`).

In `problems`, games rows use `title_id = "g-" + title_key` (or `NULL` for `orphan_prefix` and `rom_unknown`), and `fingerprint = blake3(kind + title_id + sorted subject)` where the subject is `source:source_id` or the offending `install_path`/`prefix_path`.

### 3.8 API additions

| Method and path | Purpose |
| --- | --- |
| `GET /games?q=&source=&system=&kind=&problems=&initial=&sort=&page=` | Games list for the grid, shelves and table views. `sort`: `title`, `size`, `last_played`. |
| `GET /games/{id}` | Detail: every install of that title, full paths, prefix, files of a ROM set, size, runner, playtime, problems. |
| `GET /games/shelves` | Counts and total size per source and per system. |
| `GET /games/storage` | Per disk: used/total and bytes by source. |
| `GET /games/covers/{id}` | Cached cover image, if a launcher had one. |
| `GET /reports/games-inventory?format=csv\|html&big_unplayed=false` | Full games inventory report (optionally includes installs > 20 GB unplayed/stale). |

Existing `/problems`, `/activity`, `/scan`, `/settings`, `/drives` work unchanged on the gaming PC.

## 4. Desktop app changes (`mediaorg`)

### 4.1 Machines

- `app.toml` changes from one `server`/`token` to a list; the old fields migrate automatically to the first entry:

```toml
[[machine]]
name = "plexbox"
server = "http://plexbox.local:8740"
token = "…"

[[machine]]
name = "gamerig"
server = "http://gamerig.local:8740"
token = "…"
```

- Settings > **Machines**: add, rename, remove, test connection, show capabilities and last contact.
- Each machine has its own client. Media screens use the machine with `media`; Games uses the one with `games`. The sidebar shows only screens some connected machine supports.
- **Overview** shows one card per machine (status, last scan, counts) and the gaming PC's disks next to the media drives.
- **Problems** and **Activity** merge both machines, with a machine label and filter. **Dismiss** routes to the originating machine; **Export** exports per machine or merges client-side.
- If a machine is off, its screens show the last loaded data with "gamerig offline since …".

### 4.2 Games screen

One screen with three views, chosen by tabs at the top (the three concepts): **Library**, **Shelves**, **Storage**. The selected view is remembered.

- **Library view (concept A, default).** Chips: All, PC, Emulated, each source, Has problems; system dropdown; A–Z bar. Cover grid (launcher art, else a coloured tile with initials) with title, source badge, and system or runner plus size.
- **Shelves view (concept B).** Left list of shelves with counts: PC sources, then each emulated system. Main area: one row of tiles per shelf with total size and "See all" (jumps to Library view filtered).
- **Storage view (concept C).** A bar per gaming-PC disk split by source, search, and a sortable table: Game, Source, Type, Size, Location (full path), Last played. A "Needs attention" panel lists leftover Proton prefixes with total size, installed-twice games, broken entries and unknown ROMs.
- **Detail panel (all views).** Title, kind, system, and a card per install: source badge, full absolute path, size, runner/platform, prefix path, playtime, last played; for ROM sets, every file. **Copy full path** and **Open folder**, with the same rules and path mapping as v1 Library.

## 5. Packaging and install

- Same `media-organizer` RPM on both machines; `packaging/build-rpm.sh` unchanged apart from new files. Build and install it as in [BUILD_SPEC.md, "Building and installing the RPM"](BUILD_SPEC.md#building-and-installing-the-rpm), then on the gaming PC:

  ```bash
  sudo dnf install ./media-organizer-*.rpm
  sudo tee -a /etc/mediaorg/config.toml >/dev/null <<'EOF'

  [roles]
  media = false
  games = true
  EOF
  # read access for the service (example for user "jason"; repeat per launcher folder and ROM root)
  sudo setfacl -m u:mediaorg:x /home/jason /home/jason/.local /home/jason/.local/share
  sudo setfacl -R -m u:mediaorg:rX /home/jason/.local/share/Steam/steamapps /mnt/roms
  sudo find /mnt/roms -type d -exec setfacl -d -m u:mediaorg:rX {} +
  sudo systemctl enable --now mediaorgd
  ```

  Phase 9 adds an RPM-friendly helper (`mediaorg-setup --role games`) so these ACL steps are one command.
- `install.sh` and the new `mediaorg-setup` helper (shipped in the RPM) gain `--role media|games|both` and `--lan`, writing `[roles]` to `/etc/mediaorg/config.toml` (default `media`, so v1 behaviour is unchanged; `--lan` sets `listen = "0.0.0.0:8740"` so both Fedora machines can reach each other).
- With `--role games`, it grants read-only access for the `mediaorg` user (asking first):
  - `setfacl -m u:mediaorg:x` on each home folder in `games.users` and on the parent folders down to each launcher folder (and `/run/media/<user>` if an external drive is automounted there, though `/etc/fstab` with `nofail` is preferred);
  - `setfacl -R -m u:mediaorg:rX` plus default ACLs on the launcher data folders (Steam `steamapps` and `userdata/*/config`, Heroic config, Faugus config and `~/Faugus`, RetroArch playlists, ES-DE gamelists) and on every Steam library folder, ROM root and loose root. (If any drive is ever NTFS/exFAT, `setfacl` does not apply and it must be mounted with read permissions for other users.)
- The systemd unit already has `ProtectHome=read-only` and `ProtectSystem=strict`, which allows reading home folders and still blocks every write outside `/var/lib/mediaorg`. Keep it.
- SELinux: home folders are `user_home_t`; a service in `/usr/bin` from the RPM runs unconfined, so ACLs are enough. Note this in FEDORA_SETUP.md and verify on the gaming PC.
- FEDORA_SETUP.md gets a "Gaming PC" section: install the RPM, run `install.sh --role games`, open port 8740 to the LAN, add the machine in the app.

## 6. Build phases (continuing v1's numbering)

6. **Roles and multi-machine app.** `[roles]`, `capabilities` in `/status`, `Scanner` trait, `app.toml` machine list with migration, Settings > Machines, Overview card per machine, merged Problems/Activity. *Done when:* the app shows plexbox and a second test service side by side, and v1 behaviour is unchanged for a media-only machine.
7. **Games scanner.** Steam, Heroic, Faugus, ROM roots (incl. PS2/PS3/Xbox 360/3DS/GameCube), RetroArch, ES-DE, loose installs; games tables; checks; games API; watcher. *Done when:* on the gaming PC, `curl /games?q=` finds any installed game or ROM with its full path, and counts match each launcher's own library.
8. **Games screen.** Library, Shelves and Storage views, detail panel, covers, games problems and inventory report. *Done when:* the owner finds any game, native or emulated, and its exact location from the app, and the Storage view's totals match `du` within 2%.
9. **Packaging and docs.** `--role`, `mediaorg-setup` helper in the RPM for roles and ACLs (home folders included), FEDORA_SETUP.md "Gaming PC" section, RPM rebuilt. *Done when:* a fresh install on the gaming PC works by following the docs alone.

## 7. Testing

- **Fixtures** for each source in `crates/core/tests/fixtures/games/`: sample `libraryfolders.vdf`, `appmanifest_*.acf`, `localconfig.vdf`, Heroic `installed.json` files, Faugus `games.json`, `.lpl` playlists, `gamelist.xml`, and a fake ROM tree with multi-disc sets, PS3/Xbox 360 game folders, 3DS/GameCube ROMs, archives, regions and unknown folders.
- **Unit:** VDF/ACF parsing, ROM name and region parsing, system detection, multi-file and game-folder grouping, cross-source merge, each games check.
- **Integration:** run the service with `roles.games` over a temp home folder built from the fixtures; assert API output; remove a ROM root between scans and confirm rows remain.
- **Read-only guarantee:** after a scan, every fixture file's content, name and mtime is unchanged.
- **Manual:** compare counts with Steam, Heroic and Faugus on the real gaming PC.

## 8. Resolved & open details

- **Launchers:** Steam, Heroic, and Faugus Launcher (confirmed; Lutris not used).
- **ROMs & emulators:** PS2, PS3, Xbox 360 (`.iso` / folders), 3DS, and GameCube via standalone emulators on a separate ext4 external drive.
- **Scale:** ~25 games installed at once, cycling regularly.
- **Machines:** two separate Fedora machines (one Plex, one gaming).
- **Still to confirm at build time:** the gaming PC's hostname (for the default machine name) and the exact `games.json` schema on the installed Faugus version.
