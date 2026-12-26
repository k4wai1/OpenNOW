#!/bin/sh
set -eu

export XBPS_ARCH=x86_64-musl

rm -f /etc/xbps.d/*
printf 'repository=https://repo-default.voidlinux.org/current/musl\n' > /etc/xbps.d/00-repository-main.conf
xbps-install -Suy xbps
xbps-install -S -y bash tar

mkdir -p /void/etc/xbps.d /void/var/db/xbps/keys
printf 'repository=https://repo-default.voidlinux.org/current/musl\n' > /void/etc/xbps.d/00-repository-main.conf
cp /var/db/xbps/keys/*.plist /void/var/db/xbps/keys/
xbps-install -r /void -S -y xbps
/void/usr/bin/xbps-install -r /void -S -y \
    base-files bash dash coreutils findutils grep shadow \
    cmake gcc musl-devel pkgconf make patch tar perl python3 git \
    qt6-base-devel qt6-base-private-devel \
    qt6-declarative-devel qt6-declarative-private-devel \
    qt6-multimedia-devel qt6-shadertools-devel \
    qt6-wayland-devel qt6-gui SDL3-devel \
    ffmpeg6-devel libva-devel libdrm-devel MesaLib-devel libgbm-devel opus-devel \
    wayland-devel wayland-protocols libX11-devel libxkbcommon-devel \
    alsa-lib-devel dbus-devel libsecret-devel libclang18 clang18-devel nasm \
    rust cargo

rm -rf /void/workspace
mkdir -p /void/workspace /void/workspace/pkgconfig /void/workspace/staticlib
cp -a /host/. /void/workspace/
ln -sfn usr/bin /void/bin
cp /etc/resolv.conf /void/etc/resolv.conf
cp /etc/hosts /void/etc/hosts

cat > /void/workspace/pkgconfig/opus.pc <<'PC'
prefix=/usr
libdir=/usr/lib
includedir=/usr/include
Name: opus
Description: Opus codec dynamic
Version: 1.6.1
Libs: -L/workspace/staticlib -L/usr/lib -lopus
Cflags: -I/usr/include/opus
PC

cat > /void/workspace/build.sh <<'CHROOT'
#!/bin/sh
set -eu
cd /workspace
: > staticlib/empty.c
cc -c staticlib/empty.c -o staticlib/empty.o
ar rcs staticlib/libopus.a staticlib/empty.o
export PKG_CONFIG_PATH=/workspace/pkgconfig:/usr/lib/pkgconfig:/usr/share/pkgconfig
export LIBCLANG_PATH=/usr/lib
export LIBVA_DRIVER_NAME=i965
cmake -S opennow-qt -B build \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_INSTALL_PREFIX=/workspace/install \
    -DCMAKE_INSTALL_LIBDIR=lib \
    -DOPENNOW_LINUX_GRAPHICS_API=opengl \
    -DOPENNOW_FFMPEG_SYSTEM=ON
cmake --build build -j2
cmake --install build
CHROOT
chmod 0755 /void/workspace/build.sh
chroot /void /workspace/build.sh

STAGE=/void/stage/opennow-void-musl-opengl-x86_64
mkdir -p "$STAGE/bin" "$STAGE/lib/qt6"
cp -a /void/workspace/install/. "$STAGE/"
for dir in /void/usr/lib/qt6/plugins /void/usr/lib/qt6/qml; do
    [ -d "$dir" ] || continue
    cp -a "$dir" "$STAGE/lib/qt6/"
done
for round in 1 2 3; do
    missing=$(
        find "$STAGE" -type f | while IFS= read -r f; do
            readelf -h "$f" >/dev/null 2>&1 || continue
            LD_LIBRARY_PATH="$STAGE/lib" ldd "$f" 2>/dev/null | awk '/not found/ {print $1}'
        done | sort -u)
    [ -z "$missing" ] && break
    for lib in $missing; do
        case "$lib" in
            libva*|libdrm*|libGL*|libEGL*|libgbm*|libvulkan*|libc.musl*) continue ;;
        esac
        candidate=$(find /void/usr/lib /void/lib -name "$lib" -type f 2>/dev/null | head -1)
        [ -n "$candidate" ] && cp -a "$candidate" "$STAGE/lib/"
    done
done

cat > "$STAGE/bin/opennow" <<'EOF'
#!/bin/sh
set -eu
APP_ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
export LD_LIBRARY_PATH="$APP_ROOT/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export QT_PLUGIN_PATH="$APP_ROOT/lib/qt6/plugins${QT_PLUGIN_PATH:+:$QT_PLUGIN_PATH}"
export QML2_IMPORT_PATH="$APP_ROOT/lib/qt6/qml${QML2_IMPORT_PATH:+:$QML2_IMPORT_PATH}"
export QML_IMPORT_PATH="$QML2_IMPORT_PATH"
export QT_QPA_PLATFORM_PLUGIN_PATH="$APP_ROOT/lib/qt6/plugins/platforms"
export LIBVA_DRIVER_NAME="${LIBVA_DRIVER_NAME:-i965}"
export LIBVA_DRIVERS_PATH="${LIBVA_DRIVERS_PATH:-/usr/lib/dri}"
exec "$APP_ROOT/bin/opennow-qt" "$@"
EOF
chmod 0755 "$STAGE/bin/opennow"
tar -czf /host/opennow-void-musl-opengl-x86_64.tar.gz -C /void/stage opennow-void-musl-opengl-x86_64
