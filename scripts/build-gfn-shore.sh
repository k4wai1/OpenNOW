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
    perl python3 git gzip dialog \
    ffmpeg6-devel libva-devel libdrm-devel MesaLib-devel libgbm-devel opus-devel \
    libX11-devel libxkbcommon-devel alsa-lib-devel dbus-devel libsecret-devel \
    libclang18 clang18-devel nasm rust cargo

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

(cd native/opennow-core && \
    cargo build --target-dir /host/build/rust-target --release </dev/null)
(cd native/opennow-streamer && \
    cargo build --target-dir /host/build/streamer-rust-target \
        --package opennow-streamer --bin opennow-streamer \
        --features linux-ffmpeg,linux-vaapi --release </dev/null)
(cd native/gfn-shore && \
    cargo build --target-dir /host/build/gfn-shore-rust-target --release </dev/null)

STAGE=/workspace/stage/gfn-shore-void-musl-x86_64
mkdir -p "$STAGE/bin" "$STAGE/lib"
cp /host/build/rust-target/release/opennow-core "$STAGE/bin/opennow-core"
cp /host/build/streamer-rust-target/release/opennow-streamer "$STAGE/bin/opennow-streamer"
cp /host/build/gfn-shore-rust-target/release/gfn-shore "$STAGE/bin/gfn-shore-bin"
cp native/gfn-shore/gfn-shore-tui "$STAGE/bin/gfn-shore-tui"
chmod 0755 "$STAGE/bin/gfn-shore-tui"

for dir in /usr/lib /usr/lib64; do
    for lib in "$dir"/libav*.so.* "$dir"/libsw*.so.* "$dir"/libopus*.so.*; do
        [ -e "$lib" ] || continue
        cp -a "$lib" "$STAGE/lib/"
    done
done
for round in 1 2 3; do
    missing=$(
        find "$STAGE/bin" -type f | while IFS= read -r f; do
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

cat > "$STAGE/bin/gfn-shore" <<'EOF'
#!/bin/sh
set -eu
APP_ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
export LD_LIBRARY_PATH="$APP_ROOT/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export LIBVA_DRIVER_NAME="${LIBVA_DRIVER_NAME:-i965}"
export LIBVA_DRIVERS_PATH="${LIBVA_DRIVERS_PATH:-/usr/lib/dri}"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
export DISPLAY="${DISPLAY:-:0}"
export WAYLAND_DISPLAY="${WAYLAND_DISPLAY:-wayland-0}"
exec "$APP_ROOT/bin/gfn-shore-bin" "$@"
EOF
cat > "$STAGE/bin/gfn-shore-tui" <<'EOF'
#!/bin/sh
set -eu
APP_ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
export GFN_SHORE_BIN="$APP_ROOT/bin/gfn-shore"
export LIBVA_DRIVER_NAME="${LIBVA_DRIVER_NAME:-i965}"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
export WAYLAND_DISPLAY="${WAYLAND_DISPLAY:-wayland-0}"
exec "$APP_ROOT/bin/gfn-shore-tui-bin" "$@"
EOF
mv "$STAGE/bin/gfn-shore-tui" "$STAGE/bin/gfn-shore-tui-bin"
chmod 0755 "$STAGE/bin/gfn-shore" "$STAGE/bin/gfn-shore-tui-bin"

tar -czf /host/gfn-shore-void-musl-x86_64.tar.gz -C /workspace/stage gfn-shore-void-musl-x86_64
