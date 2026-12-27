#!/bin/sh
set -eu

export XBPS_ARCH=x86_64-musl
mkdir -p /workspace /host/.cache/xbps /host/.cache/cargo /host/build
rm -rf /var/cache/xbps /root/.cargo
ln -sfn /host/.cache/xbps /var/cache/xbps
ln -sfn /host/.cache/cargo /root/.cargo

rm -f /etc/xbps.d/*
printf 'repository=https://repo-default.voidlinux.org/current/musl\n' > /etc/xbps.d/00-repository-main.conf
xbps-install -Suy xbps
xbps-install -Suy
xbps-install -S -y \
    base-devel bash ca-certificates curl cmake gcc musl-devel pkgconf make patch tar \
    perl python3 git gzip \
    qt6-base-devel qt6-base-private-devel \
    qt6-declarative-devel qt6-declarative-private-devel \
    qt6-multimedia-devel qt6-shadertools-devel \
    qt6-wayland-devel qt6-gui SDL3-devel \
    ffmpeg6-devel libva-devel libdrm-devel MesaLib-devel libgbm-devel opus-devel \
    wayland-devel wayland-protocols libX11-devel libxkbcommon-devel \
    alsa-lib-devel dbus-devel libsecret-devel libclang18 clang18-devel nasm \
    rust cargo

cd /host
curl -fsSL -o opus.tar.gz https://downloads.xiph.org/releases/opus/opus-1.6.1.tar.gz
tar -xzf opus.tar.gz
cd opus-1.6.1
CFLAGS=-fPIC ./configure --enable-static --disable-shared --prefix=/usr >/workspace/opus-configure.log 2>&1
make -j2 >/workspace/opus-build.log 2>&1
mkdir -p /workspace/opus-static
cp .libs/libopus.a /workspace/opus-static/libopus.a

cd /host
export RUSTFLAGS="-L native=/workspace/opus-static ${RUSTFLAGS:-}"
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

(cd native/opennow-streamer && \
    cargo build --target-dir /host/build/streamer-rust-target \
        --package opennow-streamer --bin opennow-streamer \
        --features linux-ffmpeg,linux-vaapi --release </dev/null && \
    cargo build --target-dir /host/build/streamer-rust-target \
        --package opennow-streamer-ffi --lib \
        --features linux-ffmpeg,linux-vaapi --release </dev/null)
(cd native/opennow-core && \
    cargo build --target-dir /host/build/rust-target --release </dev/null)
cmake --build build --target opennow-qt_autogen -j1 </dev/null
cmake --build build --target opennow-qt/fast -j1 </dev/null
cp THIRD_PARTY_NOTICES build/THIRD_PARTY_NOTICES.generated
cmake --install build

STAGE=/workspace/stage/opennow-void-musl-opengl-x86_64
mkdir -p "$STAGE/bin" "$STAGE/lib/qt6"
cp -a /workspace/install/. "$STAGE/"
for dir in /usr/lib/qt6/plugins /usr/lib/qt6/qml; do
    [ -d "$dir" ] || continue
    cp -a "$dir" "$STAGE/lib/qt6/"
done
for dir in /usr/lib /usr/lib64; do
    for lib in "$dir"/libQt6*.so.* "$dir"/libicu*.so.* "$dir"/libpulse*.so.* \
               "$dir"/libgst*.so.* "$dir"/libav*.so.* "$dir"/libsw*.so.*; do
        [ -e "$lib" ] || continue
        cp -a "$lib" "$STAGE/lib/"
    done
done
for round in 1 2 3; do
    missing=$(
        find "$STAGE" -type f | while IFS= read -r f; do
            readelf -h "$f" >/dev/null 2>&1 || continue
            LD_LIBRARY_PATH="$STAGE/lib" ldd "$f" 2>&1 | awk '/not found/ {print $1} /Error loading shared library/ {sub(/:$/, "", $5); print $5}'
        done | sort -u)
    [ -z "$missing" ] && break
    for lib in $missing; do
        case "$lib" in
            libva*|libdrm*|libGL*|libEGL*|libgbm*|libvulkan*|libc.musl*) continue ;;
        esac
        candidate=$(find /usr/lib /usr/lib64 /lib /lib64 -name "$lib" 2>/dev/null | head -1)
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
tar -czf /host/opennow-void-musl-opengl-x86_64.tar.gz -C /workspace/stage opennow-void-musl-opengl-x86_64
