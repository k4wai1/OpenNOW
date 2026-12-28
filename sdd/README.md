# SDD — Specification-Driven Development

Este directorio contiene las especificaciones ejecutables del proyecto `gfn-shore`.

Cada cambio sigue el ciclo:

1. `NNN-nombre/spec.md` — qué debe hacer el sistema, restricciones y criterios de aceptación verificables.
2. `NNN-nombre/design.md` — arquitectura, flujo de datos, módulos y decisiones.
3. `NNN-nombre/tasks.md` — desglose de implementación y verificación.

El código solo se considera completo cuando los criterios de aceptación de `spec.md` están verificados y `tasks.md` refleja el estado real.

## Índice

| ID | Especificación | Estado |
|---|---|---|
| [001-gfn-shore](001-gfn-shore/spec.md) | Cliente mínimo Rust + TUI bash para GFN en `shore` (Void musl / i965) | Implementado |

## Referencia histórica

`specs/00..05` y `sdd/` conviven: `specs/` documenta el fork Qt como referencia consultable; `sdd/` gobierna esta implementación mínima.
