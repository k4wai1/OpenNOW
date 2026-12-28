# DESIGN-001: Arquitectura de `gfn-shore`

## Vista general

```
gfn-shore (binario Rust, CLI JSON)
  │  spawn + JSON-RPC por stdin/stdout
  ▼
opennow-core (binario del artefacto, mismo ~/.config/OpenNOW)
  │  CredentialVault (libsecret / fallback-sessions) -> sesión GFN
  │  CloudMatch: gfn.regions, catalog.*, session.create/poll/claim, streamer.prepare/start
  │  spawn
  ▼
opennow-streamer (OPENNOW_VIDEO_BACKEND=mpv, OPENNOW_MPV_INPUT_OWNER=streamer)
  ├─ NVST/RTSP + H.264 Annex-B -> /usr/bin/mpv (VA-API DRM zero-copy, --no-audio)
  ├─ LinuxSession::start_audio_only -> Opus -> ALSA
  ├─ LinuxXInputController (XI_RawMotion / botones)
  └─ LinuxX11KeyboardController (XGrabKeyboard + _NET_ACTIVE_WINDOW + keycode->VK)
```

## Decisiones

- **Reutilizar `opennow-core` como proceso JSON-RPC** en vez de enlazar sus módulos como librería: evita refactorizar `main.rs`, comparte exactamente el vault de credenciales de la app oficial y mantiene intacta la negociación CloudMatch/catálogo.
- **Reutilizar `opennow-streamer`** vía `streamer.start` de core: conserva NVST, RTSP, SCTP/DTLS y el backend `linux_mpv.rs` ya validado.
- **Ping TCP+TLS reutilizando core** (`network.regions.list` + `network.regions.ping`, que ya mide HTTPS RTT real contra cada edge y sortea VPN/proxy): el CLI llama `network.regions.ping` `--samples` veces, calcula p50/p95/jitter y puntúa `score = p50 + 1.5*jitter + 0.05*p95`. Sin código HTTP nuevo ni dependencias de TLS.
- **Teclado dentro del streamer**: al no existir Qt, `MpvVideoBridge` desaparece; `linux_x11_keyboard.rs` hace las mismas funciones (activación `_NET_ACTIVE_WINDOW`, `XGrabKeyboard`, self-healing 400 ms) y alimenta directamente `CapturedInputQueue` con la tabla `usPositionKeys` portada de `PhysicalKeyMapData.h`.
- **Sin secretos nuevos**: el CLI nunca escribe ni imprime tokens; solo lee el estado que expone `opennow-core`.

## Módulos

| Ruta | Responsabilidad |
|---|---|
| `native/gfn-shore/src/main.rs` | Parser CLI (`auth`, `regions`, `catalog`, `play`, `status`, `stop`) y señales |
| `native/gfn-shore/src/core_rpc.rs` | Spawn de `opennow-core`, cliente JSON-RPC con ids y timeouts |
| `native/gfn-shore/src/regions.rs` | Ping TCP+TLS, estadísticas y ranking |
| `native/gfn-shore/src/catalog.rs` | Búsqueda de Wuthering Waves y extracción de `catalogAppId`/`variantId` |
| `native/gfn-shore/src/launch.rs` | Flujo `launch.inspect` → `session.create` → `poll/claim` → `streamer.prepare/start` |
| `native/gfn-shore/gfn-shore-tui` | TUI bash sobre `dialog` |
| `opennow-streamer-platform/src/linux_x11_keyboard.rs` | Captura de teclado X11 y autocuración de foco para `mpv` |

## Flujo de datos de entrada

- Ratón y botones: `linux_xinput.rs` → `CapturedInputQueue` → `MediaRuntime` → NVST UDP no confiable.
- Teclado: `linux_x11_keyboard.rs` → misma `CapturedInputQueue` (evita duplicar/reordenar eventos respecto al ratón).
- La activación de ventana se hace sobre la ventana X de `mpv` (sin `--wid`), encontrada por `_NET_WM_PID` == PID publicado en `opennow-mpv-pid`.
