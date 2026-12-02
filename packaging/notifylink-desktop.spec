%global debug_package %{nil}

Name:           notifylink-desktop
Version:        0.1.0
Release:        1%{?dist}
Summary:        Receive encrypted Android notifications in the system tray
License:        LicenseRef-Unspecified
Source0:        %{name}-%{version}.tar.gz
Source1:        io.notifylink.Desktop.desktop
Source2:        io.notifylink.Desktop.png
BuildRequires:  desktop-file-utils
%if !0%{?notifylink_prebuilt}
BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  pkgconf
BuildRequires:  gcc
%endif
Requires:       libwayland-client
Requires:       libxkbcommon
Requires:       libxkbcommon-x11
Requires:       libxcb
Requires:       libX11
Requires:       fontconfig
Requires:       hicolor-icon-theme
Recommends:     google-noto-sans-cjk-fonts

%description
NotifyLink Desktop receives notifications from paired Android devices over the
local network and displays them through the desktop's native notification
service. A small desktop window and system tray entry manage pairing, app
filters, and privacy preferences.

%prep
%setup -q

%build
%if 0%{?notifylink_prebuilt}
:
%else
export CARGO_TARGET_DIR="%{_builddir}/cargo-target"
cargo rustc --release --locked --bin notifylink-desktop -- --remap-path-prefix="$PWD=%{name}-%{version}"
%endif

%install
%if 0%{?notifylink_prebuilt}
install -Dpm0755 "%{_sourcedir}/prebuilt/notifylink-desktop" "%{buildroot}%{_bindir}/notifylink-desktop"
%else
install -Dpm0755 "%{_builddir}/cargo-target/release/notifylink-desktop" "%{buildroot}%{_bindir}/notifylink-desktop"
%endif
desktop-file-install --dir="%{buildroot}%{_datadir}/applications" "%{_sourcedir}/io.notifylink.Desktop.desktop"
install -Dpm0644 "%{_sourcedir}/io.notifylink.Desktop.png" \
  "%{buildroot}%{_datadir}/icons/hicolor/128x128/apps/io.notifylink.Desktop.png"

%files
%doc README.md
%{_bindir}/notifylink-desktop
%{_datadir}/applications/io.notifylink.Desktop.desktop
%{_datadir}/icons/hicolor/128x128/apps/io.notifylink.Desktop.png

%changelog
* Wed Dec 02 2026 NotifyLink Desktop <noreply@localhost> - 0.1.0-1
- Initial Fedora package.
