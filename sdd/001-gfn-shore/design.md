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
opennow-streamer (OPENNOW_VIDEO_BACKEND=mpv, OPENNOW_INPUT_BACKEND=wayland)
  ├─ NVST/RTSP + H.264 Annex-B -> /usr/bin/mpv (VA-API DRM zero-copy, --fullscreen, --no-audio, sin --wid)
  ├─ LinuxSession::start_audio_only -> Opus -> ALSA
  ├─ linux_wayland_input.rs (overlay layer_shell + wl_keyboard + relative_pointer + lock_pointer)
  └─ CapturedInputQueue -> NVST UDP no confiable
```

## Decisiones

- **Reutilizar `opennow-core` como proceso JSON-RPC** en vez de enlazar sus módulos como librería: evita refactorizar `main.rs`, comparte exactamente el vault de credenciales de la app oficial y mantiene intacta la negociación CloudMatch/catálogo.
- **Reutilizar `opennow-streamer`** vía `streamer.start` de core: conserva NVST, RTSP, SCTP/DTLS y el backend `linux_mpv.rs` ya validado.
- **Ping TCP+TLS reutilizando core** (`network.regions.list` + `network.regions.ping`, que ya mide HTTPS RTT real contra cada edge y sortea VPN/proxy): el CLI llama `network.regions.ping` `--samples` veces, calcula p50/p95/jitter y puntúa `score = p50 + 1.5*jitter + 0.05*p95`. Sin código HTTP nuevo ni dependencias de TLS.
- **Frontend de entrada 100 % Wayland nativo**: `linux_wayland_input.rs` usa `wayland-client` 0.31 con backend pure-Rust (`wayland-backend` sin `client_system`, sin `libwayland-client.so`), `wayland-protocols` (pointer_constraints, relative_pointer, keyboard_shortcuts_inhibit, single_pixel_buffer, viewporter) y `wayland-protocols-wlr` (layer_shell). Vive en el mismo proceso que `CapturedInputQueue`, evitando IPC.
- **Sin `--wid` ni X11 para entrada**: `mpv` crea su propia ventana XWayland fullscreen (`x11egl` / VA-API DRM) debajo del overlay Wayland; el overlay recibe foco exclusivo de teclado y puntero, y `Ctrl+Shift+G` libera la captura sin tocar `mpv`.
- **Evdev directo**: `wl_keyboard::key` entrega scancodes evdev (sin el `+8` de X11); se mapean con `US_POSITION_KEYS[scancode]`.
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
| `opennow-streamer-platform/src/linux_wayland_input.rs` | Overlay Wayland, teclado/puntero nativos, inhibitor y pointer lock |

## Flujo de datos de entrada

- Ratón y teclado: `linux_wayland_input.rs` → `CapturedInputQueue` → `MediaRuntime` → NVST UDP no confiable.
- `OPENNOW_INPUT_BACKEND=wayland` desactiva `LinuxXInputController` y el grab X11, y hace que `mpv` arranque con `--fullscreen` sin `--wid`.
