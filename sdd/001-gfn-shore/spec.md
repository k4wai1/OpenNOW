# SPEC-001: `gfn-shore` — cliente mínimo GFN para `shore`

## Objetivo

Proporcionar un binario Rust mínimo (`gfn-shore`) y una TUI bash (`gfn-shore-tui`) que:

1. Verifique la sesión de GeForce NOW reutilizando la autenticación guardada por la aplicación oficial de OpenNOW.
2. Permita seleccionar la región de conexión y mida la latencia de cada una con sugerencia automática.
3. Inicie **Wuthering Waves** en la región elegida.
4. Exponga el vídeo en el formato más compatible con Intel HD 2000 / i965 Gen6 y capture teclado y ratón sin depender de Qt.

## Restricciones duras

- Usuario sin root; todo en espacio de usuario.
- Sin compilación local en el Celeron 847: build remoto en GitHub Actions sobre `voidlinux/voidlinux-musl`.
- Sin dependencias nuevas en la máquina: reutiliza `/usr/bin/mpv` (v0.42.0), `libva-intel-driver` (`i965`), `libX11`, ALSA y `dialog`/`fzf`.
- No mantener el fork Qt: queda solo como referencia de código (`specs/`, `opennow-qt/`, `native/`).
- Reutilizar el token/sesión de la app oficial; el cliente mínimo **no implementa login ni guarda secretos propios**.
- Cuando `OPENNOW_VIDEO_BACKEND=mpv`: **ningún decoder FFmpeg/VA-API dentro de `opennow-streamer`**; el bitstream H.264 Annex-B se envía a `/usr/bin/mpv` y el audio Opus→ALSA corre en el streamer.
- Vídeo: H.264 8-bit 4:2:0 SDR, 1280×720, 30 fps; `LIBVA_DRIVER_NAME=i965`, `/dev/dri/renderD128`, `--hwdec=vaapi`, `--gpu-context=x11egl`.

## Requisitos funcionales

### RF-1 Verificación de sesión
`gfn-shore auth` comprueba que `opennow-core` (proceso hijo lanzado con el mismo `~/.config/OpenNOW`) puede responder `settings.get` y `gfn.regions`/`gfn.publicCatalog` con una cuenta autenticada. Imprime usuario/estado sin exponer tokens. Si la sesión expiró, indica iniciar sesión en la app oficial.

### RF-2 Regiones, ping y sugerencia
`gfn-shore regions [--ping] [--samples N] [--auto]`:
- Obtiene la lista de regiones de `gfn.regions` (y `settings.providerRegions` como respaldo).
- Mide RTT de cada endpoint mediante TCP+TLS (varias muestras; ICMP suele estar filtrado), reporta p50, p95 y jitter.
- Calcula `score = p50 + 1.5 * jitter + 0.05 * p95` y ordena de mejor a peor.
- `--auto` selecciona la región de menor score y la aplica vía `settings.set` (`region`).

### RF-3 Catálogo y lanzamiento
`gfn-shore play [--region NAME|auto] [--game "Wuthering Waves"]`:
- RF-1 + RF-2 (si `--region auto` o no se especifica).
- Localiza el juego por título en el catálogo (`catalog.libraryPages.v1` / `gfn.publicCatalog` / `catalog.metadata.v1`), obtiene `catalogAppId` y `variantId`.
- Ejecuta `catalog.launch.inspect` y, si `decision.status == "ready"`, `session.create` con `runtimeCapabilities` de `streamer.detect`.
- Espera `session.poll` / `session.claim` hasta `status == 2|3`, ejecuta `streamer.prepare` y `streamer.start`.
- Bloquea hasta `Ctrl+C` o `gfn-shore stop`, enviando `streamer.stop` y `session.stop`.

### RF-4 Salida de vídeo y audio
- `opennow-streamer` con `OPENNOW_VIDEO_BACKEND=mpv` lanza `/usr/bin/mpv` con los flags validados y writer no bloqueante (64 KiB) con descarte limpio hasta el siguiente IDR.
- SPS/PPS en banda antes de cada IDR, incluidos cambios de resolución.
- `LinuxSession::start_audio_only` decodifica Opus y envía a ALSA directo; `mpv` corre con `--no-audio`.

### RF-5 Entrada de teclado y ratón sin Qt
- Ratón: `LinuxXInputController` (`XI_RawMotion` / `XI_RawButtonPress` / `XI_RawButtonRelease`) sobre la raíz X11.
- Teclado: hilo X11 en `opennow-streamer-platform` cuando `OPENNOW_MPV_INPUT_OWNER=streamer`: localiza la ventana de `mpv` por `_NET_WM_PID`, envía `_NET_ACTIVE_WINDOW`, hace `XGrabKeyboard`, reintenta cada 400 ms si MangoWC cambia el foco, traduce keycode→VK con la tabla `usPositionKeys` y publica `CapturedInput::Key` en la misma `CapturedInputQueue`.
- Sin `XWarpPointer` duplicado; el recentrado lo gestiona el raw input existente.

### RF-6 TUI bash
`gfn-shore-tui` ofrece menú con `dialog`: Verificar sesión → Medir/escoger región → Elegir juego (por defecto Wuthering Waves) → Conectar → Mostrar estado; `Ctrl+C` corta limpiamente.

## Criterios de aceptación

1. `gfn-shore auth` devuelve `ok=true` con la cuenta ya logueada en la app oficial, sin pedir credenciales.
2. `gfn-shore regions --ping` imprime todas las regiones con p50/p95/jitter y `--auto` elige la de menor score.
3. `gfn-shore play --game "Wuthering Waves"` entra en partida con `/tmp/opennow-mpv*.log` mostrando `[mpv-out] first Annex-B frame written`, sin `opus decoder error`, sin `va_openDriver` en el streamer y con `mpv` sosteniendo `/dev/dri/renderD128`.
4. El teclado llega al juego incluso tras cambiar de foco en MangoWC; el ratón responde sin `cannot grab mouse`.
5. `Ctrl+C` termina `mpv`, `opennow-streamer` y `opennow-core` sin procesos huérfanos.
6. Artefacto compilado en GitHub Actions `voidlinux/voidlinux-musl`, intérprete `/lib/ld-musl-x86_64.so.1`, sin compilar en `shore`.
