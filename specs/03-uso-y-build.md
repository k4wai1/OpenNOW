# Uso y compilación en la nube (musl + OpenGL + ALSA)

## Rama y repositorio

- Fork público: `https://github.com/k4wai1/OpenNOW` (upstream `OpenCloudGaming/OpenNOW`, base `v1.0.8`).
- Rama de trabajo: `musl-opengl`.
- Workflow: `.github/workflows/musl-opengl.yml` (container `alpine:3.23`, musl nativo, Qt 6.10.3, SDL3, Rust host musl).

## Qué hace el modo OpenGL (`-DOPENNOW_LINUX_GRAPHICS_API=opengl`)

1. `ApplicationStartup.cpp` selecciona `QSGRendererInterface::OpenGL` y fija `OPENNOW_NATIVE_VIDEO_BACKEND=software` (decodificación FFmpeg CPU NV12 8-bit 4:2:0 SDR).
2. No se adopta ningún dispositivo Vulkan, no se requiere Lavapipe ni ICD Vulkan y no se usa importación DMA-BUF.
3. `NativeStreamRenderCallback` abre el contexto `OPENNOW_STREAMER_GRAPHICS_API_OPENGL` y usa `opennow_streamer_read_frame_rgba`: el producer Rust convierte NV12→RGBA8 (BT.601/709/2020, rango limitado/full) con la misma matriz que `embedded_yuv.frag`.
4. `StreamVideoTextureRenderer::uploadFrame` sube el RGBA8 a una textura `QRhiTexture::RGBA8` y el shader QSB existente (compilado por Qt ShaderTools para OpenGL) compone la imagen.
5. El audio sigue usando ALSA directamente (`libasound.so.2`, carga `dlopen` en el streamer nativo); no se necesita PipeWire ni PulseAudio.

Límites conocidos del modo OpenGL: solo 8-bit 4:2:0 SDR (sin HDR/10-bit/4:4:4), sin Vulkan Video/VA-API zero-copy y sin frame generation (estos últimos dependen de Vulkan/D3D/Metal).

## Compilar en la nube

Cada push a `musl-opengl` dispara el workflow. También se puede lanzar a mano:

```sh
gh workflow run musl-opengl --repo k4wai1/OpenNOW --ref musl-opengl
gh run watch --repo k4wai1/OpenNOW
gh run download --repo k4wai1/OpenNOW --name opennow-musl-opengl
```

El workflow verifica con `readelf -l` que todos los ELF usan `/lib/ld-musl-x86_64.so.1` y ninguno `ld-linux-x86-64.so.2`, y publica `opennow-musl-opengl-x86_64.tar.gz`.

## Instalar en user-space (Void Linux musl, sin root)

```sh
tar -xzf opennow-musl-opengl-x86_64.tar.gz -C ~/.local/share/
ln -sf ~/.local/share/opennow-musl-opengl-x86_64/bin/opennow ~/.local/bin/opennow
```

El launcher incluido solo ajusta rutas relativas al propio bundle (sin capa glibc, sin `patchelf`). En la máquina con ALSA directo, no hace falta PipeWire/PulseAudio; si se usa Wayland/Mango, arrancar con `WAYLAND_DISPLAY=wayland-0 XDG_RUNTIME_DIR=/run/user/1000 opennow`.

## Verificación local recomendada

```sh
ldd ~/.local/share/opennow-musl-opengl-x86_64/bin/opennow-qt | grep -i musl
grep -iE 'graphics context initialized|api=opengl|ALSA|libasound' ~/.config/OpenNOW/diagnostics/*.log
```
