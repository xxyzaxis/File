%global debug_package %{nil}
%{!?rfver:%global rfver 1.3.0~beta.1}

Name:           foldwick
Version:        %{rfver}
Release:        1%{?dist}
Summary:        A file manager that never waits on the disk
License:        MIT
Source0:        foldwick
Source2:        foldwick.desktop
Source3:        foldwick.png
Source4:        foldwick.svg
Source5:        copyright

# The binaries are built beforehand for the machine that runs rpmbuild, so the package takes its architecture (issue 3943)
ExclusiveArch:  x86_64 aarch64
# Loaded at run time, so rpm does not find them by itself: the Vulkan loader and Wayland/EGL for drawing,
# and a font (with none at all the window cannot start). File and font() names work on Fedora and openSUSE.
Requires:       libvulkan.so.1()(64bit)
Requires:       libwayland-client.so.0()(64bit)
Requires:       libwayland-egl.so.1()(64bit)
Requires:       libEGL.so.1()(64bit)
Requires:       fontconfig
Requires:       font(dejavusans)
Recommends:     (mesa-vulkan-drivers or libvulkan_intel or libvulkan_radeon or libvulkan_lvp)
Recommends:     /usr/bin/gio
Recommends:     /usr/bin/xdg-open

%description
foldwick is a file manager that never waits on the disk: tabs, dual panes,
archives that open like folders and previews.
This package is the Linux port; Windows-only integrations are stubbed.

%prep
%build

%install
rm -rf %{buildroot}
install -d %{buildroot}%{_bindir}
install -m 0755 %{SOURCE0} %{buildroot}%{_bindir}/foldwick
install -d %{buildroot}%{_datadir}/applications
install -m 0644 %{SOURCE2} %{buildroot}%{_datadir}/applications/foldwick.desktop
install -d %{buildroot}%{_datadir}/icons/hicolor/256x256/apps
install -m 0644 %{SOURCE3} %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/foldwick.png
install -d %{buildroot}%{_datadir}/icons/hicolor/scalable/apps
install -m 0644 %{SOURCE4} %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/foldwick.svg
install -d %{buildroot}%{_datadir}/doc/foldwick
install -m 0644 %{SOURCE5} %{buildroot}%{_datadir}/doc/foldwick/copyright

%files
%{_bindir}/foldwick
%{_datadir}/applications/foldwick.desktop
%{_datadir}/icons/hicolor/256x256/apps/foldwick.png
%{_datadir}/icons/hicolor/scalable/apps/foldwick.svg
%{_datadir}/doc/foldwick/copyright

%changelog
* Tue Dec 15 2026 Moses Olabhele Esangbedo <mesangbedo@gmail.com> - 1.3.0~beta.1-1
- Initial Linux RPM package
