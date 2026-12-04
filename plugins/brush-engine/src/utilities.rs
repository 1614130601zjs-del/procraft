//! The app's utilities (its guide to plugins): decoding pictures, done by the app many times faster
//! than this module's own code would in it. Built for anything else (its tests), the plugin decodes
//! them itself (see `files.rs`).

#[cfg(target_arch = "wasm32")]
mod app {
    #[cfg_attr(feature = "craft", link(wasm_import_module = "craft@1"))]
    #[cfg_attr(not(feature = "craft"), link(wasm_import_module = "procraft@1"))]
    unsafe extern "C" {
        pub fn decode_image(from: i32, len: i32) -> i64;
        pub fn read_answer(to: i32) -> i32;
    }
}

/// A picture (PNG or JPEG) decoded, as straight RGBA rows from the top.
#[cfg(target_arch = "wasm32")]
pub fn decode_image(bytes: &[u8]) -> Option<crate::files::Rgba> {
    // SAFETY: the app reads `bytes` within their length.
    let size = unsafe { app::decode_image(bytes.as_ptr() as usize as i32, bytes.len() as i32) } as u64;
    let (width, height) = (size as u32, (size >> 32) as u32);
    if width == 0 || height == 0 || width > crate::files::MOST_SIDE || height > crate::files::MOST_SIDE {
        return None;
    }
    let mut pixels = vec![0_u8; (width as usize).checked_mul(height as usize)?.checked_mul(4)?];
    // SAFETY: the app writes the picture's pixels, as many as it said, at `pixels`.
    let read = unsafe { app::read_answer(pixels.as_mut_ptr() as usize as i32) } == 1;
    read.then_some(crate::files::Rgba { width, height, pixels })
}

#[cfg(not(target_arch = "wasm32"))]
pub fn decode_image(bytes: &[u8]) -> Option<crate::files::Rgba> {
    crate::files::decode_png(bytes)
}
