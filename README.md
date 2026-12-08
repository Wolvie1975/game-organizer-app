# Game Organizer

Shows where every installed Linux PC game and emulated ROM lives on your Fedora
gaming PC or Steam Deck (Fedora/Bazzite), what fills each disk, and what needs
attention: duplicate installs, broken entries, leftover Proton/Wine prefixes,
and unknown ROMs.

**View and report only:** it never launches, installs, moves, renames, or
deletes games. The service runs with read-only access to your launcher folders
and ROM drives, and systemd enforces it.

- `gameorgd`: background service on port `8741` (`/etc/gameorg/config.toml`,
  `/var/lib/gameorg/`). Scans Steam (native & Flatpak), Heroic (Epic, GOG,
  Amazon), Faugus Launcher, RetroArch playlists, ES-DE gamelists, ROM folders,
  and loose installs.
- `gameorg`: desktop app (iced).

## Install from RPM (Fedora)

```bash
sudo dnf install ./game-organizer-0.1.1-1.fc45.x86_64.rpm
sudo gameorg-setup --lan --rom-root /mnt/roms
```

Open port `8741` on your home network if connecting from another PC:

```bash
sudo firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address=192.168.1.0/24 port port=8741 protocol=tcp accept'
sudo firewall-cmd --reload
```

Then open **Game Organizer** from the app grid (`gameorg`), enter
`http://localhost:8741` and the token printed by `gameorg-setup` (in
`/etc/gameorg/config.toml`).

## Build from source

```bash
cargo test --workspace --offline
cargo build --release --offline
packaging/build-rpm.sh --no-build
```
