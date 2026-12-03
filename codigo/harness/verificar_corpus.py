#!/usr/bin/env python3
"""Verifica que el corpus coincida con su manifiesto.

Comprueba cantidad, estratos, tamanos y SHA-256. No ejecuta el parser.
"""

from __future__ import annotations

import hashlib
import json
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "corpus" / "manifest.jsonl"

filas = [json.loads(line) for line in MANIFEST.read_text(encoding="utf-8").splitlines() if line]
errores: list[str] = []

if len(filas) != 90:
    errores.append(f"se esperaban 90 vectores, hay {len(filas)}")

estratos = Counter(r["stratum"] for r in filas)
if estratos != {"valid": 60, "invalid": 29, "stress": 1}:
    errores.append(f"estratos inesperados: {dict(estratos)}")

esperados = Counter(r["expected"] for r in filas)
if esperados != {"ok": 61, "reject": 29}:
    errores.append(f"estados esperados inesperados: {dict(esperados)}")

verificados = 0
for r in filas:
    ruta = ROOT / "corpus" / r["path"]
    if not ruta.is_file():
        errores.append(f"{r['id']}: falta {ruta.relative_to(ROOT)}")
        continue
    datos = ruta.read_bytes()
    if len(datos) != r["bytes"]:
        errores.append(f"{r['id']}: {len(datos)} bytes, manifiesto dice {r['bytes']}")
        continue
    if hashlib.sha256(datos).hexdigest() != r["sha256"]:
        errores.append(f"{r['id']}: sha256 no coincide")
        continue
    verificados += 1

print(f"Corpus: {verificados}/{len(filas)} archivos verificados")
for e in errores:
    print("FAIL", e)
sys.exit(1 if errores else 0)
