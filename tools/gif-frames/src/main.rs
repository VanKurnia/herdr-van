use image::codecs::gif::GifDecoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{AnimationDecoder, ImageEncoder};
use std::env;
use std::fs::{self, File};
use std::io::{BufReader, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let input = args.next().ok_or("usage: gif-frames <clip.gif> <out-dir>")?;
    let out = args.next().ok_or("usage: gif-frames <clip.gif> <out-dir>")?;

    fs::create_dir_all(&out)?;
    let decoder = GifDecoder::new(BufReader::new(File::open(&input)?))?;
    let mut size = (0u32, 0u32);
    let mut entries = Vec::new();

    for (index, frame) in decoder.into_frames().collect_frames()?.into_iter().enumerate() {
        let (numer, denom) = frame.delay().numer_denom_ms();
        let delay = (numer / denom.max(1)).max(20);
        let name = format!("frame-{:04}.png", index + 1);

        let rgba = frame.into_buffer();
        size = (rgba.width(), rgba.height());
        let mut writer = File::create(format!("{out}/{name}"))?;
        PngEncoder::new_with_quality(&mut writer, CompressionType::Fast, FilterType::Adaptive)
            .write_image(rgba.as_raw(), rgba.width(), rgba.height(), image::ExtendedColorType::Rgba8)?;

        entries.push(format!("{{\"name\":\"{name}\",\"delay\":{delay}}}"));
    }

    let manifest = format!(
        "{{\"width\":{},\"height\":{},\"frames\":[{}]}}",
        size.0,
        size.1,
        entries.join(",")
    );
    File::create(format!("{out}/frames.json"))?.write_all(manifest.as_bytes())?;
    println!("{} frames at {}x{}, delays in ms", entries.len(), size.0, size.1);
    Ok(())
}
