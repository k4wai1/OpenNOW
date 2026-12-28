# SDD-001 Apéndice A: fallbacks de superficie de entrada

`gfn-shore` usa por defecto `zwlr_layer_shell_v1` (`layer::Overlay`) para la superficie transparente de entrada (`--input-surface=layer`).

Si MangoWC/wlroots rechaza `lock_pointer` o `inhibit_shortcuts` sobre `layer_shell`, el interruptor `--input-surface=toplevel` permite usar una superficie `xdg_toplevel` fullscreen transparente sin reescribir el bucle de eventos: se sustituye únicamente la creación de `zwlr_layer_surface_v1` por `xdg_surface`/`xdg_toplevel` (`set_fullscreen`) y se mantiene idéntico el resto del pipeline (`wl_keyboard`, `zwp_relative_pointer_v1`, `zwp_pointer_constraints_v1`, `zwp_keyboard_shortcuts_inhibit_manager_v1`).

Diagnóstico: `WAYLAND_DEBUG=1 gfn-shore ... 2>/tmp/gfn-wl.log` y buscar `locked`, `unlocked`, `shortcut_inhibitor` o `error`.
