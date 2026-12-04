//! The interface's utilities: unpacking and decoding done by the app, many times faster than a
//! plugin's own code runs, and reaching nothing of the app's (so a door's copy has them too):
//!
//! ```text
//! inflate(from: i32, len: i32, kind: i32) -> i32   // `len` bytes at `from` unpacked (kind 0 raw
//!                                                  // deflate, 1 zlib): their length, -1 if not
//! decode_image(from: i32, len: i32) -> i64         // a PNG or JPEG: width | height << 32, 0 if not
//! read_answer(to: i32) -> i32                      // what the last made, written at `to`: 1 if it was
//! ```
//!
//! Pictures are decoded by the app's own decoder ([`set_decoder`], once at start); an app that
//! sets none answers 0 for every picture, and a plugin decodes them itself.

use std::sync::OnceLock;

use crate::runtime::{Caller, Error, Extern, Linker};

/// The most bytes a utility makes (what unpacks to more, or a larger picture, is refused), and the
/// most a plugin may hand one.
pub const MOST_ANSWER: usize = 256 << 20;
pub const MOST_HANDED: usize = 256 << 20;

/// What a store keeps for the utilities: what the last one made, until the plugin reads it.
pub trait UtilityData: Send + 'static {
    fn answer(&mut self) -> &mut Vec<u8>;

    /// The plugin handed a utility the `len` bytes at `from` in its memory: an app showing how far
    /// into a file a plugin has come (an import's progress) notes it.
    fn handed(&self, from: i32, len: i32) {
        let _ = (from, len);
    }
}

/// A picture decoded: its width, height and pixels, straight RGBA8, rows from the top.
pub type Decoded = (u32, u32, Vec<u8>);

/// The app's picture decoder: PNG and JPEG at least.
pub type Decoder = fn(&[u8]) -> Option<Decoded>;

static DECODER: OnceLock<Decoder> = OnceLock::new();

/// The app's picture decoder, for `decode_image`: set once, as the app starts (later, passed over).
pub fn set_decoder(decoder: Decoder) {
    let _ = DECODER.set(decoder);
}

/// `bytes` unpacked: raw deflate (`kind` 0) or zlib (1), at most [`MOST_ANSWER`] bytes.
pub fn inflated(bytes: &[u8], kind: i32) -> Option<Vec<u8>> {
    use miniz_oxide::inflate::{decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};
    match kind {
        0 => decompress_to_vec_with_limit(bytes, MOST_ANSWER).ok(),
        1 => decompress_to_vec_zlib_with_limit(bytes, MOST_ANSWER).ok(),
        _ => None,
    }
}

/// `bytes` decoded by the app's decoder, if it set one and the picture is within
/// [`MOST_ANSWER`].
pub fn decoded(bytes: &[u8]) -> Option<Decoded> {
    let (w, h, pixels) = DECODER.get()?(bytes)?;
    let fits = (w as usize).checked_mul(h as usize)?.checked_mul(4)? <= MOST_ANSWER;
    (fits && w > 0 && h > 0 && pixels.len() == w as usize * h as usize * 4).then_some((w, h, pixels))
}

fn handed<T: UtilityData>(caller: &Caller<'_, T>, from: i32, len: i32) -> Option<Vec<u8>> {
    caller.data().handed(from, len);
    let len = usize::try_from(len).ok().filter(|&n| n <= MOST_HANDED)?;
    let from = usize::try_from(from).ok()?;
    let memory = caller.get_export(crate::abi::MEMORY).and_then(Extern::into_memory)?;
    let mut bytes = vec![0_u8; len];
    memory.read(caller, from, &mut bytes).ok()?;
    Some(bytes)
}

/// The utilities, put in `linker` as interface `module`'s (`craft@1`, …) functions.
pub fn link<T: UtilityData>(linker: &mut Linker<T>, module: &str) -> Result<(), Error> {
    linker.func_wrap(module, "inflate", |mut caller: Caller<'_, T>, from: i32, len: i32, kind: i32| -> i32 {
        let made = handed(&caller, from, len).and_then(|bytes| inflated(&bytes, kind));
        let length = made.as_ref().map_or(-1, |m| i32::try_from(m.len()).unwrap_or(-1));
        *caller.data_mut().answer() = made.unwrap_or_default();
        length
    })?;
    linker.func_wrap(module, "decode_image", |mut caller: Caller<'_, T>, from: i32, len: i32| -> i64 {
        let made = handed(&caller, from, len).and_then(|bytes| decoded(&bytes));
        let size = made.as_ref().map_or(0, |(w, h, _)| (u64::from(*w) | (u64::from(*h) << 32)) as i64);
        *caller.data_mut().answer() = made.map(|(_, _, pixels)| pixels).unwrap_or_default();
        size
    })?;
    linker.func_wrap(module, "read_answer", |mut caller: Caller<'_, T>, to: i32| -> i32 {
        let answer = std::mem::take(caller.data_mut().answer());
        let memory = caller.get_export(crate::abi::MEMORY).and_then(Extern::into_memory);
        let (Some(memory), Ok(at)) = (memory, usize::try_from(to)) else { return 0 };
        i32::from(memory.write(&mut caller, at, &answer).is_ok())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_handed_unpacks_within_its_limits() {
        let packed = miniz_oxide::deflate::compress_to_vec(b"plugins plugins plugins", 6);
        assert_eq!(inflated(&packed, 0).as_deref(), Some(&b"plugins plugins plugins"[..]));
        let zlib = miniz_oxide::deflate::compress_to_vec_zlib(b"abc", 6);
        assert_eq!(inflated(&zlib, 1).as_deref(), Some(&b"abc"[..]));
        assert_eq!(inflated(&zlib, 0), None);
        assert_eq!(inflated(&packed, 2), None);
    }
}
