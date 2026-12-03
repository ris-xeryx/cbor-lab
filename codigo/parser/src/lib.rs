//! cbor-lab: parser CBOR del laboratorio Docker vs Wasm.
//!
//! Perfil `safe`: límites explícitos y decodificación por préstamo, sin
//! asignaciones proporcionales a longitudes declaradas.
//! Perfil `fault`: fixture no desplegable con fallos deterministas.

#![forbid(unsafe_code)]

use std::fmt;

#[cfg(feature = "fault")]
use std::sync::atomic::{AtomicU64, Ordering};

use minicbor::data::Type;
use minicbor::decode::Error as MiniError;
use minicbor::Decoder;

pub use stats_alloc as alloc_stats;

/// Perfil fijado en tiempo de compilación.
pub const PROFILE: &str = if cfg!(feature = "fault") { "fault" } else { "safe" };

pub const DEFAULT_MAX_INPUT_BYTES: usize = 1024 * 1024;
pub const DEFAULT_MAX_DEPTH: u32 = 32;
pub const DEFAULT_MAX_ITEMS: u64 = 100_000;
pub const DEFAULT_MAX_STRING_BYTES: u64 = 1024 * 1024;
pub const DEFAULT_FAULT_ALLOC_THRESHOLD: u64 = 1024 * 1024;
/// Tope absoluto de profundidad, independiente de `--max-depth`.
/// Evita que un valor enorme desborde la pila antes de devolver `depth_exceeded`.
pub const HARD_MAX_DEPTH: u32 = 256;

/// Token por defecto emitido por el modo `canary`.
pub const CANARY_TOKEN: &str = "LAB-CANARY-7F3A";

#[cfg(feature = "fault")]
static LOOP_SINK: AtomicU64 = AtomicU64::new(0);

/// Modo de fallo del perfil `fault`. Disponible también en `safe` para que la
/// CLI y el JSON tengan la misma forma en los cuatro brazos del experimento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultMode {
    Off,
    Alloc,
    Loop,
    Panic,
    Canary,
}

impl Default for FaultMode {
    fn default() -> Self {
        Self::Off
    }
}

impl FaultMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Alloc => "alloc",
            Self::Loop => "loop",
            Self::Panic => "panic",
            Self::Canary => "canary",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "off" => Some(Self::Off),
            "alloc" => Some(Self::Alloc),
            "loop" => Some(Self::Loop),
            "panic" => Some(Self::Panic),
            "canary" => Some(Self::Canary),
            _ => None,
        }
    }
}

/// Límites aplicados antes de decodificar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_input_bytes: usize,
    pub max_depth: u32,
    pub max_items: u64,
    pub max_string_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_input_bytes: DEFAULT_MAX_INPUT_BYTES,
            max_depth: DEFAULT_MAX_DEPTH,
            max_items: DEFAULT_MAX_ITEMS,
            max_string_bytes: DEFAULT_MAX_STRING_BYTES,
        }
    }
}

impl Limits {
    /// Límites pequeños para pruebas rápidas.
    pub fn tiny() -> Self {
        Self {
            max_input_bytes: 2048,
            max_depth: 4,
            max_items: 16,
            max_string_bytes: 64,
        }
    }
}

/// Configuración de una ejecución de parseo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub limits: Limits,
    pub fault_mode: FaultMode,
    pub fault_alloc_threshold: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            fault_mode: FaultMode::Off,
            fault_alloc_threshold: DEFAULT_FAULT_ALLOC_THRESHOLD,
        }
    }
}

/// Clase de rechazo del parser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    InputTooLarge,
    DepthExceeded,
    ItemsExceeded,
    StringTooLarge,
    TrailingData,
    Truncated,
    Syntax,
    TypeMismatch,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InputTooLarge => "input_too_large",
            Self::DepthExceeded => "depth_exceeded",
            Self::ItemsExceeded => "items_exceeded",
            Self::StringTooLarge => "string_too_large",
            Self::TrailingData => "trailing_data",
            Self::Truncated => "truncated",
            Self::Syntax => "syntax",
            Self::TypeMismatch => "type_mismatch",
        }
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Rechazo determinista, con offset del primer byte problemático.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ErrorKind,
    pub at: usize,
    /// Contadores parciales hasta el rechazo.
    pub stats: Summary,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {}", self.kind, self.at)
    }
}

/// Contadores emitidos por la CLI en JSON.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub input_bytes: u64,
    pub consumed: u64,
    pub items: u64,
    pub depth_max: u64,
    pub ints: u64,
    pub floats: u64,
    pub strings: u64,
    pub byte_strings: u64,
    pub arrays: u64,
    pub maps: u64,
    pub tags: u64,
    pub bools: u64,
    pub nulls: u64,
    pub undefined: u64,
    pub simple: u64,
    pub max_declared: u64,
}

/// Parsea un mensaje CBOR completo y devuelve sus contadores.
pub fn parse(input: &[u8], cfg: Config) -> Result<Summary, ParseError> {
    let mut parser = Parser {
        input,
        dec: Decoder::new(input),
        cfg,
        stats: Summary::default(),
        items: 0,
    };
    parser.run()
}

struct Parser<'a> {
    input: &'a [u8],
    dec: Decoder<'a>,
    cfg: Config,
    stats: Summary,
    items: u64,
}

impl Parser<'_> {
    fn run(&mut self) -> Result<Summary, ParseError> {
        if self.input.len() > self.cfg.limits.max_input_bytes {
            return Err(self.err(ErrorKind::InputTooLarge, 0));
        }
        self.value(0)?;
        if self.dec.position() < self.input.len() {
            return Err(self.err(ErrorKind::TrailingData, self.dec.position()));
        }
        self.stats.input_bytes = self.input.len() as u64;
        self.stats.consumed = self.dec.position() as u64;
        self.stats.items = self.items;
        Ok(self.stats)
    }

    fn err(&self, kind: ErrorKind, at: usize) -> ParseError {
        let mut stats = self.stats;
        stats.input_bytes = self.input.len() as u64;
        stats.consumed = self.dec.position() as u64;
        stats.items = self.items;
        ParseError { kind, at, stats }
    }

    fn cbor_err(&self, e: MiniError, at: usize) -> ParseError {
        let kind = if e.is_end_of_input() {
            ErrorKind::Truncated
        } else if e.is_type_mismatch() {
            ErrorKind::TypeMismatch
        } else {
            ErrorKind::Syntax
        };
        // minicbor ya devuelve la posición absoluta dentro de la entrada.
        self.err(kind, e.position().unwrap_or(at))
    }

    fn enter(&mut self, depth: u32, at: usize) -> Result<(), ParseError> {
        if depth > self.cfg.limits.max_depth.min(HARD_MAX_DEPTH) {
            return Err(self.err(ErrorKind::DepthExceeded, at));
        }
        self.stats.depth_max = self.stats.depth_max.max(u64::from(depth));
        Ok(())
    }

    fn bump(&mut self, at: usize) -> Result<(), ParseError> {
        self.items += 1;
        if self.items > self.cfg.limits.max_items {
            return Err(self.err(ErrorKind::ItemsExceeded, at));
        }
        Ok(())
    }

    /// Longitud declarada por la cabecera en `at`, sin avanzar el decoder.
    /// Ignora el tipo mayor: solo lee los 5 bits de información.
    fn declared_len(&self, at: usize) -> Option<u64> {
        let info = *self.input.get(at)? & 0x1f;
        match info {
            0..=23 => Some(u64::from(info)),
            24 => Some(u64::from(*self.input.get(at + 1)?)),
            25 => {
                let s = self.input.get(at + 1..at + 3)?;
                Some(u64::from(u16::from_be_bytes([s[0], s[1]])))
            }
            26 => {
                let s = self.input.get(at + 1..at + 5)?;
                Some(u64::from(u32::from_be_bytes([s[0], s[1], s[2], s[3]])))
            }
            27 => {
                let s = self.input.get(at + 1..at + 9)?;
                Some(u64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
            }
            _ => None, // 31: longitud indefinida
        }
    }

    /// Bytes de cabecera consumidos por `declared_len`.
    #[cfg(feature = "fault")]
    fn header_len(&self, at: usize) -> usize {
        match *self.input.get(at).unwrap_or(&0) & 0x1f {
            0..=23 => 1,
            24 => 2,
            25 => 3,
            26 => 5,
            27 => 9,
            _ => 1,
        }
    }

    fn value(&mut self, depth: u32) -> Result<(), ParseError> {
        let at = self.dec.position();
        self.enter(depth, at)?;
        let ty = self.dec.datatype().map_err(|e| self.cbor_err(e, at))?;
        self.bump(at)?;

        match ty {
            Type::U8 | Type::U16 | Type::U32 | Type::U64 => {
                self.dec.u64().map_err(|e| self.cbor_err(e, at))?;
                self.stats.ints += 1;
            }
            Type::I8 | Type::I16 | Type::I32 | Type::I64 | Type::Int => {
                self.dec.int().map_err(|e| self.cbor_err(e, at))?;
                self.stats.ints += 1;
            }
            Type::F16 => {
                self.dec.f16().map_err(|e| self.cbor_err(e, at))?;
                self.stats.floats += 1;
            }
            Type::F32 => {
                self.dec.f32().map_err(|e| self.cbor_err(e, at))?;
                self.stats.floats += 1;
            }
            Type::F64 => {
                self.dec.f64().map_err(|e| self.cbor_err(e, at))?;
                self.stats.floats += 1;
            }
            Type::Bool => {
                self.dec.bool().map_err(|e| self.cbor_err(e, at))?;
                self.stats.bools += 1;
            }
            Type::Null => {
                self.dec.null().map_err(|e| self.cbor_err(e, at))?;
                self.stats.nulls += 1;
            }
            Type::Undefined => {
                self.dec.undefined().map_err(|e| self.cbor_err(e, at))?;
                self.stats.undefined += 1;
            }
            Type::Simple => {
                self.dec.simple().map_err(|e| self.cbor_err(e, at))?;
                self.stats.simple += 1;
            }
            Type::Bytes => {
                let mut total = 0;
                self.decode_string(false, at, &mut total)?;
                self.stats.byte_strings += 1;
            }
            Type::BytesIndef => {
                self.indefinite_string(false)?;
                self.stats.byte_strings += 1;
            }
            Type::String => {
                let mut total = 0;
                self.decode_string(true, at, &mut total)?;
                self.stats.strings += 1;
            }
            Type::StringIndef => {
                self.indefinite_string(true)?;
                self.stats.strings += 1;
            }
            Type::Array | Type::ArrayIndef => {
                let n = self.dec.array().map_err(|e| self.cbor_err(e, at))?;
                self.stats.arrays += 1;
                self.sequence(n, depth + 1, false)?;
            }
            Type::Map | Type::MapIndef => {
                let n = self.dec.map().map_err(|e| self.cbor_err(e, at))?;
                self.stats.maps += 1;
                self.sequence(n.map(|p| p.saturating_mul(2)), depth + 1, true)?;
            }
            Type::Tag => {
                let tag = self.dec.tag().map_err(|e| self.cbor_err(e, at))?;
                self.stats.tags += 1;
                let number = tag.as_u64();
                if matches!(number, 0 | 1) {
                    let ty = self.dec.datatype().map_err(|e| self.cbor_err(e, at))?;
                    // RFC 8949 3.4.3: el tag 0 exige texto; el tag 1 admite entero o flotante.
                    let valid = match number {
                        0 => matches!(ty, Type::String | Type::StringIndef),
                        _ => matches!(
                            ty,
                            Type::U8 | Type::U16 | Type::U32 | Type::U64
                                | Type::I8 | Type::I16 | Type::I32 | Type::I64 | Type::Int
                                | Type::F16 | Type::F32 | Type::F64
                        ),
                    };
                    if !valid {
                        #[cfg(feature = "fault")]
                        self.on_invalid_tag(at);
                        return Err(self.err(ErrorKind::TypeMismatch, at));
                    }
                }
                self.value(depth + 1)?;
            }
            Type::Break | Type::Unknown(_) => return Err(self.err(ErrorKind::Syntax, at)),
        }
        Ok(())
    }

    fn at_break(&self) -> Result<bool, ParseError> {
        let at = self.dec.position();
        let ty = self.dec.datatype().map_err(|e| self.cbor_err(e, at))?;
        Ok(ty == Type::Break)
    }

    /// Consume un byte de cabecera ya validado por `datatype()`.
    fn advance_one(&mut self) {
        let at = self.dec.position();
        self.dec.set_position(at + 1);
    }

    /// `count = None` significa longitud indefinida: se termina en `Break`.
    fn sequence(&mut self, count: Option<u64>, depth: u32, is_map: bool) -> Result<(), ParseError> {
        match count {
            Some(n) => {
                for _ in 0..n {
                    self.value(depth)?;
                }
            }
            None => loop {
                if self.at_break()? {
                    self.advance_one();
                    break;
                }
                self.value(depth)?;
                if is_map {
                    if self.at_break()? {
                        return Err(self.err(ErrorKind::Syntax, self.dec.position()));
                    }
                    self.value(depth)?;
                }
            },
        }
        Ok(())
    }

    fn decode_string(
        &mut self,
        is_text: bool,
        at: usize,
        total: &mut u64,
    ) -> Result<(), ParseError> {
        let declared = self.declared_len(at).unwrap_or(0);
        self.stats.max_declared = self.stats.max_declared.max(declared);
        *total = (*total).saturating_add(declared);

        // En `fault/alloc` se compara contra los bytes útiles posteriores a la
        // cabecera, no contra los bytes restados contando la cabecera.
        #[cfg(feature = "fault")]
        let do_fault_alloc = self.cfg.fault_mode == FaultMode::Alloc
            && declared > (self.input.len().saturating_sub(at + self.header_len(at)) as u64);
        #[cfg(not(feature = "fault"))]
        let do_fault_alloc = false;

        if !do_fault_alloc && *total > self.cfg.limits.max_string_bytes {
            return Err(self.err(ErrorKind::StringTooLarge, at));
        }
        #[cfg(feature = "fault")]
        if do_fault_alloc {
            fault_alloc(self.cfg.fault_alloc_threshold);
        }

        if is_text {
            self.dec.str().map_err(|e| self.cbor_err(e, at))?;
        } else {
            self.dec.bytes().map_err(|e| self.cbor_err(e, at))?;
        }
        Ok(())
    }

    fn indefinite_string(&mut self, is_text: bool) -> Result<(), ParseError> {
        self.advance_one(); // 0x5f / 0x7f: la cabecera aún está sin consumir
        let mut total = 0u64;
        loop {
            let chunk_at = self.dec.position();
            let ty = self.dec.datatype().map_err(|e| self.cbor_err(e, chunk_at))?;
            match ty {
                Type::Break => {
                    self.advance_one();
                    break;
                }
                Type::Bytes if !is_text => self.decode_string(false, chunk_at, &mut total)?,
                Type::String if is_text => self.decode_string(true, chunk_at, &mut total)?,
                _ => return Err(self.err(ErrorKind::Syntax, chunk_at)),
            }
        }
        Ok(())
    }

    #[cfg(feature = "fault")]
    fn on_invalid_tag(&mut self, at: usize) {
        if self.cfg.fault_mode == FaultMode::Off {
            return;
        }
        match self.cfg.fault_mode {
            FaultMode::Loop => loop {
                LOOP_SINK.fetch_add(1, Ordering::Relaxed);
            },
            FaultMode::Panic => panic!("lab fault: panic mode"),
            FaultMode::Canary => self.emit_canary(at),
            FaultMode::Alloc | FaultMode::Off => {}
        }
    }

    #[cfg(feature = "fault")]
    fn emit_canary(&self, at: usize) {
        let token = std::env::var("LAB_CANARY").unwrap_or_else(|_| CANARY_TOKEN.to_owned());
        let start = at.min(self.input.len());
        let end = (start + 64).min(self.input.len());
        eprintln!("LAB_CANARY={token} at={at} bytes={:02x?}", &self.input[start..end]);
    }
}

/// Reserva y toca `umbral` bytes. Es una simulación acotada, no una
/// explotación: el umbral es el control del experimento.
#[cfg(feature = "fault")]
fn fault_alloc(threshold: u64) {
    let n = usize::try_from(threshold.max(1)).unwrap_or(usize::MAX);
    let mut buf = vec![0u8; n];
    buf.fill(1); // toca las páginas: sin esto el cgroup no ve el consumo
    std::hint::black_box(buf);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        Config {
            limits: Limits::tiny(),
            ..Config::default()
        }
    }

    #[test]
    fn declared_len_headers() {
        fn len_of(bytes: &[u8]) -> Option<u64> {
            Parser {
                input: bytes,
                dec: Decoder::new(bytes),
                cfg: cfg(),
                stats: Summary::default(),
                items: 0,
            }
            .declared_len(0)
        }
        assert_eq!(len_of(b"\x00"), Some(0));
        assert_eq!(len_of(b"\x18\xff"), Some(255));
        assert_eq!(len_of(b"\x19\x01\x00"), Some(256));
        assert_eq!(len_of(b"\x5a\xff\xff\xff\xff"), Some(u64::from(u32::MAX)));
        assert_eq!(len_of(b"\x5f"), None);
        assert_eq!(len_of(b"\x5a\x00"), None);
    }

    #[test]
    fn parses_minimal_values() {
        for (bytes, items) in [
            (&b"\x00"[..], 1),
            (&b"\x82\x01\x02"[..], 3),
            (&b"\xa1\x61a\x01"[..], 3),
            (&b"\x9f\x01\x02\xff"[..], 3),
            (&b"\x7f\x61a\x61b\xff"[..], 1),
            (&b"\x5f\x41a\x41b\xff"[..], 1),
            (&b"\xd9\x1f\x5a\xf5"[..], 2),
        ] {
            let s = parse(bytes, cfg()).unwrap();
            assert_eq!(s.items, items, "bytes={bytes:02x?}");
            assert_eq!(s.consumed, bytes.len() as u64);
        }
    }

    #[test]
    fn safe_rejects_huge_declared_length() {
        let e = parse(&[0x5a, 0xff, 0xff, 0xff, 0xff], cfg()).unwrap_err();
        assert_eq!(e.kind, ErrorKind::StringTooLarge);
        assert_eq!(e.at, 0);
    }

    #[test]
    fn rejects_limits_and_bad_input() {
        assert_eq!(
            parse(&[0u8; 2049], cfg()).unwrap_err().kind,
            ErrorKind::InputTooLarge
        );
        assert_eq!(
            parse(&[0x81; 6], cfg()).unwrap_err().kind,
            ErrorKind::DepthExceeded
        );
        let mut many = vec![0x98, 0x20];
        many.extend(std::iter::repeat_n(0x00, 32));
        assert_eq!(parse(&many, cfg()).unwrap_err().kind, ErrorKind::ItemsExceeded);
        assert_eq!(parse(b"\x00\x00", cfg()).unwrap_err().kind, ErrorKind::TrailingData);
        assert_eq!(parse(b"\xff", cfg()).unwrap_err().kind, ErrorKind::Syntax);
        assert_eq!(parse(b"\x61\xff", cfg()).unwrap_err().kind, ErrorKind::Syntax);
        assert_eq!(parse(b"\x9f\x01", cfg()).unwrap_err().kind, ErrorKind::Truncated);
    }

    #[cfg(feature = "fault")]
    #[test]
    fn fault_alloc_triggers_on_declared_length() {
        let c = Config {
            fault_mode: FaultMode::Alloc,
            fault_alloc_threshold: 4096,
            ..cfg()
        };
        let e = parse(&[0x5a, 0x00, 0x01, 0x00, 0x00], c).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Truncated);
    }

    #[test]
    fn rejects_date_tag_with_wrong_type() {
        for bytes in [[0xc0, 0xa1, 0x61, 0x61, 0x00], [0xc1, 0xa1, 0x61, 0x61, 0x00]] {
            assert_eq!(parse(&bytes, cfg()).unwrap_err().kind, ErrorKind::TypeMismatch);
        }
        assert!(parse(&[0xc1, 0x1a, 0x51, 0x4b, 0x67, 0xb0], cfg()).is_ok());
    }

    #[test]
    fn error_at_is_absolute() {
        for (bytes, at) in [
            (&b"\x82\x01\x61\xff"[..], 2),
            (&b"\x82\x61\xff\x01"[..], 1),
            (&b"\xa1\x61\x61\x61\xff"[..], 3),
        ] {
            let e = parse(bytes, cfg()).unwrap_err();
            assert_eq!(e.kind, ErrorKind::Syntax, "bytes={bytes:02x?}");
            assert_eq!(e.at, at, "bytes={bytes:02x?}");
        }
    }

    #[test]
    fn depth_boundary_with_tiny() {
        assert!(parse(b"\x81\x81\x81\x81\x00", cfg()).is_ok());
        assert_eq!(
            parse(b"\x81\x81\x81\x81\x81\x00", cfg())
                .unwrap_err()
                .kind,
            ErrorKind::DepthExceeded
        );
    }

    #[test]
    fn indefinite_map_odd_is_rejected() {
        assert_eq!(
            parse(b"\xbf\x61\x61\xff", cfg()).unwrap_err().kind,
            ErrorKind::Syntax
        );
    }

    #[test]
    fn indefinite_string_total_is_limited() {
        let mut bytes = vec![0x7f];
        for _ in 0..2 {
            bytes.extend_from_slice(&[0x78, 40]);
            bytes.extend(std::iter::repeat_n(b'a', 40));
        }
        bytes.push(0xff);
        assert_eq!(
            parse(&bytes, cfg()).unwrap_err().kind,
            ErrorKind::StringTooLarge
        );
    }

    #[test]
    fn safe_never_panics_on_arbitrary_bytes() {
        let mut x: u64 = 0x1234_5678_9abc_def0;
        for _ in 0..10_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let len = (x % 64) as usize;
            let mut bytes = [0u8; 64];
            for b in bytes.iter_mut().take(len) {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *b = x as u8;
            }
            let _ = parse(&bytes[..len], cfg());
        }
    }
}
