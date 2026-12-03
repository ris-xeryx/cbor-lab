#!/usr/bin/env bash
# Verificación previa a la campaña final. Se ejecuta en la VM, desde la raíz
# del proyecto, con los cuatro binarios compilados. No mide rendimiento y no
# escribe resultados: comprueba estados, paridad y disparadores.
set -u
cd "$(dirname "$0")/../.." || exit 1

SAFE=codigo/parser/target/release/cbor-lab-safe
FAULT=codigo/parser/target/release/cbor-lab-fault
LOG=/tmp/verificacion-paridad.log
fallos=0

echo "1) estados esperados del perfil seguro"
python3 - "$SAFE" <<'PY'
import json, subprocess, sys
from pathlib import Path

binario = Path(sys.argv[1])
filas = [json.loads(l) for l in Path('corpus/manifest.jsonl').read_text(encoding='utf-8').splitlines() if l]
malos = []
for r in filas:
    p = subprocess.run([str(binario), 'parse', str(Path('corpus') / r['path'])],
                       capture_output=True, text=True)
    lineas = [l for l in p.stdout.splitlines() if l.startswith('{')]
    estado = json.loads(lineas[-1])['status'] if lineas else f'rc={p.returncode}'
    if estado != r['expected']:
        malos.append(f"{r['id']}: esperado {r['expected']}, obtenido {estado}")
print(f"   {len(filas) - len(malos)}/{len(filas)} OK")
for x in malos:
    print('   FAIL', x)
sys.exit(1 if malos else 0)
PY
[ $? -eq 0 ] || fallos=$((fallos + 1))

echo "2) paridad nativo/WASI (90 vectores x 2 perfiles)"
IDS=$(python3 -c "import json; print(' '.join(json.loads(l)['id'] for l in open('corpus/manifest.jsonl') if l.strip()))")
: > "$LOG"
paridad_fallos=0
total=0

for perfil in safe fault; do
  binario="cbor-lab-$perfil"
  for id in $IDS; do
    nativo=(codigo/parser/target/release/$binario parse)
    wasm=(wasmtime run --dir . codigo/parser/target/wasm32-wasip1/release/$binario.wasm parse)
    if [ "$perfil" = "fault" ]; then
      nativo+=(--fault-mode off)
      wasm+=(--fault-mode off)
    fi
    nativo+=(corpus/items/$id.cbor)
    wasm+=(corpus/items/$id.cbor)

    "${nativo[@]}" >/tmp/paridad-n.json 2>/tmp/paridad-n.err; nrc=$?
    "${wasm[@]}" >/tmp/paridad-w.json 2>/tmp/paridad-w.err; wrc=$?

    n=$(grep '^{' /tmp/paridad-n.json | tail -1)
    w=$(grep '^{' /tmp/paridad-w.json | tail -1)

    ok=1
    [ "$nrc" -eq "$wrc" ] || ok=0
    [ "$n" = "$w" ] || ok=0
    if [ "$perfil" = "safe" ]; then
      grep -q '"alloc_bytes":0' /tmp/paridad-n.json || ok=0
      grep -q '"alloc_bytes":0' /tmp/paridad-w.json || ok=0
    fi

    total=$((total + 1))
    if [ "$ok" -eq 1 ]; then
      printf 'OK   %-5s %s\n' "$perfil" "$id" >> "$LOG"
    else
      printf 'FAIL %-5s %s rc=%s/%s\n' "$perfil" "$id" "$nrc" "$wrc" >> "$LOG"
      printf '  N: %s\n  W: %s\n' "$n" "$w" >> "$LOG"
      cat /tmp/paridad-n.err /tmp/paridad-w.err >> "$LOG"
      paridad_fallos=$((paridad_fallos + 1))
    fi
  done
done

printf 'TOTAL: %s/%s OK\n' "$((total - paridad_fallos))" "$total" | tee -a "$LOG"
if [ "$paridad_fallos" -ne 0 ]; then
  grep '^FAIL' "$LOG"
  fallos=$((fallos + 1))
fi

echo "3) disparadores del perfil con fallos (binario nativo)"
export LAB_CANARY=LAB-CANARY-7F3A
UMBRAL=134217728

salida=$("$FAULT" parse --fault-mode alloc --fault-alloc-threshold "$UMBRAL" \
  corpus/items/invalid-0008.cbor 2>&1)
if echo "$salida" | grep -q '"status":"reject"' &&
   echo "$salida" | grep -q '"alloc_bytes":134217728'; then
  echo "   alloc: OK"
else
  echo "   alloc: FAIL"; fallos=$((fallos + 1))
fi

timeout 1s "$FAULT" parse --fault-mode loop corpus/items/invalid-0028.cbor \
  >/dev/null 2>&1
rc=$?
if [ $rc -eq 124 ]; then echo "   loop: OK"; else
  echo "   loop: FAIL rc=$rc"; fallos=$((fallos + 1))
fi

"$FAULT" parse --fault-mode panic corpus/items/invalid-0029.cbor \
  >/dev/null 2>&1
rc=$?
if [ $rc -eq 134 ]; then echo "   panic: OK"; else
  echo "   panic: FAIL rc=$rc"; fallos=$((fallos + 1))
fi

salida=$("$FAULT" parse --fault-mode canary corpus/items/invalid-0028.cbor 2>&1)
if echo "$salida" | grep -q 'LAB-CANARY-7F3A' &&
   echo "$salida" | grep -q '"status":"reject"'; then
  echo "   canary: OK"
else
  echo "   canary: FAIL"; fallos=$((fallos + 1))
fi

echo "Verificación: $fallos fallos"
[ $fallos -eq 0 ]
