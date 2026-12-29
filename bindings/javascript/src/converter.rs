//! `Converter`: the SDK's format converter, for audio that isn't a Device's.

use super::*;
use napi::bindgen_prelude::Uint8ArraySlice;

/// The most room `converted` keeps between calls: a second at 96 kHz and 8
/// channels, as 32-bit float.
const KEPT_BYTES: usize = 96_000 * 8 * 4;

#[napi]
pub struct Converter {
    inner: Mutex<Inner>,
}

struct Inner {
    converter: sdk::Converter,
    /// What a call converts, kept from call to call up to `KEPT_BYTES`.
    converted: Vec<u8>,
}

#[napi]
impl Converter {
    /// Converts from `source` to `target`; `UNSUPPORTED_FORMAT` for a rate or
    /// channel mapping it can't take.
    #[napi(constructor)]
    pub fn new(source: Format, target: Format) -> Result<Converter> {
        let converter = sdk::Converter::new(source.sdk()?, target.sdk()?).map_err(to_js)?;
        Ok(Converter {
            inner: Mutex::new(Inner {
                converter,
                converted: Vec::new(),
            }),
        })
    }

    /// The bytes of `data` in the target format. It keeps its state from one
    /// call to the next, so a stream converts the same in any pieces.
    ///
    /// Copied into memory of V8's own, which it frees as it collects: Rust's is
    /// freed only once the event loop turns, so a loop converting a long
    /// recording would hold all of it.
    #[napi]
    pub fn convert<'env>(&self, env: &'env Env, data: &[u8]) -> Result<Uint8ArraySlice<'env>> {
        let mut inner = lock(&self.inner);
        let Inner {
            converter,
            converted,
        } = &mut *inner;
        converted.clear();
        converter.convert(data, converted);
        let copy = Uint8ArraySlice::copy_from(env, converted.as_slice());
        if converted.capacity() > KEPT_BYTES {
            *converted = Vec::new();
        }
        copy
    }
}
