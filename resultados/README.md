# Resultados

Registro de la campaña final: 91 entradas × 4 escenarios × 3 repeticiones =
1092 ejecuciones.

| Archivo | Contenido |
|---|---|
| `resultados-campaña.jsonl` | Una línea JSON por ejecución, con todas las métricas. |
| `resultados-casos.tsv` | Una fila por ejecución, en formato tabulado. |
| `resultados-media.tsv` | Medianas de tiempo, CPU, memoria pico y media por escenario. |
| `resultados-salida.tsv` | Frecuencia de estados finales por escenario. |
| `resultados-campaña-config.json` | Configuración, casos y hashes de los artefactos. |
| `resultados-smoke.jsonl` | Ejecución de humo previa a la campaña. |

Los TSV usan tabulador como separador. El registro final no contiene
`error_infra`: las filas afectadas por el lector del arnés se reejecutaron y se
documentaron en la tesis.

Los estados posibles son `ok`, `reject`, `panic`, `killed`, `oom_kill`,
`trap_memory`, `trap_fuel`, `trap_timeout` y `error_infra`.
