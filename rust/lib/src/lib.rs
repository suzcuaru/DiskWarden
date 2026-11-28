//! JS bindings for `src/lib/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use napi_derive::napi;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into())
}

#[allow(dead_code)]
fn run<T>(f: impl FnOnce() -> Result<T, String>) -> napi::Result<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(result) => result.map_err(napi::Error::from_reason),
        Err(payload) => Err(napi::Error::from_reason(format!(
            "Rust panic: {}",
            panic_message(&*payload)
        ))),
    }
}

/// `fmtBytes`.
#[napi(js_name = "fmtBytes")]
pub fn fmt_bytes(bytes: f64, digits: Option<f64>) -> napi::Result<String> {
    run(move || {
        let out = port::fmt_bytes(bytes, digits)?;
        Ok(out)
    })
}

/// `fmtPercent`.
#[napi(js_name = "fmtPercent")]
pub fn fmt_percent(p: f64, digits: Option<f64>) -> napi::Result<String> {
    run(move || {
        let out = port::fmt_percent(p, digits)?;
        Ok(out)
    })
}

/// `fmtDurationSec`.
#[napi(js_name = "fmtDurationSec")]
pub fn fmt_duration_sec(sec: f64) -> napi::Result<String> {
    run(move || {
        let out = port::fmt_duration_sec(sec)?;
        Ok(out)
    })
}

/// `fmtIn`.
#[napi(js_name = "fmtIn")]
pub fn fmt_in(ms: Option<f64>) -> napi::Result<String> {
    run(move || {
        let out = port::fmt_in(ms)?;
        Ok(out)
    })
}

/// `monthNameRu`.
#[napi(js_name = "monthNameRu")]
pub fn month_name_ru(m1: f64) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
    run(move || {
        let out = port::month_name_ru(m1)?;
        Ok(out.map_or(
            napi::bindgen_prelude::Either::B(()),
            napi::bindgen_prelude::Either::A,
        ))
    })
}

/// `pluralRu`.
#[napi(js_name = "pluralRu")]
pub fn plural_ru(n: f64, one: String, few: String, many: String) -> napi::Result<String> {
    run(move || {
        let out = port::plural_ru(n, one, few, many)?;
        Ok(out)
    })
}

/// `categoriesForDisk`.
#[napi(js_name = "categoriesForDisk")]
pub fn categories_for_disk(kind: String) -> napi::Result<String> {
    run(move || {
        let out = port::categories_for_disk(kind)?;
        crate::js::to_json(&out)
    })
}

/// `categoryById`.
#[napi(js_name = "categoryById")]
pub fn category_by_id(id: String) -> napi::Result<String> {
    run(move || {
        let out = port::category_by_id(id)?;
        crate::js::to_json(&out)
    })
}

/// `hashStr`.
#[napi(js_name = "hashStr")]
pub fn hash_str(s: String) -> napi::Result<f64> {
    run(move || {
        let out = port::hash_str(s)?;
        Ok(out)
    })
}

// ---- the binary wire ------------------------------------------------------------------------

type WireBuffers = (
    napi::bindgen_prelude::Uint8Array,
    napi::bindgen_prelude::Uint8Array,
    napi::bindgen_prelude::Uint32Array,
);

thread_local! {
    static WIRE: std::cell::RefCell<Option<WireBuffers>> = const { std::cell::RefCell::new(None) };
    static PENDING: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Registers the argument, result and argument-length buffers `index.cjs` uses.
#[napi(js_name = "rustAnythingWireInit")]
pub fn rust_anything_wire_init(
    input: napi::bindgen_prelude::Uint8Array,
    output: napi::bindgen_prelude::Uint8Array,
    len: napi::bindgen_prelude::Uint32Array,
) {
    WIRE.with(|w| *w.borrow_mut() = Some((input, output, len)));
}

/// Copies a result that did not fit into the (now larger) result buffer.
#[napi(js_name = "rustAnythingWireFlush")]
pub fn rust_anything_wire_flush() -> f64 {
    let bytes = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
    WIRE.with(|w| {
        let mut w = w.borrow_mut();
        let Some((_, output, _)) = w.as_mut() else {
            return -1.0;
        };
        // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
        // SAFETY: napi boundary; buffers live for the duration of the call
        let out = output.as_mut();
        let n = bytes.len().min(out.len());
        out[..n].copy_from_slice(&bytes[..n]);
        n as f64
    })
}

/// Reads the argument bytes (`wLen[0]` of them), runs `f`, and writes its result; a negative
/// return is the size of a result that did not fit, kept for `rustAnythingWireFlush`.
fn wire_io(
    f: impl FnOnce(&mut wire::Reader, &mut wire::Writer) -> Result<(), String>,
) -> napi::Result<f64> {
    WIRE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some((input, output, len)) = guard.as_mut() else {
            return Err(napi::Error::from_reason(
                "rust-anything: the wire buffers are not registered",
            ));
        };
        let len = (len.first().copied().unwrap_or(0) as usize).min(input.len());
        let mut w = wire::Writer(SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut())));
        w.0.clear();
        let result = run(|| f(&mut wire::Reader::new(&input[..len]), &mut w));
        let keep = |w: wire::Writer| SCRATCH.with(|s| *s.borrow_mut() = w.0);
        match result {
            // A result of another shape than the TS type: JS runs the call through JSON.
            Err(e) if e.reason.starts_with(wire::MISMATCH) => {
                keep(w);
                return Ok(f64::NAN);
            }
            Err(e) => {
                keep(w);
                let mut m = wire::Writer::default();
                m.string16(&e.reason);
                // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
                // SAFETY: napi boundary; buffers live for the duration of the call
                let out = output.as_mut();
                if m.0.len() > out.len() {
                    return Err(e);
                }
                out[..m.0.len()].copy_from_slice(&m.0);
                return Ok(f64::INFINITY);
            }
            Ok(()) => {}
        }
        // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
        // SAFETY: napi boundary; buffers live for the duration of the call
        let out = output.as_mut();
        let n = w.0.len();
        if n > out.len() {
            PENDING.with(|p| *p.borrow_mut() = w.0);
            return Ok(-(n as f64));
        }
        out[..n].copy_from_slice(&w.0);
        keep(w);
        Ok(n as f64)
    })
}

/// `fmtBytes` over the binary wire.
#[napi(js_name = "fmtBytesWire")]
pub fn fmt_bytes_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let bytes: f64 = r.f64()?;
        let digits: Option<f64> = r.opt_js(|r| r.f64())?;
        let out = &port::fmt_bytes(bytes, digits)?;
        w.string16(out);
        Ok(())
    })
}

/// `fmtPercent` over the binary wire.
#[napi(js_name = "fmtPercentWire")]
pub fn fmt_percent_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let p: f64 = r.f64()?;
        let digits: Option<f64> = r.opt_js(|r| r.f64())?;
        let out = &port::fmt_percent(p, digits)?;
        w.string16(out);
        Ok(())
    })
}

/// `fmtDurationSec` over the binary wire.
#[napi(js_name = "fmtDurationSecWire")]
pub fn fmt_duration_sec_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let sec: f64 = r.f64()?;
        let out = &port::fmt_duration_sec(sec)?;
        w.string16(out);
        Ok(())
    })
}

/// `fmtIn` over the binary wire.
#[napi(js_name = "fmtInWire")]
pub fn fmt_in_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let ms: Option<f64> = r.opt_js(|r| r.f64())?;
        let out = &port::fmt_in(ms)?;
        w.string16(out);
        Ok(())
    })
}

/// `pluralRu` over the binary wire.
#[napi(js_name = "pluralRuWire")]
pub fn plural_ru_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let n: f64 = r.f64()?;
        let one: String = r.string16()?;
        let few: String = r.string16()?;
        let many: String = r.string16()?;
        let out = &port::plural_ru(n, one, few, many)?;
        w.string16(out);
        Ok(())
    })
}

static S_CATEGORIES_FOR_DISK_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("label", wire::Schema::Str16),
    ("path", wire::Schema::Str16),
    ("hint", wire::Schema::Str16),
    ("localOnly", wire::Schema::Bool),
    ("networkOnly", wire::Schema::Bool),
    ("minBytes", wire::Schema::Num),
    ("maxBytes", wire::Schema::Num),
    ("samples", wire::Schema::List(&wire::Schema::Str16)),
]));

/// `categoriesForDisk` over the binary wire.
#[napi(js_name = "categoriesForDiskWire")]
pub fn categories_for_disk_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let kind: String = r.string16()?;
        let out = &port::categories_for_disk(kind)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_CATEGORIES_FOR_DISK_OUT.inner())?;
        }
        Ok(())
    })
}

static S_CATEGORY_BY_ID_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("label", wire::Schema::Str16),
    ("path", wire::Schema::Str16),
    ("hint", wire::Schema::Str16),
    ("localOnly", wire::Schema::Bool),
    ("networkOnly", wire::Schema::Bool),
    ("minBytes", wire::Schema::Num),
    ("maxBytes", wire::Schema::Num),
    ("samples", wire::Schema::List(&wire::Schema::Str16)),
]));

/// `categoryById` over the binary wire.
#[napi(js_name = "categoryByIdWire")]
pub fn category_by_id_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let id: String = r.string16()?;
        let out = &port::category_by_id(id)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_CATEGORY_BY_ID_OUT.inner())?;
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

/// `hashStr` over the binary wire.
#[napi(js_name = "hashStrWire")]
pub fn hash_str_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let s: String = r.string16()?;
        let out = &port::hash_str(s)?;
        w.f64(*out);
        Ok(())
    })
}
