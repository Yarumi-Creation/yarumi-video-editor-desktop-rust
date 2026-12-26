# RPM of the prebuilt Linux bundle (scripts/package-linux.sh fills the @...@ values and builds it).
# Libraries Yarumi bundles in /opt/yarumi/lib are neither provided to nor required from the system.
%global __provides_exclude_from ^/opt/yarumi/.*$
%global __requires_exclude ^lib(avcodec|avformat|avutil|avfilter|avdevice|swscale|swresample|postproc|xkbcommon|xkbcommon-x11|xcb-xkb).so.*$
%global debug_package %{nil}
# The bundle is already stripped and uses $ORIGIN rpaths; leave the files as built.
%global __os_install_post %{nil}

Name:           yarumi
Version:        @VERSION@
Release:        1
Summary:        Native non-linear video editor
# Yarumi's code is MIT; the bundled FFmpeg and Slint are GPL (see THIRD_PARTY_NOTICES.md).
License:        MIT AND GPL-3.0-only
URL:            https://github.com/Yarumi-Creation/yarumi-video-editor-desktop-rust
ExclusiveArch:  x86_64
# Loaded at run time, so rpm does not see them.
Requires:       libX11, libX11-xcb, libXcursor, libXi, libwayland-client
Recommends:     vulkan-loader
Recommends:     mesa-vulkan-drivers
Recommends:     libva

%description
Yarumi is a native video editor: multi-track timeline, GPU compositor, colour tools, masks, titles,
multicam, audio mixer, subtitles with local transcription, Manim animations and FFmpeg export.

%install
cp -a @ROOT@/. %{buildroot}/

%files
/opt/yarumi
/usr/bin/yarumi
/usr/share/applications/io.github.Yarumi_Creation.Yarumi.desktop
/usr/share/icons/hicolor/256x256/apps/io.github.Yarumi_Creation.Yarumi.png
/usr/share/icons/hicolor/512x512/apps/io.github.Yarumi_Creation.Yarumi.png
/usr/share/metainfo/io.github.Yarumi_Creation.Yarumi.metainfo.xml
/usr/share/doc/yarumi
