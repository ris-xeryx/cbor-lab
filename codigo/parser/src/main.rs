//! CLI del parser CBOR de laboratorio.
//!
//! Uso:
//!   cbor-lab parse [opciones] <archivo|->
//!
//! El perfil (`safe` o `fault`) se fija al compilar. El binario `safe` no
//! acepta `--fault-mode`; el binario `fault` sí.

use std::alloc::System;
use std::error::Error;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::Read;

use cbor_lab::alloc_stats::{Region, StatsAlloc};
use cbor_lab::{Config, FaultMode, Limits, ParseError, Summary, PROFILE};
use lexopt::{Arg, Parser};

#[global_allocator]
static ALLOC: StatsAlloc<System> = StatsAlloc::system();

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage(msg: impl Into<String>) -> Box<dyn Error> {
    Box::new(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        msg.into(),
    ))
}

fn parse_u64(value: &OsStr, flag: &str) -> Result<u64, Box<dyn Error>> {
    let s = value
        .to_str()
        .ok_or_else(|| usage(format!("{flag} requiere un número entero")))?;
    s.parse::<u64>()
        .map_err(|_| usage(format!("{flag}: valor inválido: {s}")))
}

fn parse_u32(value: &OsStr, flag: &str) -> Result<u32, Box<dyn Error>> {
    let n = parse_u64(value, flag)?;
    u32::try_from(n).map_err(|_| usage(format!("{flag}: valor fuera de rango: {n}")))
}

fn parse_usize(value: &OsStr, flag: &str) -> Result<usize, Box<dyn Error>> {
    let n = parse_u64(value, flag)?;
    usize::try_from(n).map_err(|_| usage(format!("{flag}: valor fuera de rango: {n}")))
}

fn print_help() {
    println!(
        "cbor-lab {VERSION} (perfil compilado: {PROFILE})\n\
         \n\
         Uso:\n\
           cbor-lab parse [OPCIONES] <ARCHIVO|->\n\
         \n\
         Opciones:\n\
           --max-input BYTES     Tamaño máximo de entrada (def. 1048576)\n\
           --max-depth N         Profundidad máxima (def. 32)\n\
           --max-items N         Ítems máximos, incluido el raíz (def. 100000)\n\
           --max-string BYTES    Cadena máxima (def. 1048576)\n\
           -h, --help            Esta ayuda\n\
           --version             Versión y perfil\n"
    );
    #[cfg(feature = "fault")]
    println!(
        "Opciones del perfil fault:\n\
           --fault-mode MODO     off|alloc|loop|panic|canary (def. off)\n\
           --fault-alloc-threshold BYTES  Longitud que dispara alloc (def. 1048576)\n"
    );
}

fn print_version() {
    println!("cbor-lab {VERSION} profile={PROFILE}");
}

// La lectura completa ocurre antes de `Region::new`, por lo que queda fuera
// de la región medida; `alloc_bytes` solo cubre `cbor_lab::parse`.
fn read_input(path: &OsStr) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut data = Vec::new();
    if path == OsStr::new("-") {
        std::io::stdin().read_to_end(&mut data)?;
    } else {
        data = std::fs::read(path)?;
    }
    Ok(data)
}

fn emit(
    summary: &Result<Summary, ParseError>,
    input_len: usize,
    alloc_bytes: u64,
    alloc_count: u64,
    mode: FaultMode,
) {
    let mut out = String::with_capacity(512);
    let _ = write!(
        out,
        "{{\"profile\":\"{PROFILE}\",\"fault_mode\":\"{}\"",
        mode.as_str()
    );
    match summary {
        Ok(s) => {
            let _ = write!(
                out,
                ",\"status\":\"ok\",\"error\":null,\"error_at\":null\
                 ,\"input_bytes\":{},\"consumed\":{},\"items\":{},\"depth_max\":{}\
                 ,\"ints\":{},\"floats\":{},\"strings\":{},\"byte_strings\":{}\
                 ,\"arrays\":{},\"maps\":{},\"tags\":{},\"bools\":{},\"nulls\":{},\
                 \"undefined\":{},\"simple\":{},\"max_declared\":{}\
                 ,\"alloc_bytes\":{},\"alloc_count\":{}",
                s.input_bytes,
                s.consumed,
                s.items,
                s.depth_max,
                s.ints,
                s.floats,
                s.strings,
                s.byte_strings,
                s.arrays,
                s.maps,
                s.tags,
                s.bools,
                s.nulls,
                s.undefined,
                s.simple,
                s.max_declared,
                alloc_bytes,
                alloc_count
            );
        }
        Err(e) => {
            let s = &e.stats;
            let _ = write!(
                out,
                ",\"status\":\"reject\",\"error\":\"{}\",\"error_at\":{}\
                 ,\"input_bytes\":{},\"consumed\":{},\"items\":{},\"depth_max\":{}\
                 ,\"ints\":{},\"floats\":{},\"strings\":{},\"byte_strings\":{}\
                 ,\"arrays\":{},\"maps\":{},\"tags\":{},\"bools\":{},\"nulls\":{},\
                 \"undefined\":{},\"simple\":{},\"max_declared\":{}\
                 ,\"alloc_bytes\":{},\"alloc_count\":{}",
                e.kind.as_str(),
                e.at,
                input_len,
                s.consumed,
                s.items,
                s.depth_max,
                s.ints,
                s.floats,
                s.strings,
                s.byte_strings,
                s.arrays,
                s.maps,
                s.tags,
                s.bools,
                s.nulls,
                s.undefined,
                s.simple,
                s.max_declared,
                alloc_bytes,
                alloc_count
            );
        }
    }
    out.push('}');
    println!("{out}");
}

fn run() -> Result<i32, Box<dyn Error>> {
    let mut parser = Parser::from_env();

    let command_seen = match parser.next()? {
        Some(Arg::Long("help")) | Some(Arg::Short('h')) => {
            print_help();
            return Ok(0);
        }
        Some(Arg::Long("version")) => {
            print_version();
            return Ok(0);
        }
        Some(Arg::Value(v)) if v.to_str() == Some("parse") => true,
        Some(Arg::Value(v)) => {
            return Err(usage(format!(
                "subcomando desconocido: {} (usa `parse`)",
                v.to_string_lossy()
            )));
        }
        Some(_) => {
            return Err(usage("argumento inesperado antes de `parse`"));
        }
        None => {
            print_help();
            return Ok(2);
        }
    };

    let mut limits = Limits::default();
    #[allow(unused_mut)]
    let mut fault_mode = FaultMode::Off;
    #[allow(unused_mut)]
    let mut fault_alloc_threshold = 1024 * 1024;
    let mut file: Option<std::ffi::OsString> = None;

    while let Some(arg) = parser.next()? {
        match arg {
            Arg::Long("help") | Arg::Short('h') => {
                print_help();
                return Ok(0);
            }
            Arg::Long("version") => {
                print_version();
                return Ok(0);
            }
            Arg::Long("max-input") => {
                limits.max_input_bytes = parse_usize(&parser.value()?, "--max-input")?;
            }
            Arg::Long("max-depth") => {
                limits.max_depth = parse_u32(&parser.value()?, "--max-depth")?;
            }
            Arg::Long("max-items") => {
                limits.max_items = parse_u64(&parser.value()?, "--max-items")?;
            }
            Arg::Long("max-string") => {
                limits.max_string_bytes = parse_u64(&parser.value()?, "--max-string")?;
            }
            #[cfg(feature = "fault")]
            Arg::Long("fault-mode") => {
                let v = parser.value()?;
                let s = v
                    .to_str()
                    .ok_or_else(|| usage("--fault-mode requiere un valor ASCII"))?;
                fault_mode = FaultMode::parse(s)
                    .ok_or_else(|| usage(format!("--fault-mode inválido: {s}")))?;
            }
            #[cfg(feature = "fault")]
            Arg::Long("fault-alloc-threshold") => {
                fault_alloc_threshold =
                    parse_u64(&parser.value()?, "--fault-alloc-threshold")?;
            }
            Arg::Long(name) => {
                return Err(usage(format!("opción desconocida: --{name}")));
            }
            Arg::Short(c) => {
                return Err(usage(format!("opción desconocida: -{c}")));
            }
            Arg::Value(v) => {
                if file.is_some() {
                    return Err(usage("solo se admite un archivo de entrada"));
                }
                file = Some(v);
            }
        }
    }

    if !command_seen {
        return Err(usage("falta el subcomando `parse`"));
    }
    let path = file.ok_or_else(|| usage("falta el archivo de entrada (usa `-` para stdin)"))?;

    let data = read_input(&path)?;
    let cfg = Config {
        limits,
        fault_mode,
        fault_alloc_threshold,
    };

    let region = Region::new(&ALLOC);
    let result = cbor_lab::parse(&data, cfg);
    let alloc = region.change();

    emit(
        &result,
        data.len(),
        alloc.bytes_allocated as u64,
        alloc.allocations as u64,
        fault_mode,
    );

    Ok(match result {
        Ok(_) => 0,
        Err(_) => {
            // Un rechazo es un resultado esperado del parser, no un fallo de
            // infraestructura. El runner lee el JSON, no el código de salida.
            1
        }
    })
}

fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("cbor-lab: {e}");
            std::process::exit(2);
        }
    }
}
