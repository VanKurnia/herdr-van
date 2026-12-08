//! One picture in, one PNG out: a monochrome rendering whose ink is the accent colour and whose page
//! is transparent, so the app can paint it under live terminal text.
//!
//! The pixel maths lives in `pixels` and takes decoded RGBA, never a path, so it is testable to the
//! unit. `main.rs` parses arguments, decodes, calls it and prints one JSON line.

pub mod pixels;

mod hex;

use sha1::{Digest, Sha1};

pub use pixels::{render, Fade, Fit, Polarity, Shape};

pub fn sha1_hex12(bytes: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(bytes);
    hex::encode(h.finalize())[..12].to_string()
}
