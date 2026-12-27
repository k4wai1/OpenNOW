# SPEC-04: Árbol de renderizado OpenGL, punto de ruptura VA-API/OpenGL y análisis del commit 1636f5a

- Rama: `musl-opengl`, commit `1636f5a` (`Download VA-API frames to CPU NV12 for OpenGL planar presentation`).
- Base de prueba: Void Linux musl, Intel Celeron 847 (i965 / Gen6, OpenGL 3.3, VA-API DRM `/dev/dri/renderD128`), H.264 8-bit 4:2:0 SDR, FFmpeg 6.1 (`libavcodec 60.31`), libva 1.24, `-DOPENNOW_LINUX_GRAPHICS_API=opengl -DOPENNOW_FFMPEG_SYSTEM=ON`.
- Alcance: **solo lectura y documentación**; no se modifica ni compila código.

## 1. Árbol completo de extremo a extremo (Qt → FFI → Rust platform → decoder)

### 1.1 Selección de API y arranque (Qt)

| Paso | Ubicación | Acción |
| --- | --- | --- |
| CMake define `OPENNOW_LINUX_GRAPHICS_OPENGL` | `opennow-qt/CMakeLists.txt:12-20` | `OPENNOW_LINUX_GRAPHICS_API=opengl` añade la macro; omite `find_package(Vulkan)` en `opennow-qt/CMakeLists.txt:54-56`. |
| Cargo features | `opennow-qt/cmake/NativeRuntime.cmake:141-155` | Con `OPENNOW_FFMPEG_SYSTEM=ON`: `--features linux-ffmpeg,linux-vaapi`; sin `NO_SOFT_RENDERING` no se añade `hardware-only`. `linux-vaapi` → `opennow-streamer-platform-linux/vaapi` (`.../opennow-streamer-platform/Cargo.toml:15-16`, `.../platform-linux/Cargo.toml:12`). CI: `.github/workflows/musl-opengl.yml:86-91`. |
| Envío de variables al proceso nativo | `opennow-qt/src/app/ApplicationStartup.cpp:142-152` | `QQuickWindow::setGraphicsApi(QSGRendererInterface::OpenGL)`; `qputenv("QSG_RHI_BACKEND","opengl")`; **`qputenv("OPENNOW_LINUX_GRAPHICS_API","opengl")`**; **`qputenv("OPENNOW_NATIVE_VIDEO_BACKEND","vaapi")`**; `LIBVA_DRIVER_NAME=i965` si está vacío. Estas variables se heredan en el core Rust y en el hijo `opennow-streamer` (`native/opennow-core/src/streamer.rs:735-829,1982-2048`). |
| Guard de incompatibilidad | `ApplicationStartup.cpp:161-164` | `OPENNOW_LINUX_GRAPHICS_OPENGL && NO_SOFT_RENDERING` aborta el arranque. |

### 1.2 Configuración de sesión (core Rust)

- `native/opennow-core/src/settings_rpc.rs:26-43`: `settings.get` sobrescribe `nativeVideoBackend` con `OPENNOW_NATIVE_VIDEO_BACKEND` (aquí `"vaapi"`).
- `native/opennow-core/src/streamer.rs:1157-1182`: `requested_embedded_backend()` prioriza la variable de entorno sobre `settings["nativeVideoBackend"]` y `decoderPreference` → devuelve `"vaapi"`.
- `native/opennow-core/src/streamer.rs:362-419`: `resolve_embedded_session()` filtra `videoBackends` para que solo quede `vaapi` (se desactiva `ffmpeg`/`software` al no coincidir con `"vaapi"`).
- `streamer.rs:735-829` (`start`) y `:1982-2048` (`streamer_context`): empuja `settings` (incluido `nativeVideoBackend="vaapi"`, `codec`, `colorQuality`, `enableHdr`) al proceso `opennow-streamer`.

### 1.3 Escena Qt / QRhi / shader OpenGL 3.3

1. `opennow-qt/src/streaming/rendering/NativeStreamRenderCallback.cpp:148-154`: `initialize()` detecta `QRhi::OpenGLES2`, fija `context.graphics_api = OPENNOW_STREAMER_GRAPHICS_API_OPENGL`, `context.device = rhi`, `context.queue = rhi` y llama `setGraphicsContext(context)` (`:160-165`). Log: `"Linux RHI backend: OpenGL (QRhi::OpenGLES2); planar GPU upload and VA-API DRM decode"`.
2. `NativeStreamRenderCallback.cpp:168-196` (`prepareFrame`) → `:198-379` (`prepareNativeFrame`): prepara `m_textures` (`:209-212`), calcula `command.frame_slot = m_rhi->currentFrameSlot()` (`:214-217`), adquiere el frame vía `m_runtime->acquireFrame()` (`:248-251`) y con `ExternalCommandScope` (`:304`) entra en `case QRhi::OpenGLES2:` (`:333-337`).
3. `NativeStreamRenderCallback.cpp:335`: `status = m_runtime->readFramePlanes(frame, &m_openglPlanes)`.
4. `NativeStreamRenderCallback.cpp:343-372`: si `status == OK`, `m_yuvRenderer.render(m_openglPlanes, &error)` (`:345`); si falla → `reportFailure("OpenGL YUV conversion failed: ...")` (`:348`, `:1136-1143`). Fija `m_sourceColorSpace = SDR709` (`:355-358`) y `m_textures.importGlTexture(command.frame_slot, quintptr(texture), size)` (`:359-365`).
5. `opennow-qt/src/streaming/rendering/StreamVideoTextureRenderer.h:132-171`: `importGlTexture` crea `QRhiTexture::RGBA8` con `createFrom(QRhiTexture::NativeTexture{object=textureId})` (`:143-158`), crea bindings/pipeline y lo usa como textura de la escena (`render()` `:255-266`).
6. `opennow-qt/src/streaming/rendering/OpenGLYuvRenderer.h:11-47` / `.cpp:22-84`: `initialize()` carga `:/opennow/opengl330/opengl_yuv330.vert` y `.frag` (`:24-29`, registrados en `opennow-qt/cmake/Resources.cmake:25-27`), compila GLSL `#version 330 core`, crea `m_vao`, `m_fbo`, `m_output` (textura RGBA8) y uniforms `u_luma/u_chroma/u_chroma2`.
7. `OpenGLYuvRenderer.cpp:86-118` (`uploadPlane`): `GL_R8`/`GL_RG8`, `GL_UNPACK_ALIGNMENT=1`, `GL_UNPACK_ROW_LENGTH=source.stride`, `glTexSubImage2D` con `source.data`.
8. `OpenGLYuvRenderer.cpp:120-202` (`render`): exige `NV12` o `YUV420P` (`:129-134`), sube Y (`:143`), UV intercalado o U/V (`:144-152`), renderiza a FBO con `opengl_yuv330.frag` (`:164-194`), uniforms `u_format`, `u_color_matrix`, `u_full_range`, `u_chroma_offset = (0.5/width, 0)` (`:182-189`) y devuelve `m_output` (`GLuint`).
9. `opennow-qt/shaders/opengl_yuv330.vert:1-14` y `opengl_yuv330.frag:1-42`: conversión 4:2:0 → RGB, matrices BT.601/709/2020 (`:34-40`) y rango limitado/full (`:28-32`).

### 1.4 FFI y `RenderThreadGraphics`

- `native/opennow-streamer/crates/opennow-streamer-ffi/include/opennow_streamer_ffi.h:491` y `.../ffi/src/lib.rs:2052-2119`: `opennow_streamer_read_frame_planes` llama `handle.graphics.read_planes(&frame.token)` (`:2075`), rechaza frames sin dimensiones o sin planos (`:2079-2081`) y rellena `OpenNowStreamerVideoPlanes` con hasta 3 `OpenNowStreamerPlane` (`:2082-2113`). Los punteros viven hasta `opennow_streamer_release_frame` (`lib.rs:2128-2141`).
- `.../opennow-streamer-platform/src/graphics.rs:755-790`: `RenderThreadGraphics::read_planes` verifica render thread y época (`:762-775`), exige `context.api == GraphicsApi::Opengl` (`:776-780`) y delega en `frame.frame.cpu_planes()` (`:781-789`).
- `.../platform/src/graphics.rs:213-272`: `impl GraphicsFrame for LinuxOpenGLFrame`; `cpu_planes()` (`:223-261`) traduce `Nv12`/`I420`, rango y matriz, y copia punteros/stride/rows de `planes_view()`. `record()` devuelve `Unsupported("OpenGL frames use read_frame_planes...")` (`:263-271`).

### 1.5 Selección de decoder y capacidad (platform / platform-linux)

- `.../platform/src/linux_backend.rs:126-173`: `select_embedded_video_path(requested, device, stream)` — para `"vaapi"` salta la rama Vulkan (`:151-167`) y llama `select_embedded_fallback` (`:168-172`) con `embedded_video_backends_with_config(device, None)` (`.../platform/src/lib.rs:142-149`).
- `linux_backend.rs:249-316`: `select_embedded_fallback` recorre `cuda`, `vaapi`, `v4l2` (`:263-306`); para `requested="vaapi"` y `8bit_420` elige `LinuxVideoSelection { path: Hardware(DecoderPreference::VaApiOnly), use_vulkan_output: true }` (`:292-304`). `presentation_available()` (`:63-70`) **solo se consulta para `v4l2`/`zero_copy_modes`, nunca bloquea `vaapi`**.
- `linux_backend.rs:455-471,608-661`: `h264_capability("vaapi","vaapi-h264",...)` expone `available` según `probe_vaapi()` y `zero_copy_modes: ["vaapi-drm-prime-dmabuf-vulkan"]` (`:653-657`).
- `.../platform-linux/src/capability.rs:58-136`: `probe_video_capabilities()` ejecuta `probe_vaapi()` (`:95`), `probe_ffmpeg_software()` (`:121-132`), `probe_ffmpeg_vulkan()` (`:109-117`) y `probe_vulkan()` para presentación (`:70-91`; sin feature `vulkan`, `available=false`, `:85-91`). `presentation_available` en `linux_backend.rs:68-70` exige `window_systems.contains(window_system)`.
- `.../platform-linux/src/video/mod.rs:73-78` y `:129-137`: `probe_ffmpeg_software` → `FfmpegDecoder::probe(..., FfmpegMode::Software)`; `probe_vaapi` → `VaApiDecoder::probe()`.
- `.../platform-linux/src/video/vaapi_probe.rs:19,220-238`: `DRM_DEVICE_PATH="/dev/dri/renderD128"`; `drm_h264_supported()` carga `libva.so.2`/`libva-drm.so.2` y consulta perfiles H.264 YUV420.

### 1.6 Publicación del frame en `media.rs` y cadena de error

- `.../platform/src/runtime.rs:272-379`: `start_with_audio_device` → `MediaSession::spawn_embedded` (`:355-372`) pasa el resultado de `select_embedded_video_path` (`:365-369`).
- `.../platform/src/media.rs:1344-1367` → `spawn_embedded_linux` (`:1394-1557`): exige `LinuxVideoPath::Hardware` (`:1407-1411`), construye `SessionConfig` con `embedded_presentation = true`, `pixel_format = stream.color_quality.linux_pixel_format()` (`:1436`), `color_transfer = Pq` si HDR (`:1437-1444`), `config.vulkan_device = vulkan_device` (`:1480`) y arranca `LinuxSession::start_with_output_notifications` (`:1481-1483`).
- `media.rs:1501-1505`: hilo `opennow-embedded-linux-video-submit` → `run_embedded_linux_video` (`:3434-3500`) → `session.submit_video(encoded)` (`:3468`).
- `media.rs:1521-1547`: crea `LinuxGpuFrameProducer::new(8)` y lanza `opennow-embedded-linux-frame-publisher` → `run_embedded_linux_monitor` (`:3574-3680`).
- `media.rs:3605`: `session.try_recv_latest_frame()` → `DecodedVideoFrame` **sin conversión** (`session.rs:464-466`, `:833`).
- `media.rs:3652-3662`: **punto de construcción y publicación**:
  ```rust
  let published = if lease.context().api == crate::GraphicsApi::Opengl {
      opennow_streamer_platform_linux::LinuxOpenGLFrame::new(decoded)
          .map(|frame| Arc::new(frame) as Arc<dyn crate::GraphicsFrame>)
          .map_err(|error| error.to_string())
  } else {
      producer.frame(decoded) ...
  };
  ```
  `LinuxOpenGLFrame::new` es llamado **solo** en `media.rs:3654` (único productor en todo el repo).
- `media.rs:3663-3678`: si falla, emite `MediaFeedback::OutputError { message }` (`:3676`).
- `.../opennow-streamer-core/src/lib.rs:2997-3003`: `OutputError` → evento JSON `{"event":"output-error","code":"media-output-error","message": message}` e invalida la presentación; `.../webrtc/mod.rs:659` devuelve `Failure { code: "media-output-error", message }`. El prefijo `"invalid media format: "` viene de `.../platform-linux/src/error.rs:42` (`#[error("invalid media format: {0}")]`). `opennow-qt/qml/state/ShellStore.qml:4071-4072` contabiliza `outputErrorCount`.

### 1.7 Decodificadores Linux (`platform-linux/src/session.rs` y `video/`)

- `session.rs:1573-1618`: `decoder_order`:
  - `Automatic` (`:1589-1595`): `Vulkan, Cuda, VaApi, V4l2, Ffmpeg`.
  - `VaApiOnly` (`:1614`): **solo** `[DecoderBackend::VaApi]` → no hay fallback a FFmpeg (`open_fallback_decoder`, `:1560-1571`).
- `session.rs:1620-1694` (`open_decoder`), rama `DecoderBackend::VaApi` (`:1659-1692`):
  - Si `codec != H264 || pixel_format == P010 || color_transfer != Sdr` → `FfmpegDecoder::open(..., FfmpegMode::Vaapi)` (`:1660-1670`).
  - **Si `codec == H264` y `Nv12`/`Sdr` (nuestro caso) y feature `vaapi` activa → `crate::video::open_vaapi(format)` (`:1680-1683`)** → `video/mod.rs:124-127` → `video/vaapi.rs:259-279` (`VaApiDecoder`, cros-codecs `vaapi_h264`).
- `session.rs:648-928`: `run_video_worker` llama `decode_frame`/`poll_decoder` (`:810-813`), propaga `FormatChanged` (`:827-830`) y encola los `DecodedVideoFrame` tal cual (`enqueue_frames`, `:833`).
- `video/ffmpeg.rs` (`FfmpegDecoder`): `open_internal` (`:144-415`), `decode` (`:1385-1397`), `convert_frame` (`:512-787`); `vaapi_device_policy` (`:90-109`) → `VaapiDevicePolicy::ExplicitDrm` para `(Vaapi, H264, Nv12)` (`:96-98`), verifica `drm_h264_supported()` sobre `/dev/dri/renderD128` (`:245-258`) y usa `av_hwdevice_ctx_create(..., AV_HWDEVICE_TYPE_VAAPI, "/dev/dri/renderD128", ...)` (`:307-313`).

## 2. Anatomía exacta del error `"OpenGL presentation requires two or three 4:2:0 planes"`

`native/opennow-streamer/crates/opennow-streamer-platform-linux/src/opengl_frame.rs:24-45`:

1. `frame.validate()?` (`:25`) → `DecodedVideoFrame::validate` (`format.rs:486-557`). **Crítico**: si `self.vulkan.is_some()` (`:488-491`) o `self.dmabuf.is_some()` (`:492-495`), `validate()` **retorna `Ok(())` inmediatamente sin inspeccionar `self.planes`**. Por tanto un frame GPU-only con `planes: Vec::new()` pasa la validación.
2. `frame.format.color_transfer != ColorTransfer::Sdr` → `"OpenGL presentation requires 8-bit 4:2:0 SDR frames"` (`:26-30`).
3. `!matches!(frame.format.pixel_format, PixelFormat::Nv12 | PixelFormat::I420)` → `"OpenGL presentation requires NV12 or YUV420P planes"` (`:31-35`).
4. **`frame.planes.len() != 2 && frame.planes.len() != 3` → `"OpenGL presentation requires two or three 4:2:0 planes"`** (`:36-40`). Es el mensaje observado, así que el frame que entra en `LinuxOpenGLFrame::new` tiene `color_transfer == Sdr`, `pixel_format ∈ {Nv12, I420}` y **`planes.len() ∉ {2,3}`**, casi con total seguridad `0`.

Rutas que producen ese frame (`DecodedVideoFrame` en `format.rs:476-483`):

| Productor | `planes` | `dmabuf` / `vulkan` | `format.pixel_format` |
| --- | --- | --- | --- |
| `video/vaapi.rs:330-343` (`VaApiDecoder`, cros-codecs) | **`Vec::new()`** (`:338`) | `Some(dmabuf)` (`:339`), construido desde DRM-PRIME `export_prime()` (`:61-109`, `:303-329`) | `Nv12` fijo (`:334`), SDR (`open` `:261-268` lo exige) |
| `video/ffmpeg.rs:1373-1381` (`drm_frame` ← `map_hardware_frame_to_dmabuf` `:1183-1227`) | `Vec::new()` (`:1375`) | `Some(dmabuf)` (`:1376`) | `decoded_hardware_pixel_format()` `:1647-1659`: `Nv12`/`P010`/`Nv24`/`P410` |
| `video/ffmpeg.rs:929-936` (`map_vulkan_frame_direct`) | `Vec::new()` (`:931`) | `Some(vulkan)` (`:933`) | `decoded_hardware_pixel_format()` |
| `video/v4l2.rs` / `video/mediacodec.rs` (fuera de esta sesión) | GPU-only | `dmabuf` | `Nv12` |
| `video/ffmpeg.rs:780-786` (CPU tras `av_hwframe_transfer_data` + `direct_cpu_planes`) | 2 (`Nv12`) o 3 (`I420` con `opengl_planar_requested()` `:1018-1022`) | `None`, `None` | `Nv12` (`:768`) |
| `video/ffmpeg.rs:724-763` (swscale) | 2 (`tight_nv12_planes`, `:1063-1070`) | `None` | `Nv12` |

Otros formatos que **no** darían este mensaje sino uno anterior: `P010`/`Nv24`/`P410`/`Bgra8`/`Rgba8` fallan en `:31-35`, `ColorTransfer::Pq|Hlg` falla en `:26-30` (y `StreamFormat::validate`, `format.rs:123-128`, exige 10-bit para HDR). Un `Nv12` CPU mal construido fallaría antes en `DecodedVideoFrame::validate` (`format.rs:504-523`), no en `opengl_frame.rs:36`.

## 3. Por qué el commit `1636f5a` (omitir DMA-BUF en `ffmpeg.rs`) NO resolvió el error

**Causa raíz: para H.264 8-bit 4:2:0 SDR el flujo NO pasa por `FfmpegDecoder`, sino por el decoder nativo cros-codecs VA-API `VaApiDecoder`.**

Cadena demostrada:

1. `ApplicationStartup.cpp:149` fija `OPENNOW_NATIVE_VIDEO_BACKEND=vaapi`, que `core/streamer.rs:1157-1162` y `settings_rpc.rs:30-37` propagan como `"vaapi"`.
2. `linux_backend.rs:126-173,249-316` selecciona `DecoderPreference::VaApiOnly` (no `HardwareOnly`, porque `requested="vaapi"` no coincide con `"auto"|"hardware"` en `:294-298`).
3. `media.rs:1419-1444` construye `StreamFormat::video_default` → `Nv12`, `Sdr`, `Bt709`, `Limited` (`format.rs:104-117`), sin HDR.
4. `session.rs:1614` → `decoder_order(VaApiOnly) = &[DecoderBackend::VaApi]`, sin fallback a `Ffmpeg`.
5. `session.rs:1659-1692`: la condición de desvío a `FfmpegDecoder::open(..., FfmpegMode::Vaapi)` es `codec != H264 || pixel_format == P010 || color_transfer != Sdr` (`:1661-1664`), **falsa** en este caso. Con `--features linux-ffmpeg,linux-vaapi` (`NativeRuntime.cmake:142-145`) se ejecuta `:1682` → `video/vaapi.rs:259` → `VaApiDecoder`.
6. `video/vaapi.rs:330-343` emite `DecodedVideoFrame` con **`planes: Vec::new()`** y `dmabuf: Some(...)`; `VaFrame::map()` devuelve explícitamente `"VA-API zero-copy frames are not CPU mappable"` (`vaapi.rs:197-199`), así que nunca hay planes CPU.
7. `run_embedded_linux_monitor` (`media.rs:3653-3656`) ve `GraphicsApi::Opengl` y entrega ese frame directamente a `LinuxOpenGLFrame::new`, que falla en `opengl_frame.rs:36-40` → `OutputError` → `media-output-error`.

Por tanto el diff de `1636f5a` (`ffmpeg.rs:594-597` y `:678-686`) es **código muerto en esta configuración**: `FfmpegDecoder::convert_frame` jamás se ejecuta. Tampoco intervienen `vaapi_cpu_transfer_allowed` (`ffmpeg.rs:1683-1685`), `selected_hardware` (`:574-577`) ni `allow_cpu_conversion` (`:592`) porque no hay frame FFmpeg. La única forma de que `ffmpeg.rs` se ejecutaría sería: `H265`/`AV1`, `P010`, HDR, o forzar `DecoderBackend::Ffmpeg` (backend `software`), y aun así `1636f5a` solo activa el transfer cuando `OPENNOW_LINUX_GRAPHICS_API=="opengl"` (`ffmpeg.rs:1013-1015`), lo cual sí está puesto por `ApplicationStartup.cpp:148`.

Nota adicional: `media.rs`/`session.rs` no consultan `OPENNOW_LINUX_GRAPHICS_API` en ningún punto; el único consumidor Rust de esa variable es `ffmpeg.rs:1014,1018`. La decisión OpenGL se toma en Qt (`ApplicationStartup.cpp:146-148`) y en `media.rs:3653` (`lease.context().api == GraphicsApi::Opengl`), pero **no se propaga a la selección de decoder**.

## 4. Puntos de ruptura ordenados, evidencia y propuestas (sin implementar)

| # | Punto de ruptura | Evidencia que lo confirma |
| --- | --- | --- |
| B1 | `ApplicationStartup.cpp:146-151` activa OpenGL + `OPENNOW_NATIVE_VIDEO_BACKEND=vaapi` | Log `"Linux graphics API: OpenGL 3.3; video backend: VA-API DRM (i965)..."` y `QSG_RHI_BACKEND=opengl`. |
| B2 | `core/streamer.rs:1157-1182` + `linux_backend.rs:126-173,249-316` eligen `VaApiOnly` | `nativeVideoBackend=vaapi` en `settings.get`; `select_embedded_video_path` devuelve `Hardware(VaApiOnly)`; `videoBackends` solo `vaapi` disponible. |
| B3 | `session.rs:1659-1683` abre `VaApiDecoder` en vez de `FfmpegMode::Vaapi` | En `native-streamer.log` **no** aparece `"VA-API DRM opened /dev/dri/renderD128 (LIBVA_DRIVER_NAME=i965) for H.264 VLD"` (`ffmpeg.rs:253-256`) ni `"VA-API DRM: OpenGL planar presentation; downloading decoded frames..."` (`ffmpeg.rs:682-684`); sí aparece el vendor de `VaApiDecoder::probe()` (`vaapi.rs:252-256`). |
| B4 | `video/vaapi.rs:330-343` publica `planes=[]`, `dmabuf=Some` | `BackendEvent::FormatChanged` con `Nv12`, y `OutputError` exacto de `opengl_frame.rs:38` en cada frame → `media-output-error` (`core/lib.rs:2997-3003`). |
| B5 | `media.rs:3653-3656` no convierte GPU→CPU antes de `LinuxOpenGLFrame::new` | El error se repite por frame sin que se haya emitido nunca `PlaybackStarted` (`media.rs:3668-3672`). |
| B6 (secundario) | Si se forzara `FfmpegMode::Vaapi`, `vaapi_device_policy` → `ExplicitDrm` (`ffmpeg.rs:96-98,245-258`) y `opengl_planar_requested()` (`:1013-1015`) | Log `"VA-API DRM opened ..."` + `"VA-API DRM: OpenGL planar presentation..."`; si `drm_h264_supported()` falla, `"VA-API DRM H.264 VLD unavailable on /dev/dri/renderD128"` y `DecoderPreference::VaApiOnly` no tiene fallback. |

Propuestas concretas (a implementar en su momento, no aquí):

- **P1 (mínima, conserva VA-API DRM + shader OpenGL 3.3):** en `session.rs:1659-1692`, cuando `OPENNOW_LINUX_GRAPHICS_API=opengl` y `codec == H264 && Nv12 && Sdr`, abrir `FfmpegDecoder::open(config.codec, format, FfmpegMode::Vaapi)` en lugar de `open_vaapi(format)`. Usa `vaapi_device_policy` → `ExplicitDrm` (`ffmpeg.rs:96-98,245-258`) sobre `/dev/dri/renderD128` y, con `1636f5a`, descarga a CPU NV12/I420 vía `av_hwframe_transfer_data` (`ffmpeg.rs:688-710`) + `direct_cpu_planes`/`planar_yuv420p_planes` (`:1017-1042`), produciendo 2 o 3 planos CPU compatibles con `LinuxOpenGLFrame::new` y `OpenGLYuvRenderer`. Mantener `LIBVA_DRIVER_NAME=i965` y `libva`/`libva-drm`.
- **P2 (alternativa en el productor, sin cambiar la selección de decoder):** en `media.rs:3653`, si `api == Opengl` y el `DecodedVideoFrame` llega con `dmabuf.is_some()`/`planes.is_empty()`, realizar una conversión explícita y acotada a CPU NV12 antes de `LinuxOpenGLFrame::new`: para `VaApiDecoder` hace falta añadir un método de download (p. ej. `vaGetImage` sobre el `VASurfaceID` en `video/vaapi.rs:150-157` → `FramePlane` NV12/I420), ya que `VaFrame::map()` no es mapeable (`vaapi.rs:197-199`). Esto preserva `VaApiDecoder` (cros-codecs) y el shader 330, a costa de un readback por frame.
- **P3 (refuerzo de contrato):** hacer que `LinuxOpenGLFrame::new` valide explícitamente `dmabuf.is_none() && vulkan.is_none()` antes de comprobar `planes.len()`, y que `select_embedded_video_path`/`spawn_embedded_linux` tengan en cuenta `OPENNOW_LINUX_GRAPHICS_API=opengl` para no seleccionar un backend que solo emite frames GPU-only. Así el fallo sería diagnósticable en el arranque y no por frame.
- **P4 (ruta zero-copy futura, no necesaria para desbloquear):** importar el DMA-BUF de `vaapi.rs` vía `EGL_EXT_image_dma_buf_import` + `glEGLImageTargetTexture2DOES` (o `GL_EXT_memory_object_fd`) en `OpenGLYuvRenderer`, comprobando modificador lineal/`i965`; evita el readback CPU pero añade complejidad de sincronización DRM/GL.

## 5. Riesgos colaterales

- **Metadatos de color:** `OpenGLYuvRenderer.cpp:182-189` toma `color_matrix` y `color_range` de `GraphicsVideoPlanes` (`graphics.rs:234-242`, originados en `decoded_metadata`, `ffmpeg.rs:1690-1736`, con fallback a negociados `:1738-1749`), pero **ignora `ChromaLocation`** y usa siempre `u_chroma_offset = (0.5/width, 0.0)` (`OpenGLYuvRenderer.cpp:188-189`), mientras `format.rs:91-102` define `chroma_offset(coded_height)` con `TopLeft`/`Center`/`Left`. Con `VaApiDecoder` se fija `ChromaLocation::Left` (`vaapi.rs:335`) y `stride = align(align(coded_width,16),64)` (`vaapi.rs:121-125`) sobre `coded_resolution` (p. ej. 1088 filas para 1080p), por lo que cualquier futura ruta que pase UV sin recolocar al coded height desplazará la croma. `OpenGLYuvRenderer.cpp:143-152` ya recibe planos empaquetados con stride real (`pack_plane`, `ffmpeg.rs:1087-1111`), lo que mitiga el padding en P1.
- **Strides / padding:** `uploadPlane` comprueba `source.stride >= width` y `source.rows >= height` (`OpenGLYuvRenderer.cpp:91-94`) y usa `GL_UNPACK_ROW_LENGTH=source.stride` (`:113`), correcto para planos con padding; pero `glTexImage2D` crea la textura con `width`/`height` lógicos (`:102-105`), por lo que `stride > width` se maneja solo en el upload. Si en P2 se entregan planes sin empaquetar (stride de VA-API alineado a 64, `vaapi.rs:124`), `pack_plane` debe copiar fila a fila; de lo contrario la croma y la luma se desalinean.
- **`QRhi::OpenGLES2 createFrom(GLuint)`:** `StreamVideoTextureRenderer.h:143-158` envuelve un `GLuint` de `OpenGLYuvRenderer::render` como `QRhiTexture::NativeTexture` de una textura `RGBA8`. QRhi OpenGL asume que la textura reside en el mismo contexto/share group que `QOpenGLContext::currentContext()` (`OpenGLYuvRenderer.cpp:122-123`) y puede tomar posesión o recrear la textura al cambiar de slot (`m_imports[slot]`, `:145-158`); hay que validar que `createFrom` no borre el `GLuint` exportado ni rompa el FBO en recreaciones de superficie/resize.
- **Sincronización GL/QRhi:** `prepareNativeFrame` abre `ExternalCommandScope(commandBuffer)` (`NativeStreamRenderCallback.cpp:304`), dentro del cual `OpenGLYuvRenderer::render` cambia estado GL (FBO, viewport, `GL_UNPACK_*`, programa, texturas activas) y restaura FBO 0 y programa 0 (`:164-194`), pero **no restaura `GL_ACTIVE_TEXTURE`, `GL_UNPACK_ALIGNMENT` ni VAO previos de QRhi**; y `ExternalCommandScope` exige restaurar el estado GL antes de cerrarlo. El frame se libera solo tras el render (`:351`, `:361`), por lo que el readback CPU y el `glTexSubImage2D` deben completarse antes de que QRhi samplee la textura importada. Con P1, `av_hwframe_transfer_data` ocurre en el hilo `opennow-embedded-linux-frame-publisher` (`media.rs:1526`), no en el render thread, y `LinuxOpenGLFrame` mantiene `Arc<[u8]>` vivo (`format.rs:188`, `graphics.rs:245-250`) hasta `releaseFrame`.
- **Rendimiento en Celeron 847 (2 núcleos, i965 Gen6):** `FfmpegMode::Vaapi` usa `thread_count = 1` (`ffmpeg.rs:220-222`); `av_hwframe_transfer_data` copia ~3 MiB/frame NV12 a 1080p60 (~186 MB/s) y `glTexSubImage2D` sube otros ~3 MiB/frame, más un pass de shader 330 + FBO y el pass QRhi de la escena. En i965 esto puede ser el cuello de botella; hay que medir con `DecodeTimings` (`media.rs:3613-3643`) y `outputErrorCount`, aprovechando el descarte de frames más antiguos de `try_recv_latest_frame` (`media.rs:3605`) y el `LinuxGpuFrameProducer::new(8)` (`:1521`) que queda sin uso en la rama OpenGL. El camino P4 (DMA-BUF → EGLImage) es el único que evita las dos copias.
