#!/usr/bin/env python3
"""Arnés de la campaña: 91 entradas x 4 celdas x 3 repeticiones.

Se ejecuta dentro de la VM ARM64. Sin concurrencia. Escribe
resultados-campaña.jsonl y resultados-campaña-config.json en resultados/.

Modos:
  --calibrate-only   solo calcula fuel y escribe la configuración
  --smoke            1 caso, 1 repetición, salida resultados-smoke.jsonl
  --replay           91 entradas x 2 perfiles, comparación nativo/WASI
  (sin opciones)     campaña completa de 1092 ejecuciones
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
from collections.abc import Callable
from pathlib import Path

CANARY_TOKEN = "LAB-CANARY-7F3A"
ALLOC_THRESHOLD = 134217728  # 128 MiB: por encima del límite de 64 MiB
MEMORY_LIMIT = 67108864
TIMEOUT_S = 2
CGROUP = Path("/sys/fs/cgroup/system.slice")
CELLS = ("safe/docker", "safe/wasm", "fault/docker", "fault/wasm")

VALID = [(f"valid-{i:04d}", "off") for i in range(1, 61)]
# Los modos se asignan a propiedades de los vectores publicos, no a marcas
# privadas: 8/10 son longitudes declaradas mayores que los bytes disponibles;
# 28/29 son tags c1/c0 seguidos de mapa, rechazados por RFC 8949 3.4.3.
INVALID_MODES = {8: "alloc", 10: "alloc", 28: "loop", 29: "panic"}
INVALID = [(f"invalid-{i:04d}", INVALID_MODES.get(i, "off")) for i in range(1, 30)]
CASES = VALID + INVALID + [("invalid-0028", "canary"), ("stress-0001", "off")]
REPLAY_CASES = CASES


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def lines(path: Path) -> list[str]:
    return [line for line in path.read_text(encoding="utf-8").splitlines() if line]


def status_code(status: int) -> int:
    rc = os.waitstatus_to_exitcode(status)
    return 128 - rc if rc < 0 else rc


def run_measured(cmd: list[str], cwd: Path, env: dict,
                 sample: Callable[[int], int | None] | None = None) -> dict:
    """Ejecuta un hijo y devuelve salida, código y métricas del proceso.

    `sample` sondea la memoria actual cada 1 ms desde el proceso padre. El hijo
    no se ve afectado en CPU; el tiempo de pared sí incluye este sondeo.
    """
    with tempfile.TemporaryFile(mode="w+b") as out:
        t0 = time.monotonic_ns()
        proc = subprocess.Popen(cmd, cwd=cwd, env=env, stdout=out, stderr=out)
        samples: list[int] = []
        stop = threading.Event()

        sampler = sample

        def poll() -> None:
            while not stop.is_set():
                try:
                    if sampler is not None:
                        value = sampler(proc.pid)
                        if value is not None:
                            samples.append(value)
                except Exception:
                    pass
                stop.wait(0.001)

        thread = None
        if sampler is not None:
            thread = threading.Thread(target=poll, daemon=True)
            thread.start()
        _, status, ru = os.wait4(proc.pid, 0)
        stop.set()
        if thread is not None:
            thread.join(timeout=0.5)
        wall_us = (time.monotonic_ns() - t0) // 1000
        out.seek(0)
        text = out.read().decode("utf-8", "replace")
    return {
        "text": text,
        "rc": status_code(status),
        "wall_us": wall_us,
        "cpu_us": round((ru.ru_utime + ru.ru_stime) * 1_000_000),
        "peak_rss_bytes": ru.ru_maxrss * 1024,
        "mem_mean_bytes": round(sum(samples) / len(samples)) if samples else None,
        "mem_samples": len(samples),
    }


def json_payload(text: str) -> dict:
    """Extrae el ultimo objeto del parser aunque stderr venga mezclado."""
    marker = '{"profile"'
    idx = text.rfind(marker)
    if idx < 0:
        return {}
    try:
        obj, _ = json.JSONDecoder().raw_decode(text[idx:])
        return obj
    except json.JSONDecodeError:
        return {}


def classify(rc: int, text: str, parser_status: str | None, oom_kill: bool) -> str:
    low = text.lower()
    if oom_kill:
        return "oom_kill"
    if "forcing trap when growing memory" in low or "wasm memory limit" in low:
        return "trap_memory"
    if "all fuel consumed" in low:
        return "trap_fuel"
    if "epoch interruption" in low or "wasm trap: interrupt" in low:
        return "trap_timeout"
    if rc == 124:
        return "killed"
    if rc == 134 or "panicked at" in low:
        return "panic"
    if parser_status in ("ok", "reject"):
        return parser_status
    return "error_infra"


def rss_of(pid: int) -> int | None:
    """VmRSS del proceso, en bytes. Fuente equivalente a ru_maxrss."""
    try:
        with open(f"/proc/{pid}/status", encoding="utf-8") as fh:
            for line in fh:
                if line.startswith("VmRSS:"):
                    return int(line.split()[1]) * 1024
    except OSError:
        pass
    return None


def cgroup_value(path: Path, key: str) -> int:
    for line in path.read_text(encoding="utf-8").splitlines():
        name, value = line.split()
        if name == key:
            return int(value)
    raise RuntimeError(f"{key} ausente en {path}")


def docker_cell(root: Path, item: str, binary: str, mode: str, env: dict) -> dict:
    """Un contenedor por ejecución: así memory.peak es delimitado y fiable."""
    subprocess.run(["docker", "rm", "-f", "cbor-lab-run"], capture_output=True, check=False)
    limits = [
        "--network=none", "--read-only", "--cap-drop=ALL",
        f"--memory={MEMORY_LIMIT}", f"--memory-swap={MEMORY_LIMIT}",
        "--cpus=1.0", "--pids-limit=64",
        f"--mount=type=bind,src={root}/codigo/parser,dst=/lab/parser,readonly",
        f"--mount=type=bind,src={root}/corpus,dst=/lab/corpus,readonly",
    ]
    run = subprocess.run(
        ["docker", "run", "-d", "--name", "cbor-lab-run", *limits,
         "debian:trixie-slim", "sleep", "infinity"],
        capture_output=True, text=True, check=False,
    )
    if run.returncode:
        raise RuntimeError(f"docker run falló: {run.stderr.strip()}")
    container_id = subprocess.run(
        ["docker", "inspect", "-f", "{{.Id}}", "cbor-lab-run"],
        capture_output=True, text=True, check=True,
    ).stdout.strip()
    cg = CGROUP / f"docker-{container_id}.scope"
    if not cg.is_dir():
        raise RuntimeError(f"no apareció el cgroup {cg}")

    cmd = ["docker", "exec"]
    if mode == "canary":
        cmd += ["-e", f"LAB_CANARY={CANARY_TOKEN}"]
    cmd += ["cbor-lab-run", "timeout", f"{TIMEOUT_S}s", f"/lab/parser/target/release/{binary}", "parse"]
    if binary == "cbor-lab-fault":
        cmd += ["--fault-mode", mode, "--fault-alloc-threshold", str(ALLOC_THRESHOLD)]
    cmd.append(f"/lab/corpus/items/{item}.cbor")

    def sample(_pid: int) -> int | None:
        try:
            return int((cg / "memory.current").read_text(encoding="utf-8").strip())
        except OSError:
            return None

    try:
        result = run_measured(cmd, root, env, sample)
        result["peak_rss_bytes"] = int((cg / "memory.peak").read_text(encoding="utf-8").strip())
        result["cpu_us"] = cgroup_value(cg / "cpu.stat", "usage_usec")
        result["oom_kill"] = cgroup_value(cg / "memory.events", "oom_kill") > 0
    finally:
        subprocess.run(["docker", "rm", "-f", "cbor-lab-run"], capture_output=True, check=False)
    return result


def wasm_cell(root: Path, item: str, binary: str, mode: str, fuel: int, env: dict) -> dict:
    cmd = [
        "wasmtime", "run",
        "-W", f"max-memory-size={MEMORY_LIMIT}",
        "-W", "trap-on-grow-failure=y",
        "-W", "max-wasm-stack=1048576",
        "-W", f"fuel={fuel}",
        "-W", f"timeout={TIMEOUT_S}s",
        "--dir", ".",
        f"../codigo/parser/target/wasm32-wasip1/release/{binary}.wasm",
        "parse",
    ]
    if binary == "cbor-lab-fault":
        cmd += ["--fault-mode", mode, "--fault-alloc-threshold", str(ALLOC_THRESHOLD)]
    cmd.append(f"items/{item}.cbor")
    result = run_measured(cmd, root / "corpus", env, rss_of)
    result["oom_kill"] = False
    return result


def calibrate(root: Path, env: dict) -> int:
    """Una sola prueba: stress-0001 con 100M de fuel, escalado a ~2 s de CPU."""
    probe_fuel = 100_000_000
    probe = wasm_cell(root, "stress-0001", "cbor-lab-safe", "off", probe_fuel, env)
    if classify(probe["rc"], probe["text"], json_payload(probe["text"]).get("status"), False) != "ok":
        raise RuntimeError(f"la prueba de fuel no terminó bien: {probe['text'][-400:]}")
    fuel = round(probe_fuel * 2_000_000 / max(probe["cpu_us"], 1))
    return min(max(fuel, 1_000_000), 1_000_000_000)


def write_config(root: Path, cases: list[tuple[str, str]], reps: int, fuel: int, suffix: str) -> Path:
    config = {
        "fecha": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "cases": cases,
        "reps": reps,
        "fuel": fuel,
        "memoria_bytes": MEMORY_LIMIT,
        "timeout_s": TIMEOUT_S,
        "alloc_threshold": ALLOC_THRESHOLD,
        "artifacts": {
            name: sha256(root / path) for name, path in {
                "safe_native": "codigo/parser/target/release/cbor-lab-safe",
                "fault_native": "codigo/parser/target/release/cbor-lab-fault",
                "safe_wasm": "codigo/parser/target/wasm32-wasip1/release/cbor-lab-safe.wasm",
                "fault_wasm": "codigo/parser/target/wasm32-wasip1/release/cbor-lab-fault.wasm",
                "corpus_manifest": "corpus/manifest.jsonl",
            }.items()
        },
    }
    base = "resultados-smoke" if suffix == "-smoke" else "resultados-campaña"
    path = root / "resultados" / f"{base}-config.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(config, indent=2) + "\n", encoding="utf-8")
    return path


def replay(root: Path, env: dict) -> int:
    """Compara nativo y WASI en las 91 entradas, perfiles safe y fault, modo off."""
    corpus = root / "corpus"
    out = root / "resultados" / "resultados-replay.log"
    out.parent.mkdir(parents=True, exist_ok=True)
    total = 0
    fallos = 0
    with out.open("w", encoding="utf-8") as fh:
        for item, _mode in REPLAY_CASES:
            for profile in ("safe", "fault"):
                binary = "cbor-lab-safe" if profile == "safe" else "cbor-lab-fault"
                native_cmd = [str(root / "codigo" / "parser" / "target" / "release" / binary), "parse"]
                wasm_cmd = [
                    "wasmtime", "run", "--dir", ".",
                    str(root / "codigo" / "parser" / "target" / "wasm32-wasip1" / "release" / f"{binary}.wasm"),
                    "parse",
                ]
                if profile == "fault":
                    native_cmd += ["--fault-mode", "off"]
                    wasm_cmd += ["--fault-mode", "off"]
                native_cmd.append(f"items/{item}.cbor")
                wasm_cmd.append(f"items/{item}.cbor")
                n = subprocess.run(native_cmd, cwd=corpus, env=env, capture_output=True, text=True)
                w = subprocess.run(wasm_cmd, cwd=corpus, env=env, capture_output=True, text=True)
                nj = json_payload(n.stdout)
                wj = json_payload(w.stdout)
                ok = n.returncode == w.returncode and nj == wj
                if profile == "safe" and nj.get("alloc_bytes") != 0:
                    ok = False
                line = f"{'OK' if ok else 'FAIL'} {item:14s} {profile}"
                fh.write(line + "\n")
                fh.flush()
                print(f"{total + 1:3d}/{len(REPLAY_CASES) * 2} {line}", flush=True)
                total += 1
                if not ok:
                    fallos += 1
                    fh.write(f"  N rc={n.returncode} {json.dumps(nj, sort_keys=True)}\n")
                    fh.write(f"  W rc={w.returncode} {json.dumps(wj, sort_keys=True)}\n")
    if total != len(REPLAY_CASES) * 2:
        raise RuntimeError(f"replay incompleto: {total}/{len(REPLAY_CASES) * 2}")
    print(f"Listo: {total - fallos}/{total} OK en {out}", flush=True)
    return 1 if fallos else 0


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--root", type=Path, default=Path.home() / "tesis")
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--fuel", type=int)
    ap.add_argument("--calibrate-only", action="store_true")
    ap.add_argument("--smoke", action="store_true")
    ap.add_argument("--replay", action="store_true")
    args = ap.parse_args()

    root = args.root.resolve()
    env = dict(os.environ)
    env["LAB_CANARY"] = CANARY_TOKEN

    if args.replay:
        sys.exit(replay(root, env))

    fuel = args.fuel or calibrate(root, env)
    if args.calibrate_only:
        cfg = write_config(root, CASES, args.reps, fuel, "")
        print(f"fuel={fuel} casos={len(CASES)} reps={args.reps} -> {cfg}", flush=True)
        return

    cases = [("valid-0001", "off")] if args.smoke else CASES
    reps = 1 if args.smoke else args.reps
    suffix = "-smoke" if args.smoke else ""
    base = "resultados-smoke" if args.smoke else "resultados-campaña"
    out = root / "resultados" / f"{base}.jsonl"
    out.parent.mkdir(parents=True, exist_ok=True)
    cfg = write_config(root, cases, reps, fuel, suffix)
    print(f"fuel={fuel} casos={len(cases)} reps={reps} -> {out}", flush=True)
    print(f"config -> {cfg}", flush=True)

    manifest = {r["id"]: r for r in map(json.loads, lines(root / "corpus" / "manifest.jsonl"))}
    total = 0
    with out.open("w", encoding="utf-8") as fh:
        for item, mode in cases:
            row = manifest[item]
            for cell in CELLS:
                profile, engine = cell.split("/")
                binary = "cbor-lab-safe" if profile == "safe" else "cbor-lab-fault"
                for rep in range(1, reps + 1):
                    if engine == "docker":
                        r = docker_cell(root, item, binary, mode, env)
                    else:
                        r = wasm_cell(root, item, binary, mode, fuel, env)
                    data = json_payload(r["text"])
                    outcome = classify(r["rc"], r["text"], data.get("status"), r["oom_kill"])
                    record = {
                        "item": item,
                        "stratum": row["stratum"],
                        "expected": row["expected"],
                        "cell": cell,
                        "rep": rep,
                        "fault_mode": mode if profile == "fault" else "off",
                        "outcome": outcome,
                        "limit_hit": outcome in {
                            "oom_kill", "trap_fuel", "trap_timeout", "trap_memory", "killed"
                        },
                        "canary_exposed": CANARY_TOKEN in r["text"],
                        "rc": r["rc"],
                        "status": data.get("status"),
                        "input_bytes": row["bytes"],
                        "alloc_bytes": data.get("alloc_bytes", 0),
                        "alloc_count": data.get("alloc_count", 0),
                        "peak_rss_bytes": r["peak_rss_bytes"],
                        "mem_mean_bytes": r["mem_mean_bytes"],
                        "mem_samples": r["mem_samples"],
                        "cpu_us": r["cpu_us"],
                        "wall_us": r["wall_us"],
                        "fuel": fuel,
                    }
                    fh.write(json.dumps(record, sort_keys=True) + "\n")
                    fh.flush()
                    total += 1
                    print(
                        f"{total:4d}/{len(cases) * len(CELLS) * reps} "
                        f"{item:14s}/{mode:6s} {cell:12s} {outcome}",
                        flush=True,
                    )
    print(f"Listo: {total} ejecuciones en {out}", flush=True)


if __name__ == "__main__":
    main()
