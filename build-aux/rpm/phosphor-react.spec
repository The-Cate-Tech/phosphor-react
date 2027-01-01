# SPDX-License-Identifier: GPL-3.0-or-later
# RPM spec for Phosphor React (Rocky/RHEL 10+). The primary package.
#
# Builds offline from the vendored source tarball (all crates inside):
#
#   bash build-aux/make-tarballs.sh
#   sudo dnf builddep build-aux/rpm/phosphor-react.spec
#   rpmbuild -ba --define "_sourcedir $PWD/dist" build-aux/rpm/phosphor-react.spec

# The release profile strips the binary (Cargo.toml), so there is no
# separate debuginfo to package.
%global debug_package %{nil}
# The package doesn't say which computer built it.
%global _buildhost localhost
%global app_id io.github.the_cate_tech.PhosphorReact

Name:           phosphor-react
Version:        0.1.2
Release:        1%{?dist}
Summary:        Hop-on split-screen recorder for demo and reaction videos
License:        GPL-3.0-or-later AND MIT AND Apache-2.0 AND Unicode-3.0
URL:            https://github.com/The-Cate-Tech/phosphor-react
Source0:        %{name}-%{version}-src-vendored.tar.gz

ExclusiveArch:  x86_64
BuildRequires:  cargo >= 1.92
BuildRequires:  rust >= 1.92
BuildRequires:  gcc
BuildRequires:  pkgconfig(gtk4) >= 4.14
BuildRequires:  pkgconfig(libadwaita-1) >= 1.5
BuildRequires:  pkgconfig(gstreamer-1.0)
BuildRequires:  pkgconfig(gstreamer-app-1.0)
BuildRequires:  pkgconfig(gstreamer-video-1.0)
BuildRequires:  desktop-file-utils
Requires:       gtk4 >= 4.14
Requires:       libadwaita >= 1.5
# GTK 4 stops at start without libGLESv2.so.2, but doesn't ask for it.
Requires:       libglvnd-gles
Requires:       gstreamer1-plugins-base
Requires:       gstreamer1-plugins-good
Requires:       gstreamer1-plugins-bad-free
Requires:       pipewire-gstreamer
Requires:       xdg-desktop-portal
Recommends:     phosphor-mic
# Sets up NVIDIA's driver; Recording hardware points to it. Only suggested:
# it asks at login, and that is for the person to choose.
Suggests:       phosphor-drivers
# Codecs are the user's choice and never pulled in (docs/DECISIONS.md #6).
Suggests:       gstreamer1-plugins-ugly
Suggests:       gstreamer1-svt-av1
Suggests:       gstreamer1-plugin-libav

%description
Phosphor React records your camera or capture card and your screen side by
side, ready to edit or post. Four fixed 1080p layouts that switch while you
record, anamorphic desqueeze, a cleaned-up mic from Phosphor Mic when it's
running, and a test button that plays your take straight back. It uses the
H.264 and AV1 encoders already on the system and bundles none. No telemetry
and no network code.

%prep
%autosetup -n %{name}-%{version}-src

%build
cargo build --release --locked --offline

%check
cargo test --release --locked --offline

%install
install -Dm755 target/release/phosphor-react %{buildroot}%{_bindir}/phosphor-react
install -Dm644 data/%{app_id}.desktop %{buildroot}%{_datadir}/applications/%{app_id}.desktop
install -Dm644 data/%{app_id}.metainfo.xml %{buildroot}%{_metainfodir}/%{app_id}.metainfo.xml
mkdir -p %{buildroot}%{_datadir}/icons
cp -r data/icons/hicolor %{buildroot}%{_datadir}/icons/
desktop-file-validate %{buildroot}%{_datadir}/applications/%{app_id}.desktop

%files
%license LICENSE LICENSING.md TRADEMARKS.md
%doc README.md CHANGELOG.md docs/
%{_bindir}/phosphor-react
%{_datadir}/applications/%{app_id}.desktop
%{_metainfodir}/%{app_id}.metainfo.xml
%{_datadir}/icons/hicolor/*/apps/%{app_id}.*

%changelog
* Fri Jan 01 2027 Dennis Walter Godowsky <328848235+The-Cate-Tech@users.noreply.github.com> - 0.1.2-1
- Record works on a PC with no H.264 or AV1 encoder (VP8)
- Recording hardware: finds the graphics cards and says what would help
- Screen capture made sturdier and much lighter on the processor

* Sun Dec 27 2026 Dennis Walter Godowsky <328848235+The-Cate-Tech@users.noreply.github.com> - 0.1.1-1
- The picture keeps recording when the sound fails
- The clipping warning watches the mic only, not music
- A new lens can't silently replace another one with the same name
- Recording stops by itself before the disk is full

* Tue Dec 22 2026 Dennis Walter Godowsky <328848235+The-Cate-Tech@users.noreply.github.com> - 0.1.0-1
- First release.
