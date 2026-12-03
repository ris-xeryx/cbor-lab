# cbor-lab

Parser CBOR de telemetría para comparar la contención de recursos en Docker
(cgroups v2) y Wasmtime (WASI), sobre Linux ARM64 emulado con QEMU TCG.

El mismo código fuente se compila en dos variantes:

- `safe`: línea base, sin fallos inducidos.
- `fault`: variante de laboratorio con modos `off`, `alloc`, `loop`, `panic` y `canary`.

## Contenido

| Carpeta | Qué contiene |
|---|---|
| `codigo/parser/` | Crate Rust del parser y sus dos perfiles. |
| `codigo/harness/` | Verificación, campaña, replay y análisis. |
| `corpus/` | `ORIGEN.txt` con el repositorio público del corpus. |
| `resultados/` | Registro de la campaña y tablas agregadas. |
| `figuras/` | Diagramas usados en la tesis. |

## Reproducción rápida

```bash
cd codigo/parser
cargo build --release
cargo build --release --no-default-features --features fault
```

El arnés no tiene dependencias de Python externas. Desde la raíz:

```bash
python3 codigo/harness/verificar_corpus.py
bash codigo/harness/verificar.sh
python3 codigo/harness/campaña.py --calibrate-only
```

La campaña completa usa 91 entradas, cuatro escenarios y tres repeticiones:
1092 ejecuciones. Los detalles de compilación y ejecución están en
`codigo/README.md`.

## Corpus y licencias

El corpus no se redistribuye en este repositorio. Los 90 vectores se obtienen
de `cbor-wg/cbor-test-vectors`, con licencia BSD-2-Clause; el repositorio y los
commits usados están en `corpus/ORIGEN.txt`. El código propio se distribuye con
licencia MIT; véase `LICENSE`.

Los resultados describen esta pila y esta VM con QEMU TCG; no representan
hardware ARM64 físico ni constituyen una auditoría de seguridad.
