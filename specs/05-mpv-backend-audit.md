# SPEC-05: Auditoría completa del backend `OPENNOW_VIDEO_BACKEND=mpv` tras `linux_session: None`

- Rama: `musl-opengl`, HEAD `36dcbd1` (`Add generic XDG_RUNTIME_DIR fallback for mpv host window and PID`).
- Base observada: Void Linux musl, Intel Celeron 847 (i965 / Gen6, VA-API DRM `/dev/dri/renderD128`, OpenGL 3.3), H.264 8-bit 4:2:0 SDR, `/usr/bin/mpv` con `--wid` sobre Qt `xcb`.
- Alcance: **solo lectura y documentación**; no se modifica, compila ni ejecuta código.
- Invariantes requeridas: **no decodificar vídeo ni audio con FFmpeg/VA-API dentro de `opennow-streamer`**, audio ALSA en el streamer, `mpv --no-audio`, **sin dependencias nuevas**.

---

## 1. Árbol de datos y control en modo mpv (estado actual)

```
Qt (QT_QPA_PLATFORM=xcb, OpenGL RHI)
  ApplicationStartup.cpp:147-160        OPENNOW_VIDEO_BACKEND=mpv -> xcb, i965
  MpvVideoBridge::publishHostWindow     XDG_RUNTIME_DIR/opennow-mpv-wid[-PID]  (MpvVideoBridge.cpp:139-160)
  DesktopStreamScreen.qml:124-133       syncMpvOverlay -> setOverlayActive (XUnmapWindow / XMapRaised)
  StreamVideoItemInput.cpp:985-1046     syncCaptureState -> MpvVideoBridge::setCaptureActive (XGrab*)

core Rust (opennow-core)
  settings_rpc.rs:27,40-44 / streamer.rs:373-392,1097-1101  fuerza h264/8bit_420/SDR y propaga OPENNOW_VIDEO_BACKEND=mpv

opennow-streamer-platform
  linux_backend.rs:485-504              capabilities: único backend "mpv" (sin decodificadores locales)
  runtime.rs:569-639                    HostCommand::Start -> MediaSession::spawn_embedded
  media.rs:1362-1371                    -> spawn_embedded_linux_mpv (media.rs:1578-1651)
      MpvVideoOutput::start             /usr/bin/mpv --no-audio --wid=<wid> (linux_mpv.rs:68-177)
      SharedPipeline                    linux_session: None (media.rs:1619), mpv_output: Some (1623),
                                        linux_monitor: None (1646)
      hilo "opennow-mpv-bitstream-submit"  run_embedded_linux_mpv_video (media.rs:3540-3619)
          shared.video (VideoQueue) -> ParameterSetCache::prepare -> SyncSender<MpvPacket> (cap. 8)
      hilo "opennow-embedded-linux-audio-submit"  run_embedded_linux_audio (media.rs:3691-3759)
          shared.audio (BoundedQueue<10>) -> shared.linux_session = None  <-- FALLO ACTUAL
      hilo "opennow-mpv-writer"         run_writer -> stdin.write_all (linux_mpv.rs:219-263)
      hilo "opennow-mpv-stderr"         filtra stderr de mpv (linux_mpv.rs:134-153)
```

Observaciones de arranque:

- `MpvVideoBridge::publishHostWindow` se invoca desde `syncCaptureState()` en cuanto `NativeStreamRuntime::runningChanged` se emite en `NativeStreamRuntime.cpp:614` (antes del comando `start`), por lo que el fichero `mpv-wid` suele existir cuando nace mpv; **pero nunca se borra** (`MpvVideoBridge.cpp:139-160`), y `MpvVideoOutput::start` lo lee en `linux_mpv.rs:39-56,106-110`. Si falta o es inválido, mpv arranca **sin `--wid`** con `--geometry=WxH` como ventana independiente.
- En `spawn_embedded_linux_mpv` se descarta `audio_device: _` (`media.rs:1589`); `audio_muted` (`output.rs:150`) queda sin conectar a ningún sink.
- No se crea `linux_monitor` (`media.rs:1646`), por lo que **desaparecen** `PlaybackStarted`, `DecodeTimings`, `ColorFormatChanged`, `DeviceLost`, `AudioUnavailable`, `AudioDecodeError`, `AudioOutputError/Recovered`, `QueueDropped{decoded-video}` y `BackendFallback` (todos emitidos en `media.rs:3762-3961`).

---

## 2. Inventario completo de `shared.linux_session` y consecuencias en modo mpv

Hay 24 apariciones del campo en el repo, todas en `native/opennow-streamer/crates/opennow-streamer-platform/src/media.rs`:

| Línea(s) | Uso | ¿Asume `Some`? | Consecuencia en modo mpv (`None`) |
| --- | --- | --- | --- |
| `949` | Declaración `Mutex<Option<LinuxSession>>` | — | — |
| `1142`, `1296`, `1512`, `2097`, `5064`, `5858` | Inicialización en otras rutas (`spawn_linux`, `spawn_embedded_linux`, test harness, tests) | — | No aplican a mpv |
| `1619` | `spawn_embedded_linux_mpv`: `linux_session: Mutex::new(None)` | — | Origen del fallo |
| `2172` | `MediaSession::set_paused` (`if let Some(session) ... session.set_paused(paused)`) | No (opcional) | **No-op**: mpv no se pausa (sin IPC `--input-ipc-server`), y la cola de 8 AUs ya encoladas sigue escribiéndose a stdin. Al reanudar, `video_desynced=true` / `keyframe_requested=false` (`2179-2188`) pero el submitter mpv no reinicia `discarding` ni envía `DiscardUntilIdr`. |
| `2916-2924` | `MediaControl::stop` (`session.notify_output()`) | No (opcional) | **No-op**; no despierta ningún monitor (no existe). El apagado real depende de `drop(mpv)` en `2903-2911`; ver §4. |
| `3475-3485` | `run_linux_video` (modo standalone no embebido) | **Sí** (`.ok_or_else("Linux hardware session is unavailable")` en `3480`) | No se ejecuta en mpv; si se alcanzara, emitiría `DecoderError` h264 y fallback. |
| `3648-3658` | `run_embedded_linux_video` (modo embebido VA-API/V4L2) | **Sí** (`.ok_or_else("embedded Linux media session is unavailable")` en `3653`) | No se ejecuta en mpv; en el modo clásico es la contrapartida del error de audio. |
| `3730-3740` | **`run_embedded_linux_audio` (SÍ se ejecuta en mpv)** | **Sí** (`.ok_or_else("embedded Linux media session is unavailable")` en `3735`) | **Causa raíz del corte actual**: por cada paquete Opus emite `MediaFeedback::DecoderError { codec: "opus", message }` (`3751-3756`), que el core convierte en evento `"error"` terminal. |
| `3783-3792` | `run_embedded_linux_monitor` | **Sí** (`let Some(session) = session.as_ref() else { return; }`) | Hilo no lanzado (`linux_monitor: None`, `1646`). Si se lanzara con `None`, terminaría inmediatamente sin `stop_linux_session` (`3960`). |
| `3971`, `3975-3981`, `4083` | `run_linux_monitor` | **Sí** (`3979`) | Hilo no lanzado en mpv. |
| `3907`, `3920`, `1533`, `1560`, `4083`, `4131` | `stop_linux_session` (`take()` + `session.stop()`) | No (opcional) | **No-op** en mpv; el proceso mpv solo muere por `MpvVideoOutput::shutdown` (`2903-2911`, `linux_mpv.rs:183-216`). |

### Señales de `MediaFeedback` ausentes o modificadas en mpv

| `MediaFeedback` | Productor en modo normal | Situación en mpv |
| --- | --- | --- |
| `VideoFrameAccepted` | `report_video_frame_accepted` (`4864-4873`) | **Sí**, en `3597` al hacer `try_send` a la cola de 8 AUs (no cuando mpv presenta). Alimenta ACKs NVST y `transport_frame_progress_stalled=false` (`core/src/lib.rs:2856-2883`), enmascarando un mpv congelado. |
| `PlaybackStarted` | `run_embedded_linux_monitor:3858-3861` / `runtime.rs:979-984` | **NUNCA** → `first-frame` nunca se emite (`core/src/lib.rs:2884-2894`) → `firstFrameLatencyMs` permanece `None` (`core/src/streamer.rs:796,1906-1914`) → `videoReady=false` en QML (`DesktopStreamScreen.qml:36-38`, `StreamScreen.qml:24-26`). |
| `DecodeTimings` | `run_embedded_linux_monitor:3798-3831` | **NUNCA** → `feedback_state.decode_timings` queda `None` y el watchdog de estallo de decodificador (`core/src/lib.rs:2191-2263`) está **desactivado**. |
| `ColorFormatChanged` | `report_linux_color_format_change:4141-4157` desde `BackendEvent::FormatChanged` (`3951-3953`, `4073-4075`) | **NUNCA**; además el formato está forzado a 8-bit 4:2:0 SDR (`media.rs:1591-1599`, `settings_rpc.rs:40-44`). |
| `DeviceLost`, `BackendFallback`, `AudioUnavailable`, `AudioDecodeError`, `QueueDropped{decoded-video,linux-audio}` | eventos del `LinuxSession` (`3883-3953`, `3742-3747`, `4201-4228`) | **NUNCA**; no hay events queue ni monitor. |
| `RequestKeyframe` | `request_linux_keyframe:4110-4126`, `push_video:998-1002` | **Sí** en mpv en `3565`, `3572`, `3608` (usa `linux_video_mid` escrito en `3554-3557`). |
| `DecoderError` | múltiples | **Sí**: `3559-3566` (códec no H.264), `3611-3615` (mpv salió), `3752-3756` (audio, **fatal**). En `core/src/lib.rs:2948-2963` cualquier `DecoderError` hace `invalidate_presentation()` si `codec != "opus"` y emite `"error"` → `core/src/streamer.rs:1802-1808` devuelve `StreamerError` y **termina la sesión**. |

---

## 3. Causa raíz exacta del error y ruta de audio ALSA directo

### 3.1 Cadena del mensaje `opus decoder error: embedded Linux media session is unavailable`

1. `spawn_embedded_linux_mpv` crea `linux_session: Mutex::new(None)` (`media.rs:1619`) y lanza `run_embedded_linux_audio(audio_shared)` (`media.rs:1630-1634`).
2. En el primer `EncodedFrame` con `MediaCodec::Opus` (`media.rs:3692-3698`), se validan `ssrc` y `rtp_timestamp` (`3699-3714`) y se construye `AudioPacket` (`3715-3729`) — **no hay ningún decodificador Opus ni ALSA involucrado todavía**.
3. `media.rs:3730-3740` hace `.as_ref().ok_or_else(|| "embedded Linux media session is unavailable".to_owned())` y `session.submit_audio(packet)`. Como es `None`, `result = Err("embedded Linux media session is unavailable")`.
4. `media.rs:3751-3756` convierte ese `Err` en `MediaFeedback::DecoderError { codec: "opus", message }` **sin `break`**, por lo que se repite para cada paquete Opus (~20-50/s).
5. `core/src/lib.rs:2948-2963` formatea `format!("{codec} decoder error: {message}")` → **`"opus decoder error: embedded Linux media session is unavailable"`**, guarda `last_video_decoder_error` (¡incluso siendo `codec == "opus"`!, `2953`) y envía `event("error", {"event":"decoder-error","codec":"opus","code":"media-decode-error","message":...})`.
6. `core/src/streamer.rs:1802-1808` transforma cualquier `"error"` en `Err(StreamerError { code: "native_stream_error", message })`, interrumpiendo la sesión. Si el canal de medios se cierra después, `core/src/lib.rs:2470-2482` reutiliza `last_video_decoder_error` en `"NVST receiver stopped because the decoded media path closed after opus decoder error: ..."` (test de este contrato en `core/src/lib.rs:6578-6622`).

**No viene de un fallo de decodificación Opus ni de ALSA**: el mensaje literal solo existe en `media.rs:3735` (y su gemelo de vídeo en `media.rs:3653`, no usado en mpv). El vídeo se ve porque `run_embedded_linux_mpv_video` sí funciona y escribe Annex-B a mpv; el audio mata la sesión en el primer paquete Opus.

### 3.2 Cómo se configuraba el audio antes y qué falta en mpv

- Ruta clásica (`spawn_embedded_linux`, `media.rs:1419-1464`): `SessionConfig::new` trae `audio: Some(AudioConfig::default())` (`platform-linux/src/session.rs:95-113`; `AudioConfig` en `platform-linux/src/audio.rs:47-69`: 48 kHz, 2 canales, cola 12, `PipeWireThenAlsa`, `alsa_device="default"`). `media.rs:1461-1464` conecta `audio.muted = output.audio_muted` y `audio.output_device = audio_device.device_name().unwrap_or_default()`. `LinuxSession::start_inner` arranca `run_audio_worker` (`session.rs:300-320`, `1095-1238`) que hace `OpusDecoder::open` + `open_audio_sink` + `AudioOutput::write_or_reopen`, con PLC, recuperación y eventos `AudioDecodeError`/`AudioOutputError`/`AudioUnavailable`.
- `open_audio_sink` (`audio.rs:390-424`) respeta prefijo `alsa:` → `AlsaOnly` y `pipewire:` → `PipeWireOnly`; `AlsaSink::open` (`audio.rs:495-571`) hace `dlopen("libasound.so.2")` / `libasound.so`, `snd_pcm_open(..., SND_PCM_NONBLOCK)`, `SND_PCM_FORMAT_FLOAT_LE` interleaved 48 kHz, 2 ch, 50 ms. `AlsaSink::write` (`audio.rs:579-604`) consulta `config.muted` en cada escritura y sustituye por silencio, con timeout de 250 ms (`AUDIO_WRITE_TIMEOUT`, `audio.rs:24`).
- En mpv: `audio_device` se ignora (`media.rs:1589`), `output.audio_muted` no se enlaza a nada, `notify_output()` no tiene efecto (`media.rs:2916-2924`), no se emiten `AudioUnavailable`/`AudioOutputError` ni `AudioDecoderError`, y **no hay salida de audio de ningún tipo**. El dispositivo seleccionado en ajustes (`opennow_streamer_protocol::AudioOutputDevice`, `protocol/src/lib.rs:52-76`, propagado por `runtime.rs:269-277,550,578`) solo llega al `MainThreadHost`, nunca a `run_embedded_linux_audio`.

---

## 4. Ciclo de vida, señales a Qt y Stop / Esc / reconexión

- **Arranque**: `spawn_embedded_linux_mpv` (`media.rs:1578-1651`) exige H.264 8-bit 4:2:0 SDR (`1591-1599`), lanza mpv (`1600`), crea `SharedPipeline` (`1607-1624`) y dos workers; `linux_monitor: None` (`1646`).
- **Señales a Qt**: `DesktopStreamScreen.qml:36-38` define `videoReady = streaming && firstFrameLatencyMs !== undefined && !== null`. Como no hay `PlaybackStarted`, `firstFrameLatencyMs` nunca se rellena (`core/src/streamer.rs:1906-1914`), así que:
  - `videoReady` es siempre `false` → `StreamVideoItem` tiene `enabled: !launchCovered` pero `inputEnabled: root.streaming && visible && !overlay` (`DesktopStreamScreen.qml:150-153`); en la ruta consola `StreamScreen.qml:154-157` `inputEnabled: root.videoReady`, por lo que **el teclado/ratón ni se habilita**; `Main.qml:225-233` (`consoleStreamReady`) nunca activa `restorePassiveStreamInput`; `DesktopApp.qml:31` mantiene el indicador de carga; `MotionProgress` anti-AFK (`DesktopStreamScreen.qml:50-54`) nunca aparece; `StreamScreen.qml:35-36` muestra `launchCoverVisible` / `reconnectBannerVisible` equivocados.
  - `root.streaming` sí es `true` porque `core/src/lib.rs:2483-2489` emite `"status":"streaming"` al recibir `Lifecycle(NvstReceiverState::Running)`; por eso `syncMpvOverlay()` (`DesktopStreamScreen.qml:124-133`) mapea el hijo mpv y se ve el juego. Esa discrepancia (`streaming=true`, `videoReady=false`) es un estado inconsistente permanente.
- **Stop / Ctrl+Shift+Q / confirmación de salida**: `ShellStore.qml:3041` (`stop-stream`), `3066-3082` (`requestStreamExitConfirmation` → `confirmStreamExit` → `stopStreamingSession`) → `MediaSession::stop` / `stop_inner` (`media.rs:2195-2229`) → `MediaControl::stop` (`2898-2930`):
  1. `stopped=true`, `video.close()`, `audio.close()` (`2899-2901`).
  2. **`mpv_output.take()` + `drop(mpv)` → `MpvVideoOutput::shutdown`** (`2903-2911`, `linux_mpv.rs:183-210`) **antes de `video_worker.join()`** (`stop_inner:2201-2203`).
  3. `notify_output()` no-op (`2916-2924`), `cut_recording(Interrupted)` (`2925`), `replay_tap.stop()` (`2926`), `output.stop_microphone()` (`2927`), `HostCommand::Stop` (`2929` → `runtime.rs:946-955` hace `output.stop()` y limpia `feedback`).
  4. **Carrera**: durante el `shutdown`, el `video_worker` aún vive y puede recibir `Err(TrySendError::Disconnected)` al cerrarse `rx` → emite `DecoderError { "external mpv video output exited" }` (`media.rs:3610-3616`) → `"error"` terminal → la sesión se cierra con error en lugar de limpiamente.
  5. **Deadlock potencial en `shutdown`**: `try_send(MpvPacket::Quit)` (`linux_mpv.rs:184`) ignora `TrySendError::Full`. Si la cola de 8 está llena (mpv atascado o alta tasa), `Quit` se pierde; `self.packets` sigue vivo en `self` (`linux_mpv.rs:61`), `self.stdin` es `None` (`171`), y `writer.join()` (`186-188`) **no tiene timeout** mientras `run_writer` espera en `rx.recv()` (`225`). El `SHUTDOWN_GRACE` de 1,5 s (`13`, `189-202`) solo se aplica *después* de `writer.join()`, así que Stop/reconexión puede colgar el host thread indefinidamente.
  6. **SIGPIPE/EPIPE**: Rust ignora `SIGPIPE` por defecto, por lo que `stdin.write_all` (`linux_mpv.rs:240-244`) devuelve `EPIPE`, marca `broken=true`, sale y dropea `stdin`/`rx`. No hay crash, pero el siguiente `try_send` del submitter produce `Disconnected` → `DecoderError` terminal (`media.rs:3610-3616`), **sin reintento ni relanzamiento de mpv** (a diferencia del fallback Linux en `media.rs:4087-4107`).
  7. Cierre de stdin: al terminar `run_writer`, `drop(stdin)` (`262`) con `--keep-open=no` (`linux_mpv.rs:101`) provoca la salida de mpv. `mpv-pid` solo se borra en `shutdown` (`207-209`), **no si mpv muere por su cuenta** → PID huérfano para Qt (`MpvVideoBridge.cpp:47-63`).
- **Esc**: no es atajo local en streaming (`ShellStore.qml:3036-3051`; `DesktopStreamScreen.qml:255-263` solo llama `stopRequested()` si `!root.streaming`). Debe llegar como tecla de juego vía `StreamVideoItem::keyPressEvent` (`StreamVideoItemInput.cpp:601-682`), que hace `event->ignore()` si `!m_captureActive` (`606-609`). Si el foco X11 lo tiene el hijo mpv, `m_captureActive` cae a `false` y **Esc se pierde** (no llega ni al juego ni a Qt).
- **Reconexión**: tras un error, un nuevo `spawn_embedded_linux_mpv` reutiliza el fichero `mpv-wid` persistente (`MpvVideoBridge.cpp:139-160`, `linux_mpv.rs:39-56`), que puede apuntar a un `winId` ya destruido o a otra ventana, y `mpv-pid` puede estar obsoleto; `findMpvChild` (`MpvVideoBridge.cpp:65-112`) usa `_NET_WM_PID`, título `"OpenNOW Video"` o fallback `count == 1` (`107-108`), que puede elegir el hijo equivocado si hay más ventanas X bajo el padre.

---

## 5. Captura de entrada X11 en modo mpv

### 5.1 Piezas y orden

- `ApplicationStartup.cpp:155-157` fuerza `QT_QPA_PLATFORM=xcb` (descarta Wayland nativo; bajo XWayland el cliente sigue siendo X11).
- `StreamVideoItemInput.cpp:1007-1032` (`syncCaptureState`):
  1. `desired = m_inputEnabled && !m_nativeWindowMoveLoop && isVisible() && hasActiveFocus() && window() && window()->isActive() && s_nativeRuntime->running() && s_nativeRuntime->inputAllowed()` (`987-989`).
  2. `MpvVideoBridge::publishHostWindow(x11Window)` (`1013-1014`) escribe `mpv-wid` y `opennow-mpv-wid` (`MpvVideoBridge.cpp:139-160`).
  3. `s_nativeRuntime->setCaptureActive(desired, m_relativeMouse, x11Window, &rawInput)` (`1018-1028`) → `EmbeddedInputCapture::set_active` (`embedded_input.rs:103-133`) → `set_raw_capture` (`135-155`) → si `active && relative_mouse && x11Window != 0` (`200-212`), arranca `LinuxXInputController` (`linux_xinput.rs:27-70`), que abre **su propia conexión X11** y selecciona `XI_RawMotion`/`XI_RawButtonPress`/`XI_RawButtonRelease` en la raíz con **XI 2.1 obligatoria** (`linux_xinput.rs:270-318`). Los deltas raw se envían a `CapturedInputQueue` (`320-342`, `882-893`), sin pasar por Qt.
  4. **`MpvVideoBridge::setCaptureActive(desired && m_relativeMouse, x11Window)`** (`StreamVideoItemInput.cpp:1030-1031`, `MpvVideoBridge.cpp:162-195`): `XGrabPointer(dpy, window, ..., confine_to=window, cursor=blankCursor, CurrentTime)`, `XGrabKeyboard(dpy, window, ...)`, `XSetInputFocus(dpy, window, RevertToParent, CurrentTime)`, `XGetGeometry` y `XWarpPointer` al centro de `window` (`172-188`). En falso: `XUngrabPointer`, `XUngrabKeyboard`, `XDefineCursor(window, 0)` (`189-193`).
  5. `grabMouse()`/`ungrabMouse()` de Qt (`1036-1042`); `releaseInput()` (`1048-1078`) llama además `setCaptureActive(false, ...)` en `1068-1070`.

### 5.2 Fallos concretos

1. **Foco robado por la ventana hija de mpv / grabs fallidos sin comprobación**: el hijo `--wid` es otra ventana X bajo `window()->winId()`. `mpv` arranca con `--force-window=yes` (`linux_mpv.rs:103`), `--input-vo-keyboard=no` y `--input-cursor=no` (`96-98`), pero al mapearse (`XMapRaised` en `MpvVideoBridge.cpp:212`) el WM o mpv puede mover el foco X al hijo. `XSetInputFocus` (`177`) apunta al padre, `XGrabKeyboard` (`176`) puede devolver `AlreadyGrabbed`, y **ninguno de los tres `XGrab*`/`XSetInputFocus` comprueba su retorno**. Si Qt deja de tener foco activo, `desired=false` → `releaseInput()` → `XUngrabPointer/XUngrabKeyboard` → `StreamVideoItem::keyPressEvent` ignora todas las teclas (`606-609`); mpv con `--input-vo-keyboard=no` no las reenvía. Resultado: **F8, Ctrl+G, Ctrl+Shift+Q y Esc dejan de funcionar** y el juego no recibe teclado. El atajo F8 (`ShellStore.qml:3039`, `3136-3137` → `StreamVideoItem::togglePointerLock`, `StreamVideoItemInput.cpp:1245-1255`) también queda inaccesible, por lo que el usuario no puede recuperar el modo absoluto.
2. **Eventos sintéticos del `XWarpPointer` y duplicado con la ruta Qt**: `XWarpPointer` (`MpvVideoBridge.cpp:186-187`) genera `MotionNotify` sintético sobre el padre; si XI2 raw está activo (`m_rawInputActive=true`, `StreamVideoItemInput.cpp:1033`), `mouseMoveEvent` no envía deltas Qt (`760-778` gated por `!m_rawInputActive`) y el warp es inocuo salvo por el `XWarpPointer` de recentrado en `linux_xinput.rs:815-833`. **Pero si XI 2.1 no está disponible** (`linux_xinput.rs:295-301`: `XInput2 2.1 is required...`), `raw` queda `None`, `rawInput=false`, y se activa la ruta Qt (`769-777`) con `QCursor::setPos(anchor)` compitiendo con el `XWarpPointer` del bridge → **saltos/deltas sintéticos y cursor visible/parpadeante**, además de `XGrabPointer` con `blankCursor` creado sobre pixmap de profundidad 1 (`MpvVideoBridge.cpp:114-124`), que puede fallar en algunos X servers.
3. **Grab sobre el padre, puntero sobre el hijo**: `XGrabPointer` se hace sobre el padre mientras el hijo mpv lo cubre y tiene `--input-cursor=no`. Con XI2 raw en root los deltas llegan igual, pero los `ButtonPress`/`ButtonRelease` que OpenStack/X server entrega al hijo pueden no activar el grab pasivo del padre según el servidor/WM, y `linux_xinput.rs:218-256` depende de `XI_RawButtonPress/Release` + reconciliación `XIQueryPointer` (`745-867`); en ausencia de raw buttons, los clics se pierden o se duplican.
4. **Coordenadas de warp**: `XGetGeometry` mide `window()->winId()` (toda la ventana Qt, `MpvVideoBridge.cpp:185-187`), no el rectángulo de vídeo `aspectFitRect`/`streamCaptureRect` (`StreamVideoItemInput.cpp:995-998`, `DesktopStreamScreen.qml:86-94`). Con letterboxing o fullscreen en otro monitor, el centro del warp no coincide con el centro del vídeo.
5. **Overlays y stacking X11**: `syncMpvOverlay()` (`DesktopStreamScreen.qml:124-133`, `235`, `251`) desmapa el hijo solo cuando `streamOverlayBlocksGameplayInput(overlay)` es `true` (`ShellStore.qml:3061-3064`: cualquier overlay no nulo **excepto** stats). Los paneles F3/Ctrl+F11 (`desktop-stream-stats*`) **no desmapan** el hijo mpv; al ser un window X nativo hijo, se dibuja encima del contenido QML del padre → **las estadísticas quedan ocultas tras el vídeo**. Además, si `findMpvChild` devuelve 0 (p. ej. `syncMpvOverlay()` en `Component.onCompleted`, `:130-133`, antes de crear mpv), el `XUnmapWindow` no ocurre y el menú Ctrl+G o la confirmación de salida quedan tapados por mpv.

---

## 6. Bitstream H.264 Annex-B, colas y sincronización

- **Empaquetado**: `run_embedded_linux_mpv_video` (`media.rs:3540-3619`) mantiene `ParameterSetCache` (`linux_mpv.rs:265-320`), `discarding = true` y `drain_pending = false` (`3547-3549`). Para cada frame no pausado guarda `frame.mid` (`3554-3557`) y llama `parameter_sets.prepare(&frame.data, keyframe)` (`3569`).
  - `split_annex_b` (`322-353`) detecta `00 00 01` / `00 00 00 01` y recorta ceros finales; `push_annex_b` (`355-358`) reescribe siempre a prefijo de 4 bytes.
  - En keyframes (`288-319`): extrae NALUs tipo 7 (SPS) y 8 (PPS), exige caché SPS y PPS no vacías **y** NALU tipo 5 (IDR) **en el mismo AU** (`300-302`); si falta, devuelve `None` → `discarding = true` + `request_linux_keyframe("external mpv backend is waiting for H.264 SPS/PPS")` (`3570-3574`). Si SPS/PPS cambian, los prepone antes del AU y registra `[mpv-out] H.264 SPS/PPS updated before IDR` (`303-305`). En no-keyframes devuelve `join_annex_b(nalus)` sin tocar la caché (`288-290`).
  - Riesgo: si NVST entrega SPS/PPS en un AU separado del IDR, o un cambio de resolución/perfil sin SPS/PPS+IDR coincidentes, **el primer fotograma nunca arranca** y se solicitan keyframes en bucle.
- **Cola acotada de 8 AUs**: `linux_mpv.rs:11` (`CHANNEL_CAPACITY = 8`), `sync_channel::<MpvPacket>(8)` (`160`); `SharedPipeline.video` usa `video_queue_capacity(fps)` = `ceil(fps/4)` acotado a `[2, 60]` (`media.rs:27-28,260-265`, `1608`). En `Full` (`media.rs:3603-3609`): `log_channel_full()`, `video_desynced=true`, `discarding=true`, `drain_pending=true`, `request_linux_keyframe("external mpv stdin queue overflow")`.
- **Bug de recuperación `MpvPacket::DiscardUntilIdr`**: `run_writer` (`linux_mpv.rs:228-235`) al recibir `DiscardUntilIdr` hace `while let Ok(next) = rx.try_recv()` y **descarta todo lo ya encolado**, sin distinción. El productor (`media.rs:3585-3595`) envía `DiscardUntilIdr` y **a continuación** `AnnexB(data)` del primer IDR; si el writer no ha consumido `DiscardUntilIdr` antes de que el productor encole ese `AnnexB`, **el IDR de recuperación se descarta**, y como `drain_pending` ya es `false`, los P-frames siguientes se escriben sin referencia → **corrupción/congelación hasta el próximo IDR**. Peor aún: si `Quit` está en la cola durante ese drenaje, `run_writer` hace `return` (`230-232`) y cierra stdin de inmediato.
- **Sin PTS, `--untimed`, `--framedrop=vo`** (`linux_mpv.rs:90,93-95`): `--demuxer-lavf-format=h264` sobre stdin no proporciona timestamps; `--untimed` reproduce a la velocidad que decodifica/VO permite, y `--framedrop=vo` no puede evaluar "tarde" sin PTS. Con `--no-audio` (`88`), mpv no tiene reloj de audio; el audio (si se repara) se reproduce por ALSA en el streamer con su propio reloj RTP/Opus → **deriva A/V acumulativa** y posible reproducción acelerada/desincronizada frente al reloj de la sesión. `--profile=low-latency`, `--no-cache`, `--cache-pause=no` mitigan latencia pero no reloj.
- **Detección de keyframe / resolución**: la detección de keyframe depende del bit `frame.keyframe` de NVST + presencia de IDR en `ParameterSetCache`. No hay detección de cambio de resolución ni reconfiguración de mpv (`--geometry` solo al arrancar y `--wid` fija el tamaño del padre); un cambio de dimensiones del stream dejará a mpv escalando/cortando con `--keepaspect=yes` (`102`) sin aviso ni `ColorFormatChanged`.
- **Errores de escritura**: `stdin.write_all` (`linux_mpv.rs:240-244`) en `broken` ignora paquetes posteriores; la cola se llena en 8 y solo entonces `try_send` devuelve `Disconnected` → `DecoderError` terminal (`media.rs:3610-3616`). No hay ruta de recuperación ni watchdog de salida (`DecodeTimings` ausente, §2).
- **VA-API rígido**: `--hwdec=vaapi --vaapi-device=/dev/dri/renderD128 --gpu-context=x11egl --fbo-format=rgba8` + `LIBVA_DRIVER_NAME=i965` (`linux_mpv.rs:82-87,117-119`) no tienen fallback; si mpv aborta por fallo VA-API/EGL, se dispara el `DecoderError` terminal sin reintento.

---

## 7. Fallos ordenados por probabilidad e impacto, y correcciones propuestas

| # | Fallo | Prob. / Impacto | Citas |
| --- | --- | --- | --- |
| 1 | **Audio contra `linux_session: None`** → `opus decoder error: ...` y fin de sesión en el primer paquete Opus | **100% / crítico** (ocurre siempre) | `media.rs:1619,1633,3735,3752`; `core/src/lib.rs:2948-2963`; `core/src/streamer.rs:1802-1808` |
| 2 | **`PlaybackStarted` ausente** → `firstFrameLatencyMs=null` → `videoReady=false` permanente; entrada de consola/ShellStore inactiva, anti-AFK y pantalla de carga nunca se limpian | **100% / alto** | `media.rs:1646,3858`; `core/src/lib.rs:2884-2894`; `core/src/streamer.rs:1906-1914`; `DesktopStreamScreen.qml:36-38`; `StreamScreen.qml:24-26,154-157`; `Main.qml:225-233` |
| 3 | **Sin `DecodeTimings`** → watchdog de estallo de decodificación ausente; `VideoFrameAccepted` ackea antes de la presentación real | **100% / alto** (congelamientos silenciosos) | `media.rs:3597,4864-4873`; `core/src/lib.rs:2191-2263,2856-2883` |
| 4 | **Deadlock de `shutdown`** si la cola de 8 está llena (`try_send(Quit)` ignorado + `writer.join()` sin timeout + `self.packets` vivo) | **Media / crítico** (Stop/reconexión cuelga) | `linux_mpv.rs:13,61,160,183-188,225`; `media.rs:2903-2911` |
| 5 | **Carrera Stop**: `drop(mpv)` antes de `video_worker.join()` → `Disconnected` → `DecoderError "external mpv video output exited"` en un Stop limpio | **Alta / medio-alto** | `media.rs:2903-2911,3610-3616,2200-2203` |
| 6 | **Foco/grab X11**: hijo `--wid` roba foco o `XGrab*` falla sin comprobar → `m_captureActive=false`, se pierden F8/Esc/Ctrl+G/teclado | **Alta / alto** | `MpvVideoBridge.cpp:172-195`; `StreamVideoItemInput.cpp:606-609,987-989,1030-1031`; `linux_mpv.rs:96-98,103` |
| 7 | **`DiscardUntilIdr` drena el propio IDR de recuperación** → corrupción/congelación tras pérdida o desbordamiento | **Media / alto** | `linux_mpv.rs:228-235`; `media.rs:3585-3595` |
| 8 | **Sin audio ALSA / `audio_device` / `audio_muted` ni eventos de pérdida de audio** | **100% / alto** (una vez resuelto #1) | `media.rs:1589,2916-2924,4201-4228`; `audio.rs:47-69,390-424,579-604` |
| 9 | **Sin PTS + `--untimed` + `--no-audio`** → deriva A/V, `--framedrop=vo` ineficaz, sin reloj común | **Alta / medio** | `linux_mpv.rs:88,90,93-95`; `session.rs:1095-1238` |
| 10 | **Ficheros `mpv-wid` / `mpv-pid` persistentes** y `findMpvChild` heurístico → reconexión al hijo/ventana equivocados | **Media / medio** | `MpvVideoBridge.cpp:47-63,65-112,139-160`; `linux_mpv.rs:39-56,125-127,207-209` |
| 11 | **Overlays stats ocultos** por el hijo X (`streamOverlayBlocksGameplayInput` permite stats → no `XUnmapWindow`) | **Alta / bajo-medio** | `DesktopStreamScreen.qml:124-133`; `ShellStore.qml:3053-3064`; `MpvVideoBridge.cpp:197-216` |
| 12 | **XI 2.1 ausente / warp sintético** → deltas duplicados con Qt y cursor visible; `XWarpPointer` al centro de toda la ventana, no del viewport | **Baja-media / medio** | `linux_xinput.rs:295-301,815-833`; `StreamVideoItemInput.cpp:760-778`; `MpvVideoBridge.cpp:114-124,185-188` |
| 13 | **Mpv crash/EPIPE terminal sin relanzamiento** y `LIBVA_DRIVER_NAME=i965`/`/dev/dri/renderD128` rígidos | **Baja-media / alto** | `linux_mpv.rs:82-87,117-119,240-244`; `media.rs:3610-3616` |
| 14 | **`set_paused` no-op / `discarding` no se reinicia al reanudar**; grabación y replay sí siguen (taps en `MediaSink::push`), pero se cortan con `Interrupted` | **Media / bajo** | `media.rs:975-984,2172-2188,2925,3551-3553` |

### Correcciones concretas (sin implementar, sin dependencias nuevas)

1. **Audio ALSA directo en el streamer (fix #1, #8)**: en `spawn_embedded_linux_mpv`, conservar `config.audio_device` y construir un `AudioConfig` **solo de audio** (`muted: Arc::clone(&output.audio_muted)`, `preference: AudioBackendPreference::AlsaOnly` o respetar prefijo `alsa:`/`pipewire:` de `audio_device.device_name()`, `sample_rate: 48_000`, `channels: 2`, `alsa_device: "default"`). Reexportar desde `opennow-streamer-platform-linux/src/lib.rs` un helper audio-only (p. ej. `pub fn spawn_audio_output(config: AudioConfig, packets: Receiver<AudioPacket>, feedback: Sender<BackendEvent>)`) que reutilice `OpusDecoder::open`, `open_audio_sink` / `AlsaSink` y la lógica PLC/reapertura de `run_audio_worker` (`session.rs:1095-1238`) **sin instanciar ningún `LinuxSession` ni decoder de vídeo**. Sustituir `run_embedded_linux_audio` en mpv por ese worker; mapear `AudioDecodeError`, `AudioOutputError`, `AudioUnavailable` y `DeviceLost` a `MediaFeedback` (incluso sin `linux_monitor`, mediante un pequeño hilo que drene el `Receiver<BackendEvent>` o callbacks). Así `audio_muted` y `audio_device` vuelven a tener efecto.
2. **Señales de estado hacia Qt (#2, #3)**: emitir `MediaFeedback::PlaybackStarted { backend: "External mpv VA-API" }` **una sola vez** cuando `run_writer` confirme el primer `AnnexB` escrito con éxito (`linux_mpv.rs:245`) —no en `try_send`—, o tras el primer `VO:` / `Using hardware decoding` en stderr; y emitir `MediaFeedback::VideoFrameAccepted` desde el writer (o diferirlo hasta la escritura) para no ackear frames que mpv nunca recibió. Para #3, publicar un `DecodeTimings` sintético/observable desde el writer (con `in_flight = rx.len()` y `last_output_at` al escribir), o desactivar explícitamente el watchdog cuando `mpv_output` esté activo y usar un watchdog propio basado en progreso de `stdin.write_all` + `try_wait()` de mpv.
3. **Apagado seguro (#4, #5)**: en `MpvVideoOutput::shutdown`, **cerrar/desconectar el canal antes de `join`**: usar `self.packets = ...` no basta con `Option<SyncSender>` que se `take()` y `drop()` antes de `writer.join()`, o hacer `try_send(Quit)` en bucle con `recv_timeout` / marcar `stop` atómico comprobado en `run_writer`, y acotar `writer.join()` con un timeout (p. ej. `mpsc::channel` de resultado o `kill()` del hijo antes de esperar al writer para forzar `EPIPE`). En `MediaControl::stop`, **cerrar la cola de vídeo y hacer `video_worker.join()` antes de `drop(mpv)`** (o comprobar `shared.stopped` antes de emitir `DecoderError` en `media.rs:3610-3616`) para evitar el `"external mpv video output exited"` espurio.
4. **Recuperación del bitstream (#7)**: añadir una generación/secuencia a `MpvPacket` (p. ej. `DiscardUntilIdr(u64 generation)` o `ResetAfterIdr(Vec<u8>)` que contenga **el propio IDR**), de modo que `run_writer` descarte solo los paquetes anteriores a la generación y **nunca** el IDR de recuperación; o hacer que `DiscardUntilIdr` no drene `try_recv()` y que el productor, tras `Full`, espere a un nuevo keyframe antes de reanudar. Nunca descartar `Quit` durante el drenaje.
5. **Foco y grab X11 (#6, #11, #12)**: comprobar los retornos de `XGrabPointer`/`XGrabKeyboard`/`XSetInputFocus` con `XSync` + `XGetInputFocus` y reintentar sobre `g_mpvWindow` (o usar `XSetInputFocus` en el hijo y `XSelectInput` en el padre); registrar `qWarning` si falla. Llamar `setOverlayActive(true)` también para overlays de stats (o usar una superficie QML nativa sobre el hijo en lugar de depender del stacking X). Alinear `XWarpPointer` con `streamCaptureRect` en vez de `XGetGeometry(window)` y solo cuando `rawInput` esté inactivo. Si XI 2.1 no está disponible, deshabilitar el `XWarpPointer` del bridge para no inyectar deltas sintéticos duplicados.
6. **Ciclo de vida y reloj (#9, #10, #13, #14)**: borrar `mpv-wid` y `mpv-pid` en `MpvVideoOutput::shutdown` y en cualquier fallo de `start`; validar que el `--wid` leído pertenece al `g_hostWindow` actual antes de usarlo. Sincronizar el reloj de mpv con el audio (p. ej. inyectar PTS compatibles mediante un demuxer con timestamps o coordinar `--untimed` con el reloj RTP del streamer en lugar de reproducir a velocidad de decodificación). Catalogar `EPIPE`/salida inesperada de mpv como error recuperable con relanzamiento acotado (o degradar sin matar la sesión si el audio ALSA sigue vivo). Conectar `set_paused` a un mecanismo real de pausa de mpv (IPC o cierre temporal de stdin controlado) y reiniciar `discarding`/`drain_pending` al reanudar.
