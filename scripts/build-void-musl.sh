#!/bin/sh
set -eu

export XBPS_ARCH=x86_64-musl

rm -f /etc/xbps.d/*
printf 'repository=https://repo-default.voidlinux.org/current/musl\n' > /etc/xbps.d/00-repository-main.conf
xbps-install -Suy xbps
xbps-install -S -y bash tar curl ca-certificates

mkdir -p /void/etc/xbps.d /void/var/db/xbps/keys
printf 'repository=https://repo-default.voidlinux.org/current/musl\n' > /void/etc/xbps.d/00-repository-main.conf
cp /var/db/xbps/keys/*.plist /void/var/db/xbps/keys/
xbps-install -r /void -S -y xbps
/void/usr/bin/xbps-install -r /void -S -y \
    base-files base-devel bash dash coreutils diffutils findutils grep sed shadow gzip \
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
mkdir -p /void/workspace
cp -a /host/. /void/workspace/
ln -sfn usr/bin /void/bin
cp /etc/resolv.conf /void/etc/resolv.conf
cp /etc/hosts /void/etc/hosts
curl -fsSL -o /void/workspace/opus.tar.gz https://downloads.xiph.org/releases/opus/opus-1.6.1.tar.gz

cat > /void/workspace/build.sh <<'CHROOT'
#!/bin/sh
set -eu
cd /workspace
tar -xzf opus.tar.gz
cd opus-1.6.1
CFLAGS=-fPIC ./configure --enable-static --disable-shared --prefix=/usr >/workspace/opus-configure.log 2>&1
make -j2 >/workspace/opus-build.log 2>&1
mkdir -p /workspace/opus-static
cp .libs/libopus.a /workspace/opus-static/libopus.a
cd /workspace
export RUSTFLAGS="-L native=/workspace/opus-static ${RUSTFLAGS:-}"
mkdir -p /workspace/bin
cat > /workspace/bin/cargo <<'WRAP'
#!/bin/sh
exec /usr/bin/cargo "$@" < /dev/null
WRAP
chmod 0755 /workspace/bin/cargo
export PATH=/workspace/bin:$PATH
export CARGO_BUILD_JOBS=1
export PKG_CONFIG_PATH=/usr/lib/pkgconfig:/usr/share/pkgconfig
export LIBCLANG_PATH=/usr/lib
export LIBVA_DRIVER_NAME=i965
cmake -S opennow-qt -B build \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_INSTALL_PREFIX=/workspace/install \
    -DCMAKE_INSTALL_LIBDIR=lib \
    -DOPENNOW_LINUX_GRAPHICS_API=opengl \
    -DOPENNOW_FFMPEG_SYSTEM=ON
(cd /workspace/native/opennow-streamer && \
    cargo build --target-dir /workspace/build/streamer-rust-target \
        --package opennow-streamer --bin opennow-streamer \
        --features linux-ffmpeg,linux-vaapi --release < /dev/null && \
    cargo build --target-dir /workspace/build/streamer-rust-target \
        --package opennow-streamer-ffi --lib \
        --features linux-ffmpeg,linux-vaapi --release < /dev/null)
(cd /workspace/native/opennow-core && \
    cargo build --target-dir /workspace/build/rust-target --release < /dev/null)
cmake --build build --target opennow-qt/fast -j1 < /dev/null
cp THIRD_PARTY_NOTICES build/THIRD_PARTY_NOTICES.generated
cmake --install build
CHROOT
chmod 0755 /void/workspace/build.sh
chroot /void /workspace/build.sh < /dev/null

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
