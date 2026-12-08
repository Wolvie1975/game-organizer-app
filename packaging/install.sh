#!/usr/bin/env bash
# Install or update Media Organizer on the Fedora server. Safe to re-run
# (after an update, or after adding a drive).
#
#   cargo build --release            # as your normal user, first
#   sudo packaging/install.sh        # add --lan if the app will run on another PC
#
# Options:
#   --role media|games|both   service role(s) to enable (default: media)
#   --lan                     listen on all interfaces (0.0.0.0:8740) instead of localhost
#   --yes                     grant read access without asking
#   --no-app                  install only the service (skip the desktop app)

set -euo pipefail

ROLE="media"
LAN=0
YES=0
APP=1
while [ "$#" -gt 0 ]; do
    case "$1" in
        --role) ROLE="${2:-}"; shift 2 ;;
        --lan) LAN=1; shift ;;
        --yes | -y) YES=1; shift ;;
        --no-app) APP=0; shift ;;
        -h | --help)
            sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "unknown option: $arg (try --help)" >&2
            exit 2
            ;;
    esac
done

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SVC_USER=mediaorg
ETC=/etc/mediaorg
CONFIG=$ETC/config.toml
DATA=/var/lib/mediaorg
PORT=8740

say() { printf '\033[1m==> %s\033[0m\n' "$*"; }
warn() { printf '\033[33mwarning:\033[0m %s\n' "$*" >&2; }
die() {
    printf '\033[31merror:\033[0m %s\n' "$*" >&2
    exit 1
}

[ "$(id -u)" -eq 0 ] || die "run with sudo: sudo $0 $*"
for bin in mediaorgd mediaorg; do
    if [ ! -x "$REPO/target/release/$bin" ]; then
        [ "$bin" = mediaorg ] && [ "$APP" -eq 0 ] && continue
        die "target/release/$bin not found; run 'cargo build --release' as your user first"
    fi
done
command -v setfacl >/dev/null || die "setfacl not found: sudo dnf install acl"

# ----- 1. service user -----
if id "$SVC_USER" >/dev/null 2>&1; then
    say "User $SVC_USER exists"
else
    say "Creating system user $SVC_USER"
    useradd --system --user-group --no-create-home --home-dir "$DATA" \
        --shell /usr/sbin/nologin "$SVC_USER"
fi

# ----- 2. folders -----
say "Creating $ETC and $DATA"
install -d -m 0755 "$ETC"
install -d -m 0750 -o "$SVC_USER" -g "$SVC_USER" "$DATA" "$DATA/posters" "$DATA/reports"

# ----- 3. bootstrap config and token -----
if [ -f "$CONFIG" ]; then
    say "Keeping existing $CONFIG"
    if [ "$LAN" -eq 1 ] && ! grep -q "^listen *= *\"0.0.0.0:" "$CONFIG"; then
        sed -i "s/^listen *=.*/listen = \"0.0.0.0:$PORT\"/" "$CONFIG"
        say "Switched the API to listen on the LAN"
    fi
else
    say "Writing $CONFIG with a new token"
    if command -v openssl >/dev/null; then
        TOKEN="$(openssl rand -hex 32)"
    else
        TOKEN="$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')"
    fi
    LISTEN="127.0.0.1:$PORT"
    [ "$LAN" -eq 1 ] && LISTEN="0.0.0.0:$PORT"
    umask 027
    cat >"$CONFIG" <<EOF
# Media Organizer service bootstrap config (written by install.sh).
# The service only reads this file. Restart it after a change:
#   sudo systemctl restart mediaorgd

[api]
listen = "$LISTEN"          # "0.0.0.0:$PORT" lets the app on another PC connect
token  = "$TOKEN"
# data_dir = "$DATA"
EOF
    umask 022
fi
chown root:"$SVC_USER" "$CONFIG"
install -m 0755 "$REPO/packaging/mediaorg-setup" /usr/local/bin/mediaorg-setup
SETUP_ARGS=(--role "$ROLE")
[ "$LAN" -eq 1 ] && SETUP_ARGS+=(--lan)
[ "$YES" -eq 1 ] && SETUP_ARGS+=(--yes)
if [ "$ROLE" != "media" ]; then
    /usr/local/bin/mediaorg-setup "${SETUP_ARGS[@]}"
fi
chmod 0640 "$CONFIG"
TOKEN="$(sed -n 's/^token *= *"\([^"]*\)".*/\1/p' "$CONFIG" | head -n1)"
[ -n "$TOKEN" ] || die "no token found in $CONFIG"

# ----- 4. inotify limit (one watch per folder) -----
say "Raising the inotify watch limit"
echo "fs.inotify.max_user_watches = 524288" >/etc/sysctl.d/90-mediaorg.conf
sysctl -q -p /etc/sysctl.d/90-mediaorg.conf || warn "could not apply the sysctl now; it applies at next boot"

# ----- 5. read access to the drives -----
# Candidates: drives already in the service settings, plus data mounts.
candidates() {
    if [ -f "$DATA/settings.toml" ]; then
        sed -n 's/^root *= *"\([^"]*\)".*/\1/p' "$DATA/settings.toml"
    fi
    findmnt -rn -o TARGET,FSTYPE 2>/dev/null | while read -r target fstype; do
        target="$(printf '%b' "$target")" # findmnt escapes spaces as \x20
        case "$fstype" in
            ext4 | ext3 | xfs | btrfs | f2fs | ntfs | ntfs3 | fuseblk | exfat | vfat) ;;
            *) continue ;;
        esac
        case "$target" in
            /mnt/* | /media/* | /run/media/* | /srv/* | /data | /data/* | /storage*) echo "$target" ;;
        esac
    done
}

grant() {
    local root="$1" p
    echo "    granting read access on $root (this can take a minute on a big drive)"
    if ! setfacl -R -m "u:$SVC_USER:rX" "$root" 2>/dev/null; then
        warn "$root does not support ACLs (NTFS/exFAT?). Mount it with options that let other users read it, e.g. umask=022."
        return
    fi
    # Default ACLs on every folder, so files added later are readable too.
    find "$root" -type d -exec setfacl -d -m "u:$SVC_USER:rX" {} + 2>/dev/null || true
    # Let the service pass through parent folders such as /run/media/<user>.
    p="$(dirname "$root")"
    while [ "$p" != "/" ]; do
        runuser -u "$SVC_USER" -- test -x "$p" || setfacl -m "u:$SVC_USER:x" "$p"
        p="$(dirname "$p")"
    done
}

say "Drive access (read-only)"
mapfile -t ROOTS < <(candidates | awk 'NF && !seen[$0]++')
if [ "${#ROOTS[@]}" -eq 0 ]; then
    warn "no data drives found under /mnt, /media, /run/media or /srv; mount them and re-run"
fi
for root in "${ROOTS[@]}"; do
    [ -d "$root" ] || continue
    if runuser -u "$SVC_USER" -- test -r "$root" -a -x "$root" &&
        getfacl -p "$root" 2>/dev/null | grep -q "^default:user:$SVC_USER:"; then
        echo "    $root: already readable"
        continue
    fi
    answer=y
    if [ "$YES" -eq 0 ]; then
        read -r -p "    Let the service read $root? [y/N] " answer </dev/tty || answer=n
    fi
    case "$answer" in
        y | Y | yes) grant "$root" ;;
        *) echo "    skipped $root" ;;
    esac
done

# ----- 6. service -----
say "Installing mediaorgd and the systemd unit"
install -m 0755 "$REPO/target/release/mediaorgd" /usr/local/bin/mediaorgd
install -m 0644 "$REPO/packaging/mediaorgd.service" /etc/systemd/system/mediaorgd.service
command -v restorecon >/dev/null && restorecon -F /usr/local/bin/mediaorgd /etc/systemd/system/mediaorgd.service
systemctl daemon-reload
systemctl enable --quiet mediaorgd
systemctl restart mediaorgd
sleep 2
if systemctl is-active --quiet mediaorgd; then
    say "mediaorgd is running"
else
    warn "mediaorgd did not start; see: journalctl -u mediaorgd -n 50"
fi

# ----- 7. desktop app for the invoking user -----
DESK_USER="${SUDO_USER:-}"
if [ "$APP" -eq 1 ] && [ -n "$DESK_USER" ] && [ "$DESK_USER" != root ]; then
    HOME_DIR="$(getent passwd "$DESK_USER" | cut -d: -f6)"
    GROUP="$(id -gn "$DESK_USER")"
    BIN="$HOME_DIR/.local/bin"
    say "Installing the app for $DESK_USER"
    # Create missing folders only; existing ones keep their owner and mode.
    user_dir() { for d in "$@"; do [ -d "$d" ] || install -d -o "$DESK_USER" -g "$GROUP" "$d"; done; }
    user_dir "$HOME_DIR/.local" "$HOME_DIR/.local/share" "$BIN" \
        "$HOME_DIR/.local/share/applications" "$HOME_DIR/.local/share/icons" \
        "$HOME_DIR/.local/share/icons/hicolor" "$HOME_DIR/.local/share/icons/hicolor/scalable" \
        "$HOME_DIR/.local/share/icons/hicolor/scalable/apps"
    install -m 0755 -o "$DESK_USER" -g "$GROUP" "$REPO/target/release/mediaorg" "$BIN/mediaorg"
    install -m 0644 -o "$DESK_USER" -g "$GROUP" "$REPO/packaging/media-organizer.svg" \
        "$HOME_DIR/.local/share/icons/hicolor/scalable/apps/media-organizer.svg"
    DESKTOP="$HOME_DIR/.local/share/applications/media-organizer.desktop"
    sed "s|@BINDIR@|$BIN|g" "$REPO/packaging/media-organizer.desktop" >"$DESKTOP"
    chown "$DESK_USER:$GROUP" "$DESKTOP"
    chmod 0644 "$DESKTOP"
    runuser -u "$DESK_USER" -- update-desktop-database -q "$HOME_DIR/.local/share/applications" 2>/dev/null || true

    # Connect the app on this machine without asking for the token.
    APP_CFG="$HOME_DIR/.config/mediaorg/app.toml"
    if [ ! -f "$APP_CFG" ]; then
        user_dir "$HOME_DIR/.config" "$HOME_DIR/.config/mediaorg"
        printf 'server = "http://localhost:%s"\ntoken = "%s"\ntheme = "dark"\n' "$PORT" "$TOKEN" >"$APP_CFG"
        chown "$DESK_USER:$GROUP" "$APP_CFG"
        chmod 0600 "$APP_CFG"
        echo "    connected the app to this service ($APP_CFG)"
    fi
elif [ "$APP" -eq 1 ]; then
    warn "run with sudo from your own account to install the desktop app (SUDO_USER is not set)"
fi

# ----- done -----
echo
say "Done"
echo "  Service:  systemctl status mediaorgd   ·   logs: journalctl -u mediaorgd -f"
echo "  App:      open \"Media Organizer\" from the app grid"
echo "  Token:    $TOKEN"
if grep -q '^listen *= *"0.0.0.0:' "$CONFIG"; then
    IP="$(hostname -I 2>/dev/null | awk '{print $1}')"
    echo "  From another PC: http://${IP:-<server-ip>}:$PORT with the token above."
    echo "  Open the port to your home network only, e.g.:"
    echo "    sudo firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address=192.168.1.0/24 port port=$PORT protocol=tcp accept'"
    echo "    sudo firewall-cmd --reload"
fi
echo "  After adding a drive: re-run this script so the service can read it."
