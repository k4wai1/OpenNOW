# 00 — Informe técnico del código actual (OpenNOW v1.0.8)

- Repositorio: `/home/luis/local-build/OpenNOW`
- Checkout: `v1.0.8`, rama local `stable/1.0.8-musl-void`, commit `6099270dca3e9b0f59b9f889c0666d3f0e9adca8` (2026-12-16)
- Alcance: **solo lectura y documentación**. No se ha compilado, instalado ni modificado código fuente; el único archivo escrito es este informe.
- Objetivo de planificación: (a) sustituir Vulkan por OpenGL 3.3 en Linux y (b) compilar directamente en Void Linux musl x86_64 sin capa glibc.
- Documentos complementarios ya presentes en `specs/`: `01-vulkan-a-opengl.md`, `02-build-directo-musl-void.md`. Este informe corrige y amplía sus referencias con líneas exactas del código.

---

## 1. Arquitectura de directorios y enlazado del streamer nativo

### 1.1 Mapa de directorios

| Ruta | Contenido y evidencia |
| --- | --- |
| `AGENTS.md` | Gobierno del repo: producto activo = Qt 6 + `native/opennow-core` + `native/opennow-streamer`; Electron fuera de alcance (`AGENTS.md:12-24`). Mapa de módulos C++ (`:41-64`), QML (`:66-94`), build CMake (`:96-108`), contratos (`:166-177`), comandos de build/check (`:200-225`). |
| `README.md` | Arquitectura general: Qt/QML + Rust core en proceso separado por JSON versionado + streamer nativo in-process por C ABI (`README.md:39-45`, `:133-145`), build desde fuente (`:147-167`), mapa de repo (`:183-193`). |
| `package.json` | Workspace **solo de herramientas del repositorio**, no runtime: Node >= 22.22 (`package.json:5-7`); scripts `qt:configure`/`qt:build`/`qt:test`/`qt:package`, `native:check`/`native:build`, `locales:check` (`package.json:8-21`). CMake invoca `cargo` directamente, no npm. |
| `opennow-qt/` | App Qt Quick de escritorio: `src/` (C++), `qml/` (módulo `OpenNOW`), `cmake/`, `shaders/`, `res/`, `packaging/`, `tests/`, `protocols/` (`AGENTS.md:28-30`, `:41-64`, `:96-108`; `opennow-qt/README.md:1-12`). |
| `native/opennow-core/` | Rust: ajustes, credenciales, sesiones GFN/CloudMatch, catálogo, diagnóstico y actualizaciones; se ejecuta como **proceso separado** (`AGENTS.md:31-32`, `README.md:135-138`). |
| `native/opennow-streamer/` | Workspace Rust in-process: protocol, transport, media, plataformas, engine y C FFI (`AGENTS.md:33-34`, `native/opennow-streamer/README.md:7-37`). |
| `scripts/` | Utilidades de repo (no empaquetadas): `check-translations.mjs`/`.test.mjs`, `check-keyboard-layouts.test.mjs`, `generate-keyboard-maps.py`, `audit-gfn-archive.py`, `capture-qt-{onboarding,settings,stream-stats}.sh`, `check-mediacodec-bridge.sh`. Los scripts de captura lanzan el binario con `QT_QPA_PLATFORM=xcb` y `QSG_RHI_BACKEND=opengl` (`scripts/capture-qt-onboarding.sh:25`, `scripts/capture-qt-stream-stats.sh:23`, `scripts/capture-qt-settings.sh`); ver §2.3 sobre la precedencia de `setGraphicsApi`. |
| `docs/` | Especificaciones, protocolos, aceptación y comparativa de streamers; claves: `docs/linux-video-backends.md`, `docs/linux-vulkan-acceptance.md`, `docs/core-protocol.md`, `docs/qt-acceptance.md`, `docs/droiddeck-hardware-decoding.md`, `docs/qt-sdk-linux-qualification.md`. |
| `.github/` | Workflows, actions y scripts de CI/empaquetado (Ubuntu 24.04 / glibc 2.39). |

### 1.2 Cómo se enlaza el streamer nativo en la app Qt

No hay qmake ni `build.rs` en `opennow-qt`; **CMake orquesta Cargo** y enlaza el `cdylib` resultante como biblioteca importada:

1. **Frontera C ABI**: `native/opennow-streamer/crates/opennow-streamer-ffi/include/opennow_streamer_ffi.h`
   - `OPENNOW_STREAMER_FFI_ABI_VERSION 18u` (`:12`), `OPENNOW_STREAMER_GRAPHICS_CONTEXT_VERSION 3u` (`:34`), `OPENNOW_STREAMER_RENDER_COMMAND_VERSION 3u` (`:35`), `OPENNOW_STREAMER_VULKAN_DEVICE_INFO_VERSION 1u` (`:33`).
   - Constantes gráficas: `GRAPHICS_API_D3D11=1`, `VULKAN=2`, `METAL=3` (`:37-39`); capacidades `CAP_VULKAN_DMABUF_IMPORT=1`, `CAP_VULKAN_DMABUF_BUFFER_IMPORT=2` (`:40-41`). **No existe `GRAPHICS_API_OPENGL`.**
   - `OpenNowStreamerConfig` con `const OpenNowStreamerVulkanDevice *vulkan_device` (`:144-159`); `OpenNowStreamerGraphicsContext` con `instance/physical_device/device/queue/queue_family_index/enabled_capabilities` (`:173-183`).
   - API de dispositivo compartido: `opennow_streamer_vulkan_device_create/info/destroy` (`:329-337`); `opennow_streamer_set_graphics_context` (`:438`), `acquire_latest_frame`, `record_frame`, `release_frame`, `scene_graph_shutdown`.
   - Documentación de contrato y lifecycle: `native/opennow-streamer/crates/opennow-streamer-ffi/README.md:301-364`, `:329-339`; `docs/qt-native-streamer-ffi.md:1-6` (eventos sobre ABI 13, sin cambio de layout).

2. **Wrapper C++**: `opennow-qt/src/streaming/NativeStreamRuntime.cpp:233-272` inyecta la tabla de punteros de función FFI (`opennow_streamer_create`, `set_graphics_context`, `acquire_latest_frame`, `record_frame`, `release_frame`, `scene_graph_shutdown`, …) y recibe `const OpenNowStreamerVulkanDevice *` (`:234`, `:271`); lo pasa a `config.vulkan_device` en `:591`. Expuesto a QML como context property `NativeStreamRuntime` en `opennow-qt/src/app/ApplicationStartup.cpp:381-384`.

3. **Integración CMake/Cargo**: `opennow-qt/cmake/NativeRuntime.cmake`
   - `opennow-core` se compila con Cargo y se copia junto al ejecutable (`:22-44`); `opennow-license-notices` genera avisos exactos de dependencias Rust (`:46-83`); `opennow-update-helper` (`:189-209`).
   - `opennow-streamer-ffi`: `cargo build --package opennow-streamer-ffi --lib --release` (`:278-302`), con features Linux `--features linux-ffmpeg-bundled,linux-vaapi` (o `linux-ffmpeg,linux-vaapi` en FreeBSD, `:135-160`) y `hardware-only` si `-DNO_SOFT_RENDERING=ON` (`:149-151`). Siempre perfil release (`:130-133`).
   - `add_library(opennow-streamer-ffi SHARED IMPORTED GLOBAL)` con `INTERFACE_INCLUDE_DIRECTORIES` apuntando a `crates/opennow-streamer-ffi/include` (`:379-391`), `target_link_libraries(opennow-qt PRIVATE opennow-streamer-ffi)` (`:392`), copia al directorio del ejecutable en POST_BUILD y target `opennow-streamer-ffi-deploy` (`:394-409`).
   - RPATH `$ORIGIN` en build (`:413-415`) y `$ORIGIN/<relación lib>` en install (`cmake/Packaging.cmake:1-5`).
   - El binario standalone `opennow-streamer` también se compila y distribuye porque `opennow-core` lo usa para el probe de capacidades (`:339-378`); **no es el presentador de la app Qt**.
   - `opennow_streamer_ffi` es `cdylib + rlib` (`crates/opennow-streamer-ffi/Cargo.toml:8-16`); su `build.rs:1-15` fija `-Wl,-soname,libopennow_streamer_ffi.so` en Linux/FreeBSD.

4. **CMake principal**: `opennow-qt/CMakeLists.txt:1-125`
   - `project(OpenNOWQt VERSION 1.0.8 LANGUAGES CXX)` (`:10`), C++20 (`:15-17`), `qt_standard_project_setup(REQUIRES 6.8)` (`:60`).
   - `find_package(Qt6 6.8 REQUIRED COMPONENTS Quick QuickControls2 Gui Network Multimedia Test ShaderTools)` (`:29`), `Qt6::GuiPrivate` y `Qt6::QuickPrivate` obligatorios (`:33-41`), `SDL3 REQUIRED CONFIG` (`:42`), `Vulkan REQUIRED` en Linux/FreeBSD (`:44-46`), `CARGO_EXECUTABLE` (`:54`).
   - Link (`CMakeLists.txt:87-102`): `Qt6::Quick`, `QuickControls2`, `GuiPrivate`, `QuickPrivate`, `Network`, `Multimedia`, `SDL3::SDL3`, `Vulkan::Vulkan` (Linux/FreeBSD); `opennow-platform-input` y `opennow-platform-hdr` (`cmake/PlatformInput.cmake:1-47`, `cmake/PlatformHdr.cmake:1-49`).
   - `OPENNOW_EMBEDDED_STREAMER` definido en `:110`; `include(cmake/NativeRuntime.cmake)` en `:115`; `include(cmake/Tests.cmake)` en `:123`; `include(cmake/Packaging.cmake)` en `:125`.
   - Fuentes compartidas app/tests y shaders: `cmake/Sources.cmake:18-57`, `cmake/Resources.cmake:15-34` (`qt_add_shaders`).

5. **Flujo por frame (Qt render thread)**: `StreamVideoItemRendering.cpp:39-68` (`StreamVideoNode::prepare`/`render`) → `NativeStreamRenderCallback.cpp:63-154` (contexto QRhi → FFI), `:186-389` (`acquire_latest_frame` → `record_frame` → `QRhiTexture::NativeTexture` → `m_textures.importFrame`), `:730-746` (dibujo) → `StreamVideoTextureRenderer.h:92-132` (`createFrom(native)`), `:280-287` (carga de `streamvideo.vert.qsb`/`streamvideo.frag.qsb`). La propiedad de los tokens y el orden de shutdown se documentan en `crates/opennow-streamer-ffi/README.md:329-339`.

---

## 2. Punto exacto donde se fuerza Vulkan y rutas de vídeo en Linux

### 2.1 Puntos exactos de imposición de Vulkan

| Archivo:línea | Qué hace |
| --- | --- |
| `opennow-qt/src/app/ApplicationStartup.cpp:133-141` | **Fuerza la API gráfica antes de crear `QGuiApplication`**: D3D11 en Windows, Metal en macOS, `QQuickWindow::setGraphicsApi(QSGRendererInterface::Vulkan)` en Linux y FreeBSD con `QT_CONFIG(vulkan)`. No consulta ninguna variable de override de API. |
| `ApplicationStartup.cpp:145-157` | Si `NO_SOFT_RENDERING`, exige `QT_CONFIG(vulkan)` + `<vulkan/vulkan.h>`. FreeBSD con Vulkan ausente aborta explícitamente (`:151-157`: «Qt's default OpenGL backend cannot present it»). |
| `ApplicationStartup.cpp:166-168` | Llama a `LinuxVulkanGraphics::requestDeviceExtensions()` antes de ventanas/dispositivos. |
| `ApplicationStartup.cpp:237-247` | Crea `LinuxVulkanGraphics::Device vulkanDevice` y llama `initialize()` solo si `graphicsApi() == Vulkan`; si falla, advierte que el vídeo Vulkan embebido no está disponible. |
| `ApplicationStartup.cpp:249-256` | Pasa `vulkanDevice.handle()` a `NativeStreamRuntime`. |
| `ApplicationStartup.cpp:416-448` | Antes de mostrar la ventana: con `NO_SOFT_RENDERING` exige `QSGRendererInterface::Vulkan` (`:418-421`) y valida que el dispositivo físico sea integrado/discreto/virtual, no CPU (`:422-435`, implementación en `LinuxVulkanGraphics.cpp:91-115`); luego `vulkanDevice.adopt(rootWindow)` (`:437-441`) o `adoptFallback` (`:442-447`). |
| `opennow-qt/src/streaming/rendering/LinuxVulkanGraphics.h:7` | Todo el archivo está guardado por `(Linux\|FreeBSD) && QT_CONFIG(vulkan) && __has_include(<vulkan/vulkan.h>)`. |
| `LinuxVulkanGraphics.h:60-80` | `extensionRequestInstalled`, `deviceExtensions()` y `requestDeviceExtensions()` inyectan 10 extensiones en `QT_VULKAN_DEVICE_EXTENSIONS`: `VK_KHR_external_memory`, `VK_KHR_external_memory_fd`, `VK_EXT_external_memory_dma_buf`, `VK_EXT_image_drm_format_modifier`, `VK_KHR_image_format_list`, `VK_KHR_bind_memory2`, `VK_KHR_get_memory_requirements2`, `VK_KHR_sampler_ycbcr_conversion`, `VK_KHR_maintenance1`, `VK_EXT_queue_family_foreign`. |
| `LinuxVulkanGraphics.h:82-177` | `dmabufImportContractGaps`, `hasDmabufImportContract`, `hasDmabufBufferImportContract`, `importContract` verifican Vulkan >= 1.1 (y 1.2 para promover `VK_KHR_image_format_list`), extensiones solicitadas **y** soportadas, y calculan `OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_IMPORT` / `_BUFFER_IMPORT`. |
| `LinuxVulkanGraphics.cpp:53-70` | `validInfo()` exige `api_version >= VK_API_VERSION_1_1`; `matchesContext()` exige `OPENNOW_STREAMER_GRAPHICS_API_VULKAN` e igualdad de instance/physical_device/device/queue/queue_family. |
| `LinuxVulkanGraphics.cpp:72-89` | `querySceneGraphDevice` exige `api == Vulkan` y `rhi->backend() == QRhi::Vulkan`. |
| `LinuxVulkanGraphics.cpp:117-152` | `initialize()` llama a `opennow_streamer_vulkan_device_create/info` y adopta `VkInstance` con `QVulkanInstance::setVkInstance`. |
| `LinuxVulkanGraphics.cpp:154-201` | `adopt()` exige `rendererInterface()->graphicsApi() == Vulkan`, usa `setVulkanInstance`, `supportsPresent`, `QQuickGraphicsDevice::fromDeviceObjects(...)`; `adoptFallback()` crea `QVulkanInstance` con `VK_EXT_swapchain_colorspace`; `prepareWaylandSurfaceTeardown()` (`:16-26`) para Wayland. |
| `NativeStreamRenderCallback.cpp:89-154` | `initialize()` conmuta sobre `rhi->backend()`: solo D3D11 (`:90-100`), Vulkan (`:101-132`), Metal (`:133-143`); **`default:` (`:144-146`) falla con «This graphics backend cannot present native video. Use Auto in Stream settings.»** En Vulkan comprueba `matchesContext` (`:113-122`) o el contrato `importContract` (`:124-128`), y llama `setGraphicsContext` (`:148-149`). |
| `NativeStreamRenderCallback.cpp:295-330`, `:371-376` | Obtiene `QRhiVulkanCommandBufferNativeHandles` y fija `texture.layout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL`. |
| `NativeStreamRenderCallback.cpp:343-348` | En `OPENNOW_STREAMER_GRAPHICS_UNSUPPORTED` muestra mensaje específico de Vulkan y sugiere `Software (CPU)`. |
| `opennow-qt/src/streaming/rendering/HdrOutput.cpp:51-52`, `:203-204` | HDR solo se adjunta si la API es D3D11/Vulkan/Metal y `rhi->backend()` es D3D11/Vulkan/Metal; OpenGL queda fuera del swapchain HDR. |
| `FrameGenerationBenchmark.cpp:84-133` | QRhi privado de capacidad: D3D11 / Metal / **Vulkan** (`QVulkanInstance` + `QRhi::Vulkan` en `:117-129`); sin rama OpenGL. |
| `StreamFsrUpscaler.h:33` | FSR solo habilitado para `QRhi::D3D11` y `QRhi::Vulkan`. |
| `AcceptanceProfiler.cpp:365` | Mapea `QSGRendererInterface::Vulkan` → `"vulkan"`. |
| `opennow-qt/CMakeLists.txt:44-46`, `:98-100`, `cmake/Tests.cmake:1205-1207`, `:1222-1224`, `:1240-1258` | `Vulkan::Vulkan` obligatorio en configure y en targets de tests `opennow-streamvideo-tests`, `opennow-nativeframegeneration-tests`, `opennow-linuxvulkangraphics-tests`. |
| `opennow-qt/tests/tst_embeddedorchestration.cpp:3215-3247` | Test de Ordenación de fuentes que **afirma literalmente** la presencia de `LinuxVulkanGraphics::Device vulkanDevice`, `m_instance.setVkInstance`, `QQuickGraphicsDevice::fromDeviceObjects` y el orden `m_instance.destroy() < m_api.destroy(m_device)`. Cualquier renombrado/eliminación requiere actualizar este test. |
| `opennow-qt/tests/tst_linuxvulkangraphics.cpp:161-220`, `:475-484`, `:549-551` | Pruebas de contrato DMA-BUF, adopción y `OPENNOW_TEST_VULKAN_VIDEO=1`. |
| `docs/linux-video-backends.md:3-5` | Documentación oficial: «On Intel systems, VA-API decoding can work without Vulkan Video decoding support. **The stream view still uses Vulkan for presentation; OpenGL is not an embedded streaming backend.**» |

**Observación sobre `QSG_RHI_BACKEND`**: `scripts/capture-qt-onboarding.sh:25` y `scripts/capture-qt-stream-stats.sh:23` pasan `QSG_RHI_BACKEND=opengl`, y `cmake/Tests.cmake:337,1449` usan `QSG_RHI_BACKEND=software` para tests offscreen. Sin embargo `ApplicationStartup.cpp:140` llama a `setGraphicsApi` explícitamente antes de crear la aplicación, por lo que en arranques reales la API Linux queda fijada a Vulkan; no existe en el código ninguna variable tipo `OPENNOW_LINUX_GRAPHICS_API` (solo aparece como propuesta en `specs/01-vulkan-a-opengl.md:33` y `specs/02-build-directo-musl-void.md:48,58`).

### 2.2 Rutas de renderizado/presentación de vídeo en Linux

#### A) Ruta embebida (producción Qt, sin ventana SDL ni proceso hijo)

Describe `README.md:140-145`, `native/opennow-streamer/README.md:39-49`, `crates/opennow-streamer-ffi/README.md:301-364` y `crates/opennow-streamer-platform-linux/README.md:23-35`:

1. Qt adopta el dispositivo Vulkan compartido creado por el FFI (`SharedVulkanDevice::create`, `vulkan_device.rs:369-414`, en `LinuxVulkanGraphics.cpp:117-175`) y presta los handles QRhi al runtime (`NativeStreamRenderCallback.cpp:80-154`).
2. El decoder publica un frame opaco en un mailbox de una ranura; Qt lo adquiere en su render thread y registra conversión/sincronización en el **mismo command buffer QRhi** (`NativeStreamRenderCallback.cpp:186-389`).
3. `LinuxProducer`/`frame_producer.rs:701-767` (`prepare`) decide la ruta del frame:

| Sub-ruta | Condición / implementación | Shaders / textura |
| --- | --- | --- |
| **Vulkan Video directo** | `frame.vulkan` (`VulkanVideoFrame`, `format.rs:292-308`); validado por `validate_direct_frame` y espera por timeline semaphores (`frame_producer.rs:720-740`, `:770-800`, `:1924-1948`); mapeado desde `AVVkFrame` en `video/ffmpeg.rs:760-860`. Copia a GPU snapshots inmutables (`platform-linux/README.md:35`). | `PreparedLinuxFrame::Vulkan`; conversión en el mismo command buffer. |
| **DMA-BUF (VA-API DRM-PRIME / V4L2)** | `dmabuf_import_route` (`frame_producer.rs:2050-2071`) exige `dmabuf_import_enabled` (o `_buffer_import_enabled` para SAND); `yuv_dmabuf_layout` (`:2073-2119`) solo NV12/P010, un solo objeto, formatos `NV12`/`P010` o dos capas `R8`+`GR88`/`R16`+`GR1616`; `import_nv12_dmabuf` (`:2137-2290`) crea `VkImage` con `VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT`, `VkImageDrmFormatModifierExplicitCreateInfoEXT` y `VK_QUEUE_FAMILY_FOREIGN_EXT`; variantes de plano separado en `:2389-2640` y `frame_producer/sand.rs`. | **Shaders Vulkan SPIR-V `#version 450`**: `shaders/nv12.vert` + `shaders/embedded_yuv.frag` (NV12→RGB con 8/10/16-bit, BT.601/709/2020 y rango limitado/full), embebidos con `include_bytes!("../shaders/nv12.vert.spv")` y `"../shaders/embedded_yuv.frag.spv"` (`frame_producer.rs:24-25`), pipeline creado en `:894-1022`. |
| **CPU NV12 explícito** | `DmaBufImportRoute::None` con 2 planos CPU, `PixelFormat::Nv12` y `ColorTransfer::Sdr` (`frame_producer.rs:750-762`); `upload_cpu_nv12` (`:1731-1760`) y buffer de upload (`:1681-1728`). Usado por `Software (CPU)` y por VA-API que no exporta DMA-BUF (`docs/linux-video-backends.md:7-18`). **Sin readback implícito**: si hay DMA-BUF sin contrato, falla con `ImportUnsupported` (`:2057-2069`, `:763-766`). | Misma conversión NV12→RGB en Vulkan, vía staging buffer. |

4. `NativeStreamRenderCallback.cpp:371-389` importa `recorded.resource` como `QRhiTexture::NativeTexture` (`createFrom`), con `VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL`, formatos `RGBA8`/`RGB10A2`/`RGBA16F` (`:349-356`). El pase escena usa los shaders compilados por Qt:
   - `opennow-qt/shaders/streamvideo.vert` + `streamvideo.frag` (`#version 440`, `GL_GOOGLE_include_directive`, `#include "hdrcolor.glsl"`; composición, dithering ordenado 8x8 para 10→8 bits en `:21-28`).
   - `opennow-qt/cmake/Resources.cmake:15-34` compila `streamvideo`, `hdroutput`, `framegen_*`, `fsr_easu.frag`, `fsr_rcas.frag` (`GLSL "440,410,310es" HLSL 50 MSL 12` en `:28`), `hdrchrome` a `.qsb` con `qt_add_shaders` (Qt ShaderTools).

#### B) Ruta nativa / externa (standalone de desarrollo y probe de `opennow-core`)

No es la ruta de la app empaquetada, pero es relevante para el inventario:
- `opennow-core/src/streamer.rs:1039-1089` lanza `opennow-streamer` con `OPENNOW_NATIVE_EXTERNAL_RENDERER=1`, `OPENNOW_NATIVE_INPUT_OWNER=native`, `OPENNOW_NATIVE_VIDEO_BACKEND=<backend>` para `hello`/capability probe (`:1091-1155`).
- `opennow-streamer-platform/src/output.rs:3142-3162` (`external_renderer_enabled`), `:1600-1659` (ventana SDL), `:478-588`.
- `opennow-streamer-platform-linux/src/presentation.rs`: `VulkanPresenter` (`:152-...`), swapchain `VK_KHR_swapchain` (`:307-326`, `:920-970`), shader `shaders/nv12.frag.spv` (`#version 450`, `:30`, `:1054`), `probe_vulkan()` (`:2036-2093`) con `VK_KHR_surface`, `VK_KHR_xlib_surface`, `VK_KHR_wayland_surface`.
- Si Vulkan WSI no está disponible: `output.rs:1911-1979` `present_linux_frame` sube NV12 a textura SDL (`PixelFormatEnum::NV12`), etiqueta `"Linux decoder/SDL NV12"` (`:1974-1980`); si ni decoder hardware hay, fallback `OpenH264/SDL` (`media.rs:3031-3052`, `linux_backend.rs:433-441`).

---

## 3. Backends de decodificación en Linux y selección configurable

### 3.1 Backends soportados y dónde se implementan

| Nombre de backend | Codecs | Implementación / evidencia |
| --- | --- | --- |
| `vulkan` (Vulkan Video) | H.264, H.265, AV1 | `video/ffmpeg.rs:34-46` (`AV_HWDEVICE_TYPE_VULKAN`), `:246-338`, `map_vulkan_frame_direct` `:760-860`; `vulkan_device.rs:369-414` (`SharedVulkanDevice::create`, `VK_KHR_swapchain`, WSI); sondas `capability.rs:109-117`; requiere features `ffmpeg` + `vulkan` (`platform-linux/Cargo.toml:10-24`). En embebido **solo** vía `vulkan_device` compartido (`media.rs:1463-1474`, `ffi/README.md:358`). |
| `cuda` / `nvdec` | H.264, H.265, AV1 | `video/ffmpeg.rs:44-45` (`AV_HWDEVICE_TYPE_CUDA`), `video/cuda_probe.rs:96-97` (`libcuda.so.1`, `libnvcuvid.so.1`), `capability.rs:118-120`. **Solo standalone**: transferencia CPU, sin import GPU embebido (`platform-linux/README.md:29`, `ffi/README.md:358`). |
| `vaapi` | H.264 nativo; P010 H.265/AV1 según sonda | Nativo `cros-codecs-extended` H.264 `video/vaapi.rs:5-10`, `:61-110` (`vaExportSurfaceHandle` con `VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2` → DMA-BUF), `:378-392`, `:485-491`; sonda de perfiles `video/vaapi_probe.rs:101-124` (`libva.so.2`, `libva-drm.so.2`); color `video/mod.rs:27`; FFmpeg VAAPI hwaccel con transferencia CPU en `video/ffmpeg.rs:89-118`, `:225-243`, `:575-624`. |
| `v4l2` | H.264 stateful M2M; `v4l2-request` H.264/H.265/AV1 (ARM) | `video/v4l2.rs`, `v4l2_ffi.rs`, `v4l2_request.rs`; sondas `capability.rs:59-68`, `:97-108`; `platform-linux/README.md:56` (V4L2 Request solo ARM64, FFmpeg 9.0 parcheado); DMA-BUF lineal/SAND (`frame_producer/sand.rs`). |
| `ffmpeg` / `software` | H.264, H.265, AV1 (CPU) | `video/ffmpeg.rs` FFmpeg software; `capability.rs:121-132`; solo `8bit_420` SDR (`docs/linux-video-backends.md:7-12`, `media.rs:1412-1418`, `native/opennow-core/src/streamer.rs:380-393`). |
| `openh264` | H.264 (CPU) | `crates/opennow-streamer-platform/Cargo.toml:22` (`openh264 = { version = "0.9.8", features = ["source"] }`), `media.rs:3031-3052`; **fallback de la ruta standalone**, no backend seleccionable para Qt. |
| `mediacodec` (opt-in) | H.264 8-bit 4:2:0 SDR ≤2560x1440 | Android/DroidDeck bridge: `linux_backend.rs:143-145`, `:175-247`, `docs/droiddeck-hardware-decoding.md:12` (`OPENNOW_NATIVE_VIDEO_BACKEND=mediacodec`), `OPENNOW_MEDIACODEC_SOCKET`. |

Orden de decoder en `crates/opennow-streamer-platform-linux/src/session.rs:1573-1618`: `Automatic = [Vulkan, Cuda, VaApi, V4l2, Ffmpeg]`; `HardwareOnly` igual sin Ffmpeg; `SoftwareOnly = [Ffmpeg]`; con `feature="hardware-only"` `Automatic` se reduce a `HardwareOnly` y `SoftwareOnly` a `[]` (`:1574-1586`). Las sondas reales de dispositivo están en `capability.rs:58-136`.

### 3.2 Dónde se seleccionan y opciones configurables

- **Setting persistido**: `settings.json` → `nativeVideoBackend`, por defecto `"auto"` (`native/opennow-core/src/settings.rs:448`, `:1419`). UI en `opennow-qt/qml/desktop/settings/pages/DesktopSettingsStreamPage.qml:367-376` y lista de opciones en `opennow-qt/qml/state/settings/SettingsState.qml:1113-1138`: en Linux ofrece `auto`, `vulkan`, `cuda`, `vaapi`, `v4l2`, `software`, habilitados/deshabilitados según `nativeRuntimeCapabilities.videoBackends[].available`; `software` se muestra con detalle «CPU decoding; 8-bit 4:2:0 SDR only» y `auto` con «Auto never falls back to software» (`DesktopSettingsStreamPage.qml:372`). También existe `decoderPreference` (`auto`/`hardware`/`software`).
- **Core (antes de CloudMatch)**: `native/opennow-core/src/streamer.rs:1157-1176` (`requested_embedded_backend` resuelve `nativeVideoBackend` o `decoderPreference=software`); `:380-414` filtra `videoBackends` y fuerza downgrade a `8bit_420`/SDR si se pidió software; `native/opennow-core/src/cloudmatch.rs:2069-2076` desactiva HDR si `nativeVideoBackend` es `software`/`ffmpeg` o `decoderPreference=software`.
- **Embedded streamer**: `crates/opennow-streamer-platform/src/runtime.rs:355-372` pasa `requested` a `linux_backend::select_embedded_video_path` (`linux_backend.rs:126-173`); si `auto`/`hardware` y el `SharedVulkanDevice` soporta el códec/formato/dimensiones → `VulkanOnly`; si no, `select_embedded_fallback` (`:249-316`) prueba **en orden** `cuda` → `vaapi` → `v4l2` (10-bit solo `vaapi`, HDR excluye `v4l2`), y si ninguno sirve cae a `Software` (`:308-315`) **sin fallback automático a software cuando `auto` hay hardware**; `select_embedded_software` (`:318-364`) exige `8bit_420` SDR y FFmpeg disponible.
- **Standalone / probe**: `linux_backend.rs:8` (`OPENNOW_NATIVE_VIDEO_BACKEND`), `:118-124` (`select_video_path`), `:366-442` (`select_video_path_for` mapea `vulkan`, `cuda|nvdec`, `vaapi`, `v4l2`, `software|ffmpeg`, `hardware`, `auto`), `:455-471` (`video_backends()`), `platform/src/lib.rs:98-135` (`apply_backend_policy`).
- **Política de build**: `-DNO_SOFT_RENDERING=ON` (`cmake/NativeRuntime.cmake:85-91`, `:149-151`) activa `hardware-only` en Cargo; `platform/src/lib.rs:77-82` define `HARDWARE_ONLY`; `opennow-qt/README.md:32-54` documenta que ninguna setting/env puede habilitar software en ese build y que Qt debe usar Vulkan en GPU física.
- **No existe** ninguna opción configurable de API gráfica (`opengl`/`vulkan`) en el código v1.0.8 ni en `settings.json`; solo `QSG_RHI_BACKEND` en scripts de captura (§2.1).

---

## 4. Sistema de build y asunciones glibc

### 4.1 Build de `opennow-qt` y `native/`

- **Comandos de desarrollo** (`AGENTS.md:202-210`, `package.json:9-15`, `opennow-qt/README.md:279-283`):
  `cmake -S opennow-qt -B build/opennow-qt -DCMAKE_BUILD_TYPE=Debug` → `cmake --build build/opennow-qt` → `ctest --test-dir build/opennow-qt --output-on-failure`.
- **Qt**: mínimo 6.8 (`CMakeLists.txt:29`; CI release usa **6.8.3** en `.github/workflows/qt-build.yml:262-271` y `qt-release-candidate.yml:36`; lane de calificación ARM64 usa **6.11.3** compilada desde fuente con `-xcb -feature-vulkan -feature-brotli -feature-ffmpeg -no-feature-gstreamer` en `.github/scripts/build-linux-arm64-qt-sdk.sh:66-72`). Requiere módulos `qtmultimedia`, `qtshadertools`, `qtwaylandcompositor` en CI y **headers privados** `Qt6::GuiPrivate`/`Qt6::QuickPrivate` (`CMakeLists.txt:33-41`). SDL3 3.2.30 construido con CMake (`.github/actions/sdl3/action.yml:63-68`, `.github/workflows/qt-build.yml:129`).
- **Cargo workspace `native/opennow-core`**: `Cargo.toml:1-55`, `rust-version = "1.88"` (`:6`), `dbus-secret-service` en Linux (`:40-41`), `reqwest` con `rustls` (`:23`). CMake lo invoca en `cmake/NativeRuntime.cmake:22-44` y `:189-209`.
- **Cargo workspace `native/opennow-streamer`**: `Cargo.toml:1-78`, `edition = "2024"`, `rust-version = "1.85"` (`:19-23`), `[patch.crates-io]` con `vendor/str0m`, `vendor/audiopus-sys`, `vendor/ffmpeg-sys-next`, `vendor/cros-codecs-extended` (`:71-78`). Features de `platform-linux/Cargo.toml:9-24`: `default = ["vulkan"]`, `hardware-only`, `vaapi` (`cros-codecs-extended`), `vulkan` (`ash`, `ash-window`, `raw-window-handle`), `ffmpeg`, `ffmpeg-bundled` (activa `ffmpeg-next/build`, `build-portable`, `build-nvdec`, `build-vulkan`, `build-vaapi`, `build-drm`). `platform/Cargo.toml:31-37` usa `sdl2` con `bundled, static-link` en Linux (no FreeBSD).
- **FFmpeg vendored**: `vendor/ffmpeg-sys-next/build.rs:131` (`FFMPEG_RELEASE = "9.0.3"`), `:640-652` (`--enable-static`, `--disable-shared`, `--enable-pthreads`, `--enable-pic`, `--disable-autodetect`, `--disable-programs`), `:782-784` (`--enable-vaapi`), `:800-807` (`--enable-ffnvcodec --enable-cuda --enable-cuvid --enable-nvdec`), `:865-875` (`--enable-vulkan`, `--enable-libdrm`, `--enable-libudev --enable-v4l2-request` en ARM64), `:889-907` (`./configure`), `:936-939` (`make -j`).
- **Dependencias pkg-config obligatorias en Linux** (`cmake/NativeRuntime.cmake:152-159`): `pkg_check_modules(OPENNOW_VAAPI REQUIRED libva libva-drm libdrm)` y para ARM64 `libdrm libudev`. `cmake/PlatformInput.cmake:24-47`: `wayland-client`, `wayland-protocols`, `wayland-scanner` (obligatorios incluso para X11). `cmake/PlatformHdr.cmake:24-49`: `wayland-client` + `wayland-scanner` opcionales.

### 4.2 Empaquetado Linux

| Formato | Archivos y líneas | Notas |
| --- | --- | --- |
| **AppImage** | `.github/actions/linux-package/action.yml:13-85`; `opennow-qt/packaging/appimage_updates.py`; `opennow-qt/packaging/opennow-vaapi-hook.sh:1-32`; `opennow-qt/packaging/verify_linux_package.py:44-55` | Usa `linuxdeploy` 1-alpha-20251107-1, `linuxdeploy-plugin-qt` 1-alpha-20250213-1 y `type2-runtime` 20251108 con SHA256 fijos (`:20-22`, `:31-44`). Excluye `libglib-2.0.so.0`, `libgobject-2.0.so.0`, `libgio-2.0.so.0`, `libgmodule-2.0.so.0` y `libva.so.*`/`libva-drm.so.*` (`:70-75`). El hook `opennow-vaapi-hook.sh` usa **`ldconfig -p`**, `libc6` y multiarch `x86_64-linux-gnu`/`aarch64-linux-gnu` (`:3-15`) para decidir entre libva del host o `usr/lib/libva-fallback`. |
| **DEB distribution** | `opennow-qt/CMakeLists.txt:146-169`; `cmake/Packaging.cmake:128-170` | `CPACK_GENERATOR DEB`, `CPACK_DEBIAN_PACKAGE_SHLIBDEPS TRUE`, `dpkg` depends `libqt6* (>= 6.8)`, `libsdl3-0`, `libva2`, `libva-drm2`, `pkexec` (`:166-167`). Requiere Qt/SDL3 del sistema (README.md:72). |
| **DEB bundled** | `opennow-qt/packaging/LinuxBundledDeb.cmake:1-48`; `verify_bundled_deb.sh:1-57`; `SelectLinuxWaylandPlugins.cmake` | Empaqueta `/opt/opennow/AppRun` con Qt/SDL3 privados; exige `dpkg-shlibdeps` (`:48`); el verificador corre **`docker run ... ubuntu:24.04`** con `apt-get`, `dpkg-query`, `dpkg-deb`, `ldd`, `useradd`, `runuser`, `xvfb-run` (`verify_bundled_deb.sh:7-11`, `:16-48`). |
| **Flatpak** | `opennow-qt/packaging/flatpak/io.github.opencloudgaming.OpenNOW.json:1-107`, `prepare_sources.py`, `README.md`; `.github/workflows/qt-flatpak.yml` | Runtime `org.kde.Platform 6.11`, SDK `org.kde.Sdk` + `rust-stable` + `llvm20`, SDL3 3.2.30, `CARGO_NET_OFFLINE=true`, `LIBCLANG_PATH=/usr/lib/sdk/llvm20/lib`, FFmpeg 9.0.3 (`OPENNOW_FFMPEG_ARCHIVE`). |
| **CI de dependencias** | `.github/actions/linux-dependencies/action.yml:13-46` | `apt-get install` de `clang libclang-dev libasound2-dev libdbus-1-dev libdrm-dev libgstreamer-plugins-*` `libpulse-dev libsecret-1-dev libva-dev libvulkan-dev libwayland-dev libx11-dev … mesa-vulkan-drivers make nasm pkg-config wayland-protocols xvfb` (+ `libudev-dev` en ARM64). |

### 4.3 Asunciones glibc explícitas en el repositorio

| Asunción | Evidencia |
| --- | --- |
| Loader y caché glibc (`ldconfig -p`, `libc6`, multiarch `x86_64-linux-gnu`/`aarch64-linux-gnu`) | `opennow-qt/packaging/opennow-vaapi-hook.sh:3-15`; `docs/linux-video-backends.md:41-79`; `opennow-qt/tests/test_vaapi_launcher.py:31-37,84-86`; `opennow-qt/README.md:94-103`. |
| Piso de símbolos `GLIBC_2.39` / `getconf GNU_LIBC_VERSION` | `.github/scripts/qualify-linux-arm64-qt-sdk.sh:15-19`; `.github/workflows/qt-sdk-linux-qualification.yml:35-37`; `opennow-qt/packaging/qt-sdk/verify_linux_arm64.py:7,61-78`; `opennow-qt/packaging/qt-sdk/linux_arm64_sdk_cache.py:49`; `opennow-qt/tests/test_qt_sdk_linux_arm64.py:43,86`. |
| Infraestructura Debian/Ubuntu + `docker` | `opennow-qt/packaging/verify_bundled_deb.sh:7-11`; `.github/actionlint.yaml:3-14` (`blacksmith-*-ubuntu-2404`); `.github/scripts/configure-ubuntu-apt.sh`, `prepare-ubuntu-apt-https.py`, `qualify-linux-arm64-qt-sdk.sh:17-19`; `.github/cmake/linux-arm64-cross.cmake:4-11` (`aarch64-linux-gnu-gcc`, `pkg-config` multiarch). |
| Targets Rust `*-unknown-linux-gnu` | `.github/workflows/qt-linux-arm64-cross.yml:38,88`; `.github/scripts/prepare-linux-arm64-cross.sh:76-82`; `opennow-qt/tests/test_hardware_only_build.py:89-92`; `platform-linux/README.md:52-53`. |
| Verificación con `readelf -d` / `ldd` / `dpkg-deb` | `verify_linux_package.py:64-72,123-130`; `verify_linux_arm64.py:61-78`; `verify_bundled_deb.sh:29-42`. |
| Runtime AppImage type2 +linuxdeploy (glibc host) | `.github/actions/linux-package/action.yml:20-44,62-77`. |

**No se encontró** en el código de la aplicación ninguna llamada a `gnu_get_libc_version`, `GLIBC_*` ni `patchelf`; tampoco `xbps` (solo aparecen en `specs/02-build-directo-musl-void.md`, escrito para documentar el entorno local), y `docker` solo en `verify_bundled_deb.sh` y archivos vendor. La dependencia real de glibc es **del toolchain y del ecosistema de paquetes/binarios precompilados**, no de símbolos de la app.

---

## 5. Inventario de dependencias de sistema y equivalentes Void musl

Columna «Evidencia» = ubicación en el código; «Equivalente Void» = paquete a verificar en `void-packages` (los nombres exactos deben confirmarse con `xbps-query -Rs`).

### 5.1 Build-time

| Dependencia | Evidencia | Equivalente Void musl |
| --- | --- | --- |
| CMake >= 3.24, C++20 | `CMakeLists.txt:1-17`, `AGENTS.md:216` | `cmake`, `gcc` (C++20), `musl-devel`, `pkgconf` |
| Qt >= 6.8: Quick, QuickControls2, Gui, Network, Multimedia, Test, ShaderTools, **GuiPrivate**, **QuickPrivate** | `CMakeLists.txt:29-41`; `opennow-qt/README.md:272-277` | `qt6-base-devel`, `qt6-quick-devel`, `qt6-quickcontrols2-devel`, `qt6-multimedia-devel`, `qt6-shadertools-devel`, `qt6-declarative-devel` (+ `QT_ENABLE_PRIVATE_API` / targets `Qt6GuiPrivate`, `Qt6QuickPrivate`; verificar si los paquetes exportan los targets privados o compilar Qt con `-feature-opengl -no-feature-vulkan`) |
| SDL3 (CMake config) | `CMakeLists.txt:42,47-53`; `.github/workflows/qt-build.yml:129` | `sdl3-devel` (musl) |
| `wayland-client`, `wayland-protocols`, `wayland-scanner` (obligatorios incluso en X11) | `cmake/PlatformInput.cmake:24-47`; `README.md:155-156` | `wayland-devel`, `wayland-protocols`, `libxkbcommon-devel` |
| `libva`, `libva-drm`, `libdrm` (pkg-config REQUIRED) | `cmake/NativeRuntime.cmake:152-153` | `libva-devel`, `libdrm-devel` |
| `libudev` (solo ARM64 V4L2 request) | `cmake/NativeRuntime.cmake:155-159` | `eudev-devel` (x86_64 no requerido) |
| Vulkan loader + headers (`find_package(Vulkan REQUIRED)`) | `CMakeLists.txt:44-46,98-100`; `NativeRuntime.cmake` features `vulkan` | `vulkan-loader-devel`, `vulkan-headers` — **deja de ser obligatorio si se completa la portación OpenGL (§6)** |
| Rust `cargo`/`rustc` >= 1.88 (core) / 1.85 (streamer) + target musl | `native/opennow-core/Cargo.toml:6`; `native/opennow-streamer/Cargo.toml:23`; `NativeRuntime.cmake:54` | `rust`, `cargo` o rustup + `rustup target add x86_64-unknown-linux-musl`; fijar `CARGO_BUILD_TARGET=x86_64-unknown-linux-musl`, `CC_x86_64_unknown_linux_musl`, `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER` |
| `libclang` (v4l2-sys / bindgen / cros-libva-extended / FFmpeg bindings) | `.github/actions/linux-dependencies/action.yml:16-17`; `platform-linux/README.md:39`; `flatpak json:57` | `clang-devel`, `libclang` |
| `nasm`, `make`, `pkg-config`, `git`, `perl`, `python3` (FFmpeg 9.0.3 bundled) | `platform-linux/README.md:39`; `.github/actions/linux-dependencies/action.yml:37-40` | `nasm`, `make`, `pkgconf`, `git`, `perl`, `python3` |
| Cabeceras X11/XCB (SDL2 bundled + Qt xcb + `x11-dl`) | `.github/actions/linux-dependencies/action.yml:28-35`; `platform/Cargo.toml:31-37,57-61` | `libX11-devel`, `libXext-devel`, `libXi-devel`, `libXcursor-devel`, `libXrandr-devel`, `libXfixes-devel`, `libXrender-devel`, `libXScrnSaver-devel`, `libxcb-devel` |
| D-Bus (secret service de `opennow-core`) | `native/opennow-core/Cargo.toml:40-41`; `.github/actions/linux-dependencies/action.yml:19,24` | `dbus-devel`, `libsecret-devel` |
| ALSA / Pulse / GStreamer (Qt Multimedia y SDL3 en CMake host) | `.github/actions/linux-dependencies/action.yml:18,21-23` | `alsa-lib-devel`, `libpulseaudio-devel`, `gstreamer1-devel`, `gst-plugins-base-devel`, `gst-plugins-good1-devel`, `gst-plugins-bad1-devel` |
| Copia/licencias/generación de iconos | `NativeRuntime.cmake:46-83`; `opennow-qt/packaging/` | `python3`, `Pillow` solo si se regeneran iconos |

### 5.2 Runtime

| Dependencia | Evidencia | Equivalente Void musl / nota |
| --- | --- | --- |
| `libvulkan.so.1` + ICD/DRI driver (`VK_KHR_surface`, swapchain, Video) | `presentation.rs:2036-2093`, `LinuxVulkanGraphics.h:63-67` | `vulkan-loader`, `mesa-vulkan-icd-*`, `mesa-dri-drivers`; **innecesario tras portación OpenGL** |
| `libva.so.2`, `libva-drm.so.2` + `i965_drv_video.so`/`radeonsi_drv_video.so` | `vaapi_probe.rs:103-105`, `docs/linux-video-backends.md:41-79` | `libva`, `libva-driver-intel` / `mesa-vaapi`, `/usr/lib/dri` (sin `LIBVA_DRIVERS_PATH` privado) |
| `libasound.so.2` / `libopus.so.0` (carga `dlopen`) | `audio.rs:181-182,507-508`; `audio_devices.rs:261-262` | `alsa-lib`, `opus` |
| `pw-cat`, `pw-dump` (audio PipeWire opcional) | `audio.rs:779-786`, `audio_devices.rs:81`; `native/opennow-streamer/README.md:92-97` | `pipewire`, `pipewire-utils` |
| `libcuda.so.1`, `libnvcuvid.so.1` (NVDEC opcional) | `video/cuda_probe.rs:96-97` | driver NVIDIA propietario (no en Void oficial) |
| Qt platform plugins (xcb / wayland), QML modules, `libSDL3.so.0` | `cmake/Packaging.cmake:166-167`; `qt-sdk/verify_linux_arm64.py:116-127` | `qt6-xcb`, `qt6-wayland`, `qt6-quick`, `qt6-multimedia`, `sdl3` |
| `pkexec` (update helper) | `cmake/Packaging.cmake:167` | `polkit` |
| `/dev/dri/renderD*`, `/dev/video*`, `/dev/media*` | `platform-linux/README.md:58`; `docs/linux-video-backends.md:29-31` | permisos de grupo `video`/`render` |

### 5.3 Puntos de fricción específicos para musl

1. **Rust target**: `CARGO_*` invocado desde `NativeRuntime.cmake:26,64,193,282,354` compila por defecto para el host; bajo Void musl el host ya es musl, pero conviene fijar `CARGO_BUILD_TARGET=x86_64-unknown-linux-musl` y linker `gcc` para evitar mezclar artefactos `gnu`. El target `x86_64-unknown-linux-musl` enlaza estáticamente libc (no introduce glibc).
2. **FFmpeg bundled (`ffmpeg-sys-next/build.rs`)**: usa `./configure` + `make` + `bindgen`/`libclang` (`:890-907`, `:936-939`); flags `--enable-static --disable-shared --enable-pic --disable-autodetect` (`:640-652`) son favorables a musl, pero `dlopen` de CUDA/VAAPI y los `AVDictionary` de `vulkan_device.rs:376-399` requieren verificación en musl.
3. **SDL2 bundled + `static-link`** (`platform/Cargo.toml:33`) compila C con el compilador musl del host; las cabeceras X11/Wayland de Void son válidas.
4. **cros-libva-extended** (`vendor/cros-codecs-extended/Cargo.toml:109-112`) genera bindings contra `libva.h` del host; Void provee `libva-devel` musl.
5. **Qt private headers**: `CMakeLists.txt:33-41` exige `Qt6::GuiPrivate`/`Qt6::QuickPrivate`; si los paquetes binarios de Void no los exportan, hay que compilar Qt 6.8+ desde fuente con `-feature-opengl` (y sin `-feature-vulkan` tras SPEC-01) manteniendo `QT_ENABLE_PRIVATE_API`.
6. **Verificadores glibc-dependientes**: `verify_linux_arm64.py` (piso `GLIBC_2.39`), `opennow-vaapi-hook.sh` (`ldconfig -p`/`libc6`), `verify_bundled_deb.sh` (`ubuntu:24.04`/`dpkg`), `LinuxBundledDeb.cmake` (`dpkg-shlibdeps`) son específicos de glibc/Debian; para instalación directa en Void musl no se usan AppImage/DEB, pero `verify_linux_package.py:58-88` (`readelf -d`, `ldd`, probes JSON) sí es reutilizable adaptando la comprobación de `libva.so.2`.

---

## 6. Mapa de impacto para la planificación

### (a) Sustituir Vulkan por OpenGL 3.3 en Linux

1. `opennow-qt/src/app/ApplicationStartup.cpp:133-141,145-157,166-168,237-247,249-256,416-448` — selección de `QSGRendererInterface::OpenGL`/`OpenGLRhi`, guard de `NO_SOFT_RENDERING` y adopción de contexto OpenGL/EGL.
2. `LinuxVulkanGraphics.{h,cpp}` + nuevo `LinuxOpenGLGraphics.{h,cpp}` — contrato `QOpenGLContext`/`QQuickGraphicsDevice::fromOpenGLContext`, versión >= 3.3, `GL_OES_EGL_image`, `EGL_EXT_image_dma_buf_import`, `validateHardwareRendering` sin `VkPhysicalDeviceType`. Registrado en `cmake/Sources.cmake:35-36` y `cmake/Tests.cmake:1217,1243-1244`.
3. `NativeStreamRenderCallback.cpp:89-154,295-330,343-348,371-376` — añadir rama `QRhi::OpenGL` y eliminar el rechazo por defecto; importación de textura GL sin `VK_IMAGE_LAYOUT_*`.
4. C ABI: `opennow_streamer_ffi.h:37-41,144-159,173-183` y `crates/opennow-streamer-ffi/src/lib.rs` — nuevo `GRAPHICS_API_OPENGL` o contrato EGL/GL (o más limpiamente: desacoplar decodificación y presenter, manteniendo una ruta CPU NV12 → `glTexSubImage2D`).
5. `crates/opennow-streamer-platform-linux/src/frame_producer.rs:701-767,2050-2290,2389-2640` y `shaders/{nv12.vert,embedded_yuv.frag,nv12.frag}` (`#version 450` + `.spv` embebidos en `:24-25` y `presentation.rs:30`) — sustituir import DMA-BUF Vulkan por EGLImage o CPU NV12; recompilar shaders a GLSL 330 core.
6. Shaders Qt `opennow-qt/shaders/*.{vert,frag,glsl}` y `cmake/Resources.cmake:15-34` — `#version 440` → 330 core (QRhi OpenGL 3.3) y revisar `HdrOutput.cpp:51-52,203-204`, `FrameGenerationBenchmark.cpp:84-133`, `StreamFsrUpscaler.h:33`, `HdrOutputPass.h`.
7. Build: `opennow-qt/CMakeLists.txt:44-46,98-100`, `cmake/Tests.cmake:1205-1207,1222-1224,1240-1258`, `tests/tst_linuxvulkangraphics.cpp`, `tests/tst_embeddedorchestration.cpp:3215-3247`, `tests/tst_nativeframegeneration.cpp:37,79`.
8. Documentación: `docs/linux-video-backends.md:3-18`, `docs/linux-vulkan-acceptance.md:1-103`, `opennow-qt/README.md:32-54`, `docs/qt-acceptance.md`.

### (b) Compilación directa en Void Linux musl x86_64

- Sin cambio de código estrictamente obligatorio si el toolchain y los paquetes `-devel` de Void son musl y Qt expone los private headers; fijar `CARGO_BUILD_TARGET`/linker y `PKG_CONFIG_PATH`/`CMAKE_PREFIX_PATH` al sysroot musl, y verificar `ffmpeg-sys-next`/`cros-libva-extended` bajo musl.
- Si se ejecuta SPEC-01 antes, `QT_CONFIG(vulkan)` puede desactivarse y desaparecen `find_package(Vulkan REQUIRED)` y `vulkan-loader`/ICD como requisitos, reduciendo el build musl a OpenGL/EGL + Mesa.
- No usar AppImage/DEB (`opennow-vaapi-hook.sh`, `LinuxBundledDeb.cmake`, `verify_bundled_deb.sh`): instalar con `CMAKE_INSTALL_PREFIX=$HOME/.local` y launcher directo a `$HOME/.local/bin/opennow-qt`, con RPATH `$ORIGIN/../lib` (`cmake/Packaging.cmake:1-5`).
