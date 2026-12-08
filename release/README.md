# Game Organizer v0.1.1 — Fedora RPM Release

This directory contains the built Fedora RPM package for **Game Organizer** (`game-organizer-0.1.1-1.fc45.x86_64.rpm`) and its SHA-256 checksum (`SHA256SUMS`).

## What's Included in the RPM

- `gameorgd` — Background systemd service (`gameorgd.service`) listening on port `8741` (read-only access to game launcher directories and ROM roots).
- `gameorg` — Desktop GUI application (`iced`), registered in the desktop app grid as **Game Organizer**.
- `gameorg-setup` — Interactive helper script to configure LAN access, service roles, and read-only POSIX ACLs for launcher folders and ROM directories.
- Configuration & state directories:
  - `/etc/gameorg/config.toml` (generated on first install with a random API token)
  - `/var/lib/gameorg/` (service state and reports)

## 1. Verify the Package (Optional)

```bash
sha256sum -c SHA256SUMS
```

## 2. Install the RPM

```bash
sudo dnf install ./game-organizer-0.1.1-1.fc45.x86_64.rpm
```

On first install, the package creates the `gameorg` system user, generates `/etc/gameorg/config.toml` with a random API token, and configures `gameorgd.service`.

## 3. Configure Permissions & Service

Run `gameorg-setup` to grant read-only ACLs to your user's game launcher directories (and any ROM directories):

```bash
sudo gameorg-setup
```

Common options:

- **Allow LAN connections** (listen on `0.0.0.0:8741` instead of `127.0.0.1:8741`):
  ```bash
  sudo gameorg-setup --lan
  ```
- **Include custom ROM root folders** (repeatable):
  ```bash
  sudo gameorg-setup --lan --rom-root /mnt/roms
  ```
- **Specify a user** (if running for another account's home directory, repeatable):
  ```bash
  sudo gameorg-setup --user yourusername
  ```

`gameorg-setup` prints the API token from `/etc/gameorg/config.toml` at the end.

## 4. Open Firewall Port (Optional, for LAN Access)

If you enabled `--lan` and want to connect from another machine on your local network (adjust the subnet if needed):

```bash
sudo firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address=192.168.1.0/24 port port=8741 protocol=tcp accept'
sudo firewall-cmd --reload
```

## 5. Verify the Service & Launch the App

Check that `gameorgd` is running:

```bash
sudo systemctl status gameorgd
```

If it is not started yet:

```bash
sudo systemctl enable --now gameorgd
```

Then open **Game Organizer** from your application launcher (or run `gameorg` in a terminal), and enter:
- **Server URL:** `http://localhost:8741` (or `http://<server-ip>:8741` over LAN)
- **Token:** the token printed by `gameorg-setup` (also stored in `/etc/gameorg/config.toml`)

## Upgrade, Reinstall, or Uninstall

- **Upgrade** to a newer RPM and restart the service:
  ```bash
  sudo dnf upgrade ./game-organizer-*.rpm
  sudo systemctl restart gameorgd
  ```
- **Reinstall** the same version RPM and restart the service:
  ```bash
  sudo dnf reinstall ./game-organizer-0.1.1-1.fc45.x86_64.rpm
  sudo systemctl restart gameorgd
  ```
- **Uninstall:**
  ```bash
  sudo dnf remove game-organizer
  ```
