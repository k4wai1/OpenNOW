# TASKS-001: Implementación de `gfn-shore`

- [x] T1 Documentación SDD (`spec.md`, `design.md`, `tasks.md`, `sdd/README.md`)
- [x] T2 Crate `native/gfn-shore` (CLI + CoreRpc + regions/ping + catalog + launch)
- [x] T3 `linux_x11_keyboard.rs` en `opennow-streamer-platform` y enganche en `spawn_embedded_linux_mpv`
- [x] T4 Script bash `gfn-shore-tui`
- [x] T5 Workflow GitHub Actions `build-gfn-shore.yml` + script `scripts/build-gfn-shore.sh` (Void musl, caché, artefacto)
- [ ] T6 Build remoto en verde, descarga e instalación en `shore`
- [ ] T7 Verificación de los criterios de aceptación AC-1..AC-6 con la sesión real

## Notas de verificación

- Comprobar `va_openDriver` ausente en stdout de `gfn-shore`: solo `mpv` abre `/dev/dri/renderD128`.
- Comprobar teclado tras `Alt+Tab` / cambio de foco en MangoWC.
- Comprobar que `Ctrl+C` no deja procesos `mpv`, `opennow-streamer` ni `opennow-core`.
