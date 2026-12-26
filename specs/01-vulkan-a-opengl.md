# SPEC-01: Sustituir Vulkan por OpenGL 3.3 en el renderizado de vídeo (Linux)

- Base estable: `v1.0.8` (rama local `stable/1.0.8-musl-void`, commit `6099270`).
- Informe de código de referencia: `specs/00-code-report.md`.
- Estado: **especificación local, sin compilar ni modificar código fuente**.
- Motivación: en hardware sin Vulkan (p. ej. Intel Gen6/i965, Mesa 26.2.8, OpenGL 3.3), la única opción Vulkan es Lavapipe (CPU). El AppImage usa `api=vulkan` + importación DMA-BUF del decodificador VA-API, y el vídeo sale verde. OpenGL 3.3 sobre i965 sí es acelerado por GPU.

## 1. Hechos verificados en el binario 1.0.8 y en el código fuente

| Dato | Evidencia |
| --- | --- |
| La API gráfica está fijada a Vulkan en Linux | `opennow-qt/src/app/ApplicationStartup.cpp:140` → `QQuickWindow::setGraphicsApi(QSGRendererInterface::Vulkan)`; en el binario `setGraphicsApi(5)` |
| Validación y rechazo de OpenGL | `NativeStreamRenderCallback.cpp:89-154` (`switch (rhi->backend())`: D3D11/Vulkan/Metal; `default:` falla), `LinuxVulkanGraphics.cpp:77,94,157,180`, `ApplicationStartup.cpp:416-448` |
| Contrato ABI con el streamer nativo | `native/opennow-streamer/crates/opennow-streamer-ffi/include/opennow_streamer_ffi.h:37-41,144-159,173-183` (`OPENNOW_STREAMER_GRAPHICS_API_VULKAN`, `opennow_streamer_set_graphics_context`, `opennow_streamer_vulkan_device_*`); no existe `GRAPHICS_API_OPENGL` |
| Shaders de vídeo embebido (Rust/Vulkan) | `native/opennow-streamer/crates/opennow-streamer-platform-linux/src/frame_producer.rs:24-25,894-1022,2050-2290,2389-2640` con SPIR-V `#version 450`: `shaders/nv12.vert.spv`, `shaders/embedded_yuv.frag.spv` (y `presentation.rs:30` `nv12.frag.spv`) |
| Shaders de la escena Qt | `opennow-qt/shaders/*.{vert,frag,glsl}` en `#version 440` (`streamvideo.frag:1`), compilados a `.qsb` con `cmake/Resources.cmake:15-34` (`GLSL "440,410,310es"`) |
| Ruta de presentación alternativa ya existente | `docs/linux-video-backends.md:7-18`; `frame_producer.rs:750-762,1681-1760` (**Software (CPU)** → FFmpeg + `bounded CPU NV12 upload`; VA-API sin DMA-BUF → descarga a CPU; **sin readback implícito** si hay DMA-BUF sin contrato) |
| Renderizadores dependientes de QRhi/Vulkan | `StreamVideoTextureRenderer.h`, `NativeStreamRenderCallback.cpp:295-330,371-389`, `HdrOutput.cpp:51-52,203-204`, `FrameGenerationBenchmark.cpp:84-133`, `StreamFsrUpscaler.h:33`, `WaylandHdrOutput.cpp` |
| Documentación oficial confirma que OpenGL no es backend | `docs/linux-video-backends.md:3-5`: «The stream view still uses Vulkan for presentation; OpenGL is not an embedded streaming backend.» |

## 2. Requisito funcional

R1. En Linux con OpenGL >= 3.3 (Mesa i965/radeonsi/iris/nouveau, EGL o GLX), OpenNOW debe poder inicializar la escena Qt Quick y presentar el stream de vídeo usando **OpenGL**, sin requerir ningún ICD Vulkan ni Lavapipe.
R2. El vídeo debe mostrarse con color correcto (YUV 4:2:0 NV12 → RGB), sin el fallo verde observado con DMA-BUF + Lavapipe.
R3. Mantener VA-API (decodificación hardware) cuando sea posible, con dos vías:
   - **Vía A (prioritaria, zero-copy GPU):** VA-API → DMA-BUF → `EGL_EXT_image_dma_buf_import` → `GL_TEXTURE_2D` / `glEGLImageTargetTexture2DOES` (Mesa i965 expone importación EGL de DMA-BUF; verificar formato/modificador NV12 lineal).
   - **Vía B (fallback):** VA-API o FFmpeg → CPU NV12 → `glTexImage2D`/`glTexSubImage2D` acotado (reutiliza la lógica de `bounded CPU NV12 upload` ya documentada).
R4. Conservar X11 y Wayland, ventana completa y ventanas emergentes, captura de cursor, estadísticas, pausa/reanudación y recuperación tras pérdida de contexto GL.
R5. No degradar Windows/macOS: el cambio se limita a la rama Linux/FreeBSD.
R6. Compilable con Qt 6.8.3 con `QT_CONFIG(opengl)` y sin exigir `QT_CONFIG(vulkan)` en Linux (Vulkan queda opcional).

## 3. Alcance de los cambios (mapa de archivos)

1. `opennow-qt/src/app/ApplicationStartup.cpp:134-143`
   Seleccionar `QSGRendererInterface::OpenGL` (o `OpenGLRhi`) en Linux cuando exista OpenGL >= 3.3; añadir override opcional (p. ej. `OPENNOW_LINUX_GRAPHICS_API=opengl|vulkan|auto`) para pruebas A/B sin recompilar.
2. `opennow-qt/src/streaming/rendering/LinuxVulkanGraphics.{h,cpp}`
   Crear `LinuxOpenGLGraphics.{h,cpp}` equivalente: `QOpenGLContext` compartido, `QQuickGraphicsDevice::fromOpenGLContext(...)`, comprobación de versión >= 3.3 y extensiones (`GL_OES_EGL_image`, `EGL_EXT_image_dma_buf_import`), y adaptación de `validateHardwareRendering` para no exigir Vulkan.
3. `StreamVideoTextureRenderer.h` / `NativeStreamRenderCallback.cpp:89-154,295-330,371-389`
   Añadir rama `QRhi::OpenGL` (hoy `default:` aborta) y sustituir la importación `QRhiTexture::NativeTexture` (VkImage) por:
   - texturas GL de dos planos (Y, UV) o `GL_R8`/`GL_RG8`, muestreo con shader NV12→RGB
   - o `EGLImage` importado cuando el modificador DMA-BUF sea compatible.
   El shader `shaders/streamvideo.frag` está en GLSL `#version 440` (no 330 core): hay que portarlo junto a `hdrcolor.glsl`, `hdroutput.frag`, `fsr1/*` y `framegen_*` (compilados por `cmake/Resources.cmake:15-34`); los shaders embebidos Rust (`frame_producer.rs:24-25`, `presentation.rs:30`) son SPIR-V `#version 450` y requieren una variante GLSL 330 core para la conversión NV12→RGB.
4. `native/opennow-streamer/crates/opennow-streamer-ffi/include/opennow_streamer_ffi.h` y `src/lib.rs`
   Ampliar el contrato FFI con un contexto gráfico OpenGL (`EGLDisplay`, `EGLContext`, o función de carga de texturas) **o** desacoplar la decodificación VA-API de la presentación usando la ruta B (CPU NV12) y conservar `Vulkan` solo para quien lo elija.
5. `native/opennow-streamer/crates/opennow-streamer-platform-linux/` (decodificadores/presentación Linux)
   Añadir backend `vaapi-egl-opengl` y/o permitir explícitamente `ffmpeg-software` + salida OpenGL; revisar los mensajes `implicit CPU readback is disabled` para que el fallback CPU no se rechace en modo OpenGL.
6. `HdrOutput.cpp:51-52,203-204`, `WaylandHdrOutput.cpp`, `HdrOutputPass.h`, `FrameGenerationBenchmark.cpp:84-133`, `StreamFsrUpscaler.h:33`, `AcceptanceProfiler.cpp:365`
   Ajustar ramas `api != Vulkan`, guard `NO_SOFT_RENDERING` (`ApplicationStartup.cpp:145-157`), shaders de HDR/FSR/frame generation y pruebas de aceptación; OpenGL queda fuera del swapchain HDR actual.
7. `opennow-qt/CMakeLists.txt:44-46,98-100`, `cmake/Sources.cmake:35-36`, `cmake/Tests.cmake:1205-1207,1222-1224,1240-1258`, `tests/tst_embeddedorchestration.cpp:3215-3247`, `tests/tst_linuxvulkangraphics.cpp`, `tests/tst_nativeframegeneration.cpp`
   Hacer opcional la búsqueda de Vulkan en Linux y actualizar los tests que afirman literalmente `LinuxVulkanGraphics::Device vulkanDevice` y las pruebas de contrato DMA-BUF.
8. `docs/linux-video-backends.md`, `docs/linux-vulkan-acceptance.md`, `opennow-qt/README.md:32-54`, `docs/qt-acceptance.md`
   Documentar el nuevo backend OpenGL y la matriz de validación (i965/Gen6, AMD, NVIDIA, Wayland/X11).

## 4. Plan por fases (sin compilar en esta fase)

- **Fase 0 (mitigación inmediata, sin tocar código):** fijar `"nativeVideoBackend": "software"` en `~/.config/OpenNOW/settings.json` (UI: *Software (CPU)*), que usa FFmpeg + CPU NV12 upload y evita el DMA-BUF verde en Lavapipe. Validar con un stream real antes de empezar la portación.
- **Fase 1:** switch de API gráfica en `ApplicationStartup.cpp` + `LinuxOpenGLGraphics` mínimo con ruta B (CPU NV12 → `glTexSubImage2D`) y `streamvideo.frag` en GLSL 330.
- **Fase 2:** ruta A (VA-API → DMA-BUF → EGLImage → textura GL) con comprobación de modificadores; fallback automático a ruta B si el driver no exporta o el formato no es soportado.
- **Fase 3:** HDR, FSR/upscaling, frame generation, recuperación de contexto y pruebas de aceptación; limpieza de la dependencia Vulkan en Linux.
- **Fase 4:** integración con SPEC-02 (compilación directa musl/Void).

## 5. Criterios de aceptación

- AC1: `QQuickWindow::graphicsApi() == QSGRendererInterface::OpenGL` en Wayland y X11 con `VK_ICD_FILENAMES` vacío y sin Lavapipe.
- AC2: stream H.264 8-bit 4:2:0 1280x720@30 con imagen correcta (sin verde), audio ALSA simultáneo, en i965/Gen6.
- AC3: con VA-API funcional, CPU load aceptable en ruta A; si falta exportación DMA-BUF, fallback a ruta B sin abortar.
- AC4: los shaders Qt (`#version 440` → `330 core`) y los shaders embebidos NV12→RGB (`#version 450` SPIR-V → `330 core`) compilan sin errores GLSL 330 core.
- AC5: iniciar/detener/reanudar 2 sesiones seguidas y alternar fullscreen sin pérdida de vídeo ni crash.
- AC6: `QT_CONFIG(vulkan)` desactivado en el build Linux no rompe la compilación.

## 6. Riesgos y decisiones abiertas

- Mesa i965 (Gen6) puede no soportar `EGL_EXT_image_dma_buf_import` con los modificadores que produce `i965_drv_video.so`; en ese caso la ruta A se descarta y solo queda VA-API→CPU o FFmpeg software→CPU.
- Qt 6.8.3 QRhi OpenGL requiere GLSL 330 core (escritorio), mientras el código actual usa `#version 440` en Qt y SPIR-V `#version 450` en el producer Rust; hay que portar ambos conjuntos y regenerar `.qsb`/`.spv`.
- Wayland HDR en Qt usa protocolos con swapchain Vulkan en el código actual; en OpenGL habría que evaluar `zwp_linux_dmabuf` / `wp_color_management` o deshabilitar HDR en esta variante.
- Pantallas con >2 GPUs o DRI_PRIME requieren selección explícita de dispositivo DRM/EGL.
