#!/usr/bin/env bash
# Build a Fedora RPM package for Media Organizer.
#
#   packaging/build-rpm.sh              # builds release binaries, then RPM
#   packaging/build-rpm.sh --no-build   # packages existing target/release/* binaries
#
# Requires: rpm-build (sudo dnf install rpm-build)

set -euo pipefail

BUILD=1
for arg in "$@"; do
    case "$arg" in
        --no-build) BUILD=0 ;;
        -h | --help)
            sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "unknown option: $arg (try --help)" >&2
            exit 2
            ;;
    esac
done

command -v rpmbuild >/dev/null || {
    echo "error: rpmbuild not found; run: sudo dnf install rpm-build" >&2
    exit 1
}

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' "$REPO/Cargo.toml" | head -n1)"
NAME="game-organizer"
TOPDIR="$REPO/target/rpmbuild"
STAGE="$TOPDIR/STAGE/$NAME-$VERSION"

if [ "$BUILD" -eq 1 ]; then
    (cd "$REPO" && cargo build --release)
fi

for bin in gameorgd gameorg; do
    if [ ! -x "$REPO/target/release/$bin" ]; then
        echo "error: $REPO/target/release/$bin not found; run without --no-build" >&2
        exit 1
    fi
done

rm -rf "$TOPDIR"
mkdir -p "$TOPDIR"/{BUILD,RPMS,SOURCES,SPECS,SRPMS} "$STAGE/bin" "$STAGE/packaging" "$REPO/target/rpm"

cp "$REPO/target/release/gameorgd" "$STAGE/bin/gameorgd"
cp "$REPO/target/release/gameorg" "$STAGE/bin/gameorg"
cp "$REPO/packaging/gameorgd.service" \
   "$REPO/packaging/game-organizer.desktop" \
   "$REPO/packaging/game-organizer.svg" \
   "$REPO/packaging/gameorg-setup" \
   "$STAGE/packaging/"
chmod +x "$STAGE/packaging/gameorg-setup"

tar -C "$TOPDIR/STAGE" -czf "$TOPDIR/SOURCES/$NAME-$VERSION.tar.gz" "$NAME-$VERSION"
cp "$REPO/packaging/game-organizer.spec" "$TOPDIR/SPECS/"

rpmbuild -bb \
    --define "_topdir $TOPDIR" \
    --define "_tmppath ${TMPDIR:-/tmp}" \
    --define "_version $VERSION" \
    "$TOPDIR/SPECS/game-organizer.spec"

find "$TOPDIR/RPMS" -name '*.rpm' -exec cp {} "$REPO/target/rpm/" \;
echo
echo "RPM built:"
ls -lh "$REPO/target/rpm/"*.rpm
