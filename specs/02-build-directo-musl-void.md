# SPEC-02: Compilación directa en Void Linux musl x86_64 (sin capa glibc)

- Base estable: `v1.0.8` (rama local `stable/1.0.8-musl-void`, commit `6099270`).
- Informe de código de referencia: `specs/00-code-report.md` (inventario de dependencias y asunciones glibc en §4.3 y §5).
- Estado: **especificación local, sin compilar ni instalar nada del sistema**.
- Objetivo: eliminar el runtime privado `~/.local/share/opennow-glibc`, el `patchelf` del intérprete y el `LD_LIBRARY_PATH` de glibc; producir binarios enlazados nativamente a musl y a los paquetes de Void.

## 1. Situación actual

La instalación funcional usa el AppImage glibc 1.0.8 dentro de un chroot usuario de paquetes xbps glibc:
- `~/.local/share/opennow-glibc` con `ld-linux-x86-64.so.2` y librerías glibc.
- `~/Applications/OpenNOW/app` con intérpretes parcheados y launcher `~/.local/bin/opennow`.
- No hay root (`sudo` pide contraseña), por lo que la compilación debe ser wholly user-space (o mediante `xbps-src` en modo unprivilegiado / `xchroot` con `unshare --user --map-root-user`, que ya funciona en este equipo).

`unshare --user --map-root-user true` funciona; se puede usar `xbps-src` en un `masterdir` de usuario sin instalación root.

## 2. Dependencias de compilación (fuentes documentadas)

Según `README.md:150-156`, `opennow-qt/CMakeLists.txt` y `opennow-qt/cmake/NativeRuntime.cmake`:
- CMake >= 3.24, compilador C++20 (gcc musl de Void).
- Qt >= 6.8: `qt6-base`, `qt6-quick`, `qt6-quickcontrols2`, `qt6-multimedia`, `qt6-shadertools`, `qt6-gui-private`/`qt6-quick-private` (headers privados obligatorios).
- `SDL3` (config cmake), `pkg-config`, `wayland-devel`, `wayland-protocols`.
- Rust >= 1.85 (`cargo`, `rustc`) con target `x86_64-unknown-linux-musl` (`rustup target add x86_64-unknown-linux-musl`).
- Paquetes de medios: `alsa-lib-devel`, `libpipewire-devel` (opcional), `libva-devel`, `libdrm-devel`, `mesa-devel`, `vulkan-loader-devel` (si SPEC-01 elimina Vulkan, deja de ser obligatorio), `vulkan-headers`, `libx11-devel`, `libxkbcommon-devel`, `fontconfig-devel`, `freetype-devel`, `openssl-devel`, `zlib-devel`, `libglib-devel` (si lo requiere Qt Multimedia/SDL3).
- Adicionales confirmados por el informe de código: `clang-devel`/`libclang` (bindgen de `v4l2-sys`, `cros-libva-extended`, FFmpeg), `dbus-devel`, `libsecret-devel`, `eudev-devel` (solo ARM64), `nasm`/`make`/`perl`/`python3` para el FFmpeg 9.0.3 empaquetado por `ffmpeg-sys-next`.
- Para FFmpeg estático del streamer: el build de Rust usa `ffmpeg-sys-next` con FFmpeg compilado desde source (`--enable-static ... --enable-vaapi --enable-libdrm --enable-vulkan`), con `pkg-config`/`make`/`nasm`/`yasm` disponibles.

### Paquetes xbps a verificar en Void (nombres exactos)
`cmake gcc musl-devel qt6-base-devel qt6-quick-devel qt6-quickcontrols2-devel qt6-multimedia-devel qt6-shadertools-devel sdl3-devel pkgconf wayland-devel wayland-protocols alsa-lib-devel libva-devel libdrm-devel mesa-devel vulkan-loader-devel vulkan-headers clang-devel dbus-devel libsecret-devel rust cargo nasm perl python3 git xbps-src`

Nota: Void ya distribuye Qt6, SDL3 y Rust compilados contra musl; por tanto **no hace falta ninguna capa glibc** si el build se ejecuta con el toolchain musl nativo.

## 3. Decisiones y puntos de fricción musl

| Área | Riesgo | Acción |
| --- | --- | --- |
| `find_package(Vulkan REQUIRED)` en `opennow-qt/CMakeLists.txt:37-39` | Requiere Vulkan aunque SPEC-01 lo elimine | Hacer opcional tras SPEC-01; en tanto, instalar `vulkan-loader-devel` + Lavapipe (`mesa-vulkan-lavapipe`) desde Void |
| Qt6 private headers (`Qt6::GuiPrivate`, `Qt6::QuickPrivate`) | No todos los builds honoring private headers están disponibles en todos los repos | Usar `qt6-base-devel`/`qt6-quick-devel` de Void y verificar que exportan targets私有; si no, compilar Qt 6.8 desde fuente con `-DQT_ENABLE_PRIVATE_API=ON` |
| Rust `cargo build` invocado desde CMake (`NativeRuntime.cmake:26,64,193`) | Por defecto compila para el host; forzar `CARGO_BUILD_TARGET=x86_64-unknown-linux-musl` y `CC_x86_64_unknown_linux_musl=gcc` + `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=gcc` | Configurar variables de entorno antes de `cmake`; verificar `cc` crate usa musl |
| FFmpeg bundled / `ffmpeg-sys-next` | Puede asumir glibc en `configure` o en `dlopen` | Revisar flags; usar `--enable-pic --disable-autodetect`; probar build estático bajo musl |
| `openh264` / `audiopus_sys` / `libva` | FFI C linkage es compatible con musl; `libva` de Void usa musl | Enlazar contra paquetes Void musl, sin `LD_LIBRARY_PATH` extra |
| `libasound.so.2` | En el AppImage faltaba en la capa glibc y rompía el backend ALSA | Con build nativo musl, `alsa-lib` de Void provee `libasound.so.2` directamente |
| Wayland / X11 / OpenGL | Mesa de Void (i965_dri.so, GL 3.3) funciona nativamente | Sin `LIBGL_DRIVERS_PATH` privado; usar `/usr/lib/dri` del sistema |
| Patchelf / AppImage | Innecesario si se instala user-space con `CMAKE_INSTALL_PREFIX=$HOME/.local` | Launcher final: `exec $HOME/.local/bin/opennow-qt` |

## 4. Estrategia local sin root

1. **Opción A (recomendada, user-space puro):** compilar directamente en `/home/luis` usando los paquetes `-devel` de Void ya instalados o desempaquetados con `xbps-install -r $HOME/void-sysroot` (sin root) y `PKG_CONFIG_PATH`/`CMAKE_PREFIX_PATH` apuntando a ese sysroot. Requiere que Qt6-devel esté disponible para musl.
2. **Opción B (`xbps-src` sin root):** clonar `void-packages` (ya presente en `~/void-packages`) y usar `./xbps-src -m $HOME/xbps-masterdir ...` dentro de `unshare --user --map-root-user` para construir un template local `srcpkgs/opennow/template` con `make_cmd=cmake`, `hostmakedepends`, `makedepends` y `depends` musl nativos, y `xbps-install -r $HOME/void-root` para instalar sin tocar el sistema.
3. **Orden de trabajo sugerido:** primero SPEC-01 (OpenGL) para eliminar la dependencia de Vulkan/Lavapipe; después SPEC-02 con `QT_CONFIG(vulkan)=OFF` y `OPENNOW_LINUX_GRAPHICS_API=opengl`, de modo que el binario musl no necesita ningún ICD Vulkan.

## 5. Esqueleto de template Void (referencia, no aplicado)

```sh
# srcpkgs/opennow/template (borrador)
pkgname=opennow
version=1.0.8
revision=1
build_style=cmake
configure_args="-DOPENNOW_LINUX_GRAPHICS_API=opengl"   # requiere implementar SPEC-01; hoy no existe esta opción
hostmakedepends="cmake pkgconf perl python3 rust cargo wayland-protocols nasm"
makedepends="qt6-base-devel qt6-quick-devel qt6-quickcontrols2-devel qt6-multimedia-devel
 qt6-shadertools-devel sdl3-devel alsa-lib-devel libva-devel libdrm-devel mesa-devel
 vulkan-loader-devel vulkan-headers"
depends="qt6-base qt6-quick qt6-quickcontrols2 qt6-multimedia sdl3 alsa-lib mesa libva"
short_desc="Custom GeForce NOW client (Qt + native Rust streamer)"
maintainer="local <local@localhost>"
license="MIT"
homepage="https://github.com/OpenCloudGaming/OpenNOW"
distfiles="https://github.com/OpenCloudGaming/OpenNOW/archive/refs/tags/v${version}.tar.gz"
checksum=...
```

## 6. Criterios de aceptación

- AC1: `ldd` / `readelf -l` de `opennow-qt`, `opennow-core`, `opennow-streamer` y `libopennow_streamer_ffi.so` muestran `/lib/ld-musl-x86_64.so.1` y **ninguna** referencia a `ld-linux-x86-64.so.2` ni a la ruta `~/.local/share/opennow-glibc`.
- AC2: launcher sin `LD_LIBRARY_PATH` de glibc, sin `LIBVA_DRIVERS_PATH` privado y sin `VK_ICD_FILENAMES` de Lavapipe.
- AC3: `opennow` arranca en Wayland (`WAYLAND_DISPLAY=wayland-0`) con Mesa del sistema (`glxinfo` GL 3.3 / EGL i965).
- AC4: audio por ALSA (`libasound.so.2` de Void) y vídeo sin pantalla verde (SPEC-01).
- AC5: compilación y `ctest` completos dentro del entorno musl de usuario, sin root.

## 7. Estado actual

Solo documentación local. No se ha compilado ni modificado código fuente; `specs/` convive con el checkout limpio de `v1.0.8` en la rama local `stable/1.0.8-musl-void`.
