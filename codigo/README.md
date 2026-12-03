# Código

## Parser

`parser/` es un crate Rust sin dependencias de red en ejecución. Los perfiles se
seleccionan al compilar:

```bash
cd parser

# Variante segura (por defecto)
cargo build --release

# Variante de laboratorio
cargo build --release --no-default-features --features fault
```

Para WASI, con el target `wasm32-wasip1` instalado:

```bash
cargo build --release --target wasm32-wasip1
cargo build --release --target wasm32-wasip1 --no-default-features --features fault
```

## Arnés

`harness/` contiene:

- `verificar_corpus.py`: comprueba cantidad, estratos, tamaños y SHA-256.
- `verificar.sh`: estados esperados, paridad nativo/WASI y disparadores.
- `campaña.py`: calibración, smoke, campaña y replay.
- `analyze.py`: convierte el JSONL en las tablas TSV.

El corpus no se incluye en este repositorio; descárgalo según
`corpus/ORIGEN.txt` antes de ejecutar la verificación.

Se ejecuta desde la raíz del repositorio. `verificar.sh` espera los binarios en
`codigo/parser/target/release/` y `codigo/parser/target/wasm32-wasip1/release/`,
y `wasmtime` disponible en el `PATH`.
