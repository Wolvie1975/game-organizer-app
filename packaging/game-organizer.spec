%global debug_package %{nil}

Name:           game-organizer
Version:        %{?_version}%{!?_version:0.1.0}
Release:        1%{?dist}
Summary:        Catalog Linux PC games and emulated ROMs (read-only)

License:        MIT
URL:            https://github.com/Wolvie1975/Game-Organizer-App
Source0:        %{name}-%{version}.tar.gz

Requires:       acl
Requires:       glib2
Requires:       openssl
Requires(pre):  shadow-utils
Requires(post): systemd
Requires(preun): systemd
Requires(postun): systemd

%description
Game Organizer catalogs installed Linux PC games (Steam, Heroic, Faugus,
loose installs) and emulated ROMs (RetroArch, ES-DE, ROM folders) read-only,
tracks disk usage, and flags duplicates, broken entries, leftover Proton/Wine
prefixes, and unknown ROMs. Includes gameorgd and the gameorg desktop app.

%prep
%setup -q

%build
# Prebuilt release binaries are staged by packaging/build-rpm.sh.

%install
install -D -m 0755 bin/gameorgd %{buildroot}%{_bindir}/gameorgd
install -D -m 0755 bin/gameorg  %{buildroot}%{_bindir}/gameorg
install -D -m 0755 packaging/gameorg-setup %{buildroot}%{_bindir}/gameorg-setup

sed 's|ExecStart=/usr/local/bin/gameorgd|ExecStart=%{_bindir}/gameorgd|' \
    packaging/gameorgd.service > gameorgd.service.rpm
install -D -m 0644 gameorgd.service.rpm %{buildroot}%{_unitdir}/gameorgd.service

install -D -m 0644 /dev/stdin %{buildroot}%{_sysctldir}/90-gameorg.conf <<'EOF'
fs.inotify.max_user_watches = 524288
EOF

install -D -m 0644 /dev/stdin %{buildroot}%{_sysusersdir}/gameorg.conf <<'EOF'
u gameorg - "Game Organizer service" /var/lib/gameorg /usr/sbin/nologin
EOF

sed 's|@BINDIR@|%{_bindir}|g' packaging/game-organizer.desktop > game-organizer.desktop.rpm
install -D -m 0644 game-organizer.desktop.rpm \
    %{buildroot}%{_datadir}/applications/game-organizer.desktop
install -D -m 0644 packaging/game-organizer.svg \
    %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/game-organizer.svg

install -d -m 0755 %{buildroot}%{_sysconfdir}/gameorg
install -d -m 0750 %{buildroot}%{_sharedstatedir}/gameorg
install -d -m 0750 %{buildroot}%{_sharedstatedir}/gameorg/reports

%pre
getent group gameorg >/dev/null || groupadd -r gameorg
getent passwd gameorg >/dev/null || \
    useradd -r -g gameorg -d %{_sharedstatedir}/gameorg -s /usr/sbin/nologin \
    -c "Game Organizer service" gameorg
exit 0

%post
if [ ! -f %{_sysconfdir}/gameorg/config.toml ]; then
    if command -v openssl >/dev/null 2>&1; then
        TOKEN="$(openssl rand -hex 32)"
    else
        TOKEN="$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')"
    fi
    umask 027
    cat >%{_sysconfdir}/gameorg/config.toml <<EOF
# Game Organizer service bootstrap config (written by RPM install).
# Restart the service after a change:
#   sudo systemctl restart gameorgd

[api]
listen = "127.0.0.1:8741"
token  = "$TOKEN"

[roles]
media = false
games = true
EOF
    umask 022
    chown root:gameorg %{_sysconfdir}/gameorg/config.toml
    chmod 0640 %{_sysconfdir}/gameorg/config.toml
fi
sysctl -q -p %{_sysctldir}/90-gameorg.conf >/dev/null 2>&1 || :
%systemd_post gameorgd.service

%preun
%systemd_preun gameorgd.service

%postun
%systemd_postun_with_restart gameorgd.service

%files
%{_bindir}/gameorgd
%{_bindir}/gameorg
%{_bindir}/gameorg-setup
%{_unitdir}/gameorgd.service
%{_sysctldir}/90-gameorg.conf
%{_sysusersdir}/gameorg.conf
%{_datadir}/applications/game-organizer.desktop
%{_datadir}/icons/hicolor/scalable/apps/game-organizer.svg
%dir %attr(0755,root,root) %{_sysconfdir}/gameorg
%dir %attr(0750,gameorg,gameorg) %{_sharedstatedir}/gameorg
%dir %attr(0750,gameorg,gameorg) %{_sharedstatedir}/gameorg/reports

%changelog
* Tue Dec 08 2026 Game Organizer <noreply@example.com> - 0.1.1-1
- Add scan cancellation (POST /scan/stop and Stop scan UI buttons)
- Allow multiple Btrfs subvolume mounts to share a filesystem UUID

* Mon Dec 07 2026 Game Organizer <noreply@example.com> - 0.1.0-1
- Initial standalone Game Organizer RPM package (gameorgd, gameorg, gameorg-setup)
