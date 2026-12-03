#!/usr/bin/env python3
"""Convierte resultados/resultados-campaña.jsonl en tablas TSV.

No ejecuta mediciones: solo agrega datos ya capturados. Escribe:
  resultados-media.tsv  medianas por celda de wall, cpu, pico y media
  resultados-salida.tsv   frecuencias de estados finales por celda
  resultados-casos.tsv     una fila por ejecución, con todos los campos
"""

from __future__ import annotations

import argparse
import csv
import json
import statistics
from collections import Counter, defaultdict
from pathlib import Path

CELLS = ("safe/docker", "safe/wasm", "fault/docker", "fault/wasm")
METRICS = ("wall_us", "cpu_us", "peak_rss_bytes", "mem_mean_bytes", "mem_samples")

ap = argparse.ArgumentParser(description=__doc__)
ap.add_argument("--input", type=Path, default=Path("resultados/resultados-campaña.jsonl"))
ap.add_argument("--out-dir", type=Path, default=Path("resultados"))
a = ap.parse_args()

rows = [json.loads(line) for line in a.input.read_text(encoding="utf-8").splitlines() if line]
by_cell: dict[str, list[dict]] = defaultdict(list)
for row in rows:
    by_cell[row["cell"]].append(row)

a.out_dir.mkdir(parents=True, exist_ok=True)

with (a.out_dir / "resultados-media.tsv").open("w", newline="", encoding="utf-8") as fh:
    w = csv.writer(fh, delimiter="\t")
    w.writerow(["celda", "n"] + [f"mediana_{m}" for m in METRICS] + ["limites"])
    for cell in CELLS:
        data = by_cell[cell]
        values = [statistics.median(r[m] for r in data if r[m] is not None) for m in METRICS]
        w.writerow([cell, len(data)] + [round(v) for v in values]
                   + [sum(bool(r["limit_hit"]) for r in data)])

with (a.out_dir / "resultados-salida.tsv").open("w", newline="", encoding="utf-8") as fh:
    w = csv.writer(fh, delimiter="\t")
    w.writerow(["celda", "estado_final", "n"])
    for cell in CELLS:
        for outcome, n in sorted(Counter(r["outcome"] for r in by_cell[cell]).items()):
            w.writerow([cell, outcome, n])

FIELDS = (
    "item", "stratum", "expected", "cell", "rep", "fault_mode", "outcome",
    "limit_hit", "canary_exposed", "rc", "status", "input_bytes",
    "alloc_bytes", "alloc_count", "peak_rss_bytes", "mem_mean_bytes",
    "mem_samples", "cpu_us", "wall_us", "fuel",
)
with (a.out_dir / "resultados-casos.tsv").open("w", newline="", encoding="utf-8") as fh:
    w = csv.DictWriter(fh, fieldnames=FIELDS, delimiter="\t", extrasaction="ignore")
    w.writeheader()
    for row in rows:
        w.writerow({k: "" if row.get(k) is None else row.get(k) for k in FIELDS})

print(f"Escritas 3 tablas en {a.out_dir} con {len(rows)} ejecuciones")
