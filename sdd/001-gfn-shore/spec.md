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

### RF-5 Entrada de teclado y ratón 100 % Wayland nativa
- Sin Xlib, XInput2, `XGrabKeyboard`, `_NET_ACTIVE_WINDOW`, re-grab de foco ni `--wid`; sin `/dev/input` ni grupo `input`.
- Superficie overlay transparente `zwlr_layer_shell_v1` (`Overlay`, anclada a los 4 bordes, `exclusive_zone = -1`, `keyboard_interactivity = Exclusive`) con buffer `wp_single_pixel_buffer_manager_v1` RGBA (0,0,0,0) escalado por `wp_viewporter` y `wl_region` de entrada completa.
- Teclado `wl_keyboard`: scancodes **evdev directos** (sin offset +8) mapeados a VK de Windows; registro de teclas pulsadas y `key_up` de todas al perder foco, soltar captura o salir; `zwp_keyboard_shortcuts_inhibit_manager_v1` activo durante la captura.
- Ratón `wl_pointer` + `zwp_relative_pointer_manager_v1` (`dx_unaccel`/`dy_unaccel` con acumulación de fracción) + `zwp_pointer_constraints_v1` (`lock_pointer` persistente); cursor oculto, botones 1–5 y rueda (`axis_value120` preferido sobre `axis`).
- Logs explícitos de `[wl-input] pointer locked/unlocked` y `shortcut inhibitor active/inactive`.
- `Ctrl+Shift+G` alterna captura ON/OFF sin matar `mpv` ni NVST; al salir se destruyen los objetos Wayland.
- `mpv` permanece como pantalla fullscreen muda XWayland (`x11egl`, sin `--wid`) debajo del overlay Wayland; fallback documentado `--input-surface=toplevel` si `lock_pointer`/`inhibit_shortcuts` exigiera `xdg_toplevel` en MangoWC.

### RF-6 TUI bash
`gfn-shore-tui` ofrece menú con `dialog`: Verificar sesión → Medir/escoger región → Elegir juego (por defecto Wuthering Waves) → Conectar → Mostrar estado; `Ctrl+C` corta limpiamente.

## Criterios de aceptación

1. `gfn-shore auth` devuelve `ok=true` con la cuenta ya logueada en la app oficial, sin pedir credenciales.
2. `gfn-shore regions --ping` imprime todas las regiones con p50/p95/jitter y `--auto` elige la de menor score.
3. `gfn-shore play --game "Wuthering Waves"` entra en partida con `/tmp/opennow-mpv*.log` mostrando `[mpv-out] first Annex-B frame written`, sin `opus decoder error`, sin `va_openDriver` en el streamer y con `mpv` sosteniendo `/dev/dri/renderD128`.
4. En `[wl-input]` aparecen `overlay configured`, `shortcut inhibitor active` y `pointer locked`; el teclado (WASD/Alt) y el ratón relativo responden tras cambiar de foco en MangoWC sin re-grabs; `Ctrl+Shift+G` devuelve ratón/atajos sin teclas pegadas.
5. `Ctrl+C` termina `mpv`, `opennow-streamer`, `opennow-core` y el overlay Wayland sin procesos huérfanos.
6. Artefacto compilado en GitHub Actions `voidlinux/voidlinux-musl`, intérprete `/lib/ld-musl-x86_64.so.1`, sin compilar en `shore`.
