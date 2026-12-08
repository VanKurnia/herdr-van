//! One picture in, one PNG out.
//!
//! `--source` is decoded (PNG, JPEG, WebP), turned into an accent-coloured alpha figure on a
//! transparent canvas, written to `--out-dir` and named after its own pixels, so a new accent always
//! means a new path. One JSON line on stdout is the whole contract; the last line is the answer.

use background_silhouette::pixels::{mean_alpha, placement};
use background_silhouette::{render, sha1_hex12, Fade, Fit, Polarity, Shape};
use image::RgbaImage;
use serde_json::json;
use std::path::{Path, PathBuf};

const USAGE: &str = "\
background-silhouette --source <path> --out-dir <dir> --accent '#rrggbb'
                     --width <u32> --height <u32>
                     [--art-width 0.33] [--art-height 0.66] [--inset -0.02]
                     [--inset-x <f32>] [--inset-y <f32>]
                     [--black 0.05] [--white 0.95] [--gamma 1.0]
                     [--opacity 0.80] [--fade-bottom 0.40] [--fade-curve linear|smooth]
                     [--polarity auto|ink|light|source]
                     [--fit contain|cover] [--anchor bottom-right]";

struct Args {
    source: PathBuf,
    out_dir: PathBuf,
    shape: Shape,
    width: u32,
    height: u32,
    art_width: f32,
    art_height: f32,
    inset: (f32, f32),
    fit: Fit,
}

fn number<T: std::str::FromStr>(flag: &str, value: &str) -> Result<T, String> {
    value
        .parse::<T>()
        .map_err(|_| format!("{flag} wants a number, got `{value}`"))
}

fn parse(argv: &[String]) -> Result<Args, String> {
    let mut source: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut accent: Option<[u8; 3]> = None;
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut shape = Shape::default();
    let mut art_width = 0.33;
    let mut art_height = 0.66;
    let mut inset = -0.02;
    let mut inset_x: Option<f32> = None;
    let mut inset_y: Option<f32> = None;
    let mut fit = Fit::Contain;

    let mut i = 0;
    while i < argv.len() {
        let flag = argv[i].as_str();
        let value = || -> Result<String, String> {
            argv.get(i + 1)
                .cloned()
                .ok_or_else(|| format!("{flag} wants a value"))
        };
        match flag {
            "--source" => source = Some(PathBuf::from(value()?)),
            "--out-dir" => out_dir = Some(PathBuf::from(value()?)),
            "--accent" => accent = Some(parse_accent(&value()?)?),
            "--width" => width = Some(number(flag, &value()?)?),
            "--height" => height = Some(number(flag, &value()?)?),
            "--art-width" => art_width = number(flag, &value()?)?,
            "--art-height" => art_height = number(flag, &value()?)?,
            "--inset" => inset = number(flag, &value()?)?,
            "--inset-x" => inset_x = Some(number(flag, &value()?)?),
            "--inset-y" => inset_y = Some(number(flag, &value()?)?),
            "--black" => shape.black = number(flag, &value()?)?,
            "--white" => shape.white = number(flag, &value()?)?,
            "--gamma" => shape.gamma = number(flag, &value()?)?,
            "--opacity" => shape.opacity = number(flag, &value()?)?,
            "--fade-bottom" => shape.fade_bottom = number(flag, &value()?)?,
            "--fade-curve" => shape.fade_curve = Fade::parse(&value()?).ok_or("--fade-curve wants linear or smooth")?,
            "--polarity" => {
                shape.polarity = Polarity::parse(&value()?).ok_or("--polarity wants auto, ink, light or source")?
            }
            "--fit" => fit = Fit::parse(&value()?).ok_or("--fit wants contain or cover")?,
            "--anchor" => {
                let anchor = value()?;
                if anchor != "bottom-right" {
                    return Err(format!("--anchor {anchor} is not supported; the art is anchored to the bottom-right"));
                }
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
        i += 2;
    }

    shape.accent = accent.ok_or("--accent is required")?;
    let width = width.ok_or("--width is required")?;
    let height = height.ok_or("--height is required")?;
    if width == 0 || height == 0 {
        return Err("--width and --height must be more than zero".into());
    }
    Ok(Args {
        source: source.ok_or("--source is required")?,
        out_dir: out_dir.ok_or("--out-dir is required")?,
        shape,
        width,
        height,
        art_width,
        art_height,
        inset: (inset_x.unwrap_or(inset), inset_y.unwrap_or(inset)),
        fit,
    })
}

fn parse_accent(value: &str) -> Result<[u8; 3], String> {
    let hex = value.strip_prefix('#').unwrap_or(value);
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("--accent wants #rrggbb, got `{value}`"));
    }
    let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).map_err(|e| e.to_string());
    Ok([channel(0)?, channel(2)?, channel(4)?])
}

fn as_hex(accent: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", accent[0], accent[1], accent[2])
}

fn round3(value: f32) -> f64 {
    (value as f64 * 1000.0).round() / 1000.0
}

fn decode(path: &Path) -> Result<RgbaImage, String> {
    let reader = image::ImageReader::open(path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?
        .with_guessed_format()
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let image = reader
        .decode()
        .map_err(|e| format!("cannot decode {}: {e}", path.display()))?;
    Ok(image.to_rgba8())
}

fn run(argv: &[String]) -> Result<String, String> {
    if argv.iter().any(|a| a == "--help" || a == "-h") {
        return Ok(USAGE.to_string());
    }
    let args = parse(argv)?;
    let source = decode(&args.source)?;
    if source.width() == 0 || source.height() == 0 {
        return Err(format!("{} has no pixels", args.source.display()));
    }

    let shape = &args.shape;
    let canvas = render(
        &source,
        args.width,
        args.height,
        (args.art_width, args.art_height),
        args.inset,
        args.fit,
        shape,
    );

    let digest = sha1_hex12(canvas.as_raw());
    let name = format!("{digest}.png");
    std::fs::create_dir_all(&args.out_dir)
        .map_err(|e| format!("cannot create {}: {e}", args.out_dir.display()))?;
    let out = args.out_dir.join(&name);
    canvas
        .save_with_format(&out, image::ImageFormat::Png)
        .map_err(|e| format!("cannot write {}: {e}", out.display()))?;

    let folder = args
        .out_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "silhouette".into());
    let place = placement(
        (args.width, args.height),
        (args.art_width, args.art_height),
        args.inset,
        source.dimensions(),
        args.fit,
    );
    let (above, inside) = mean_alpha(&canvas, &place, shape.fade_bottom);

    Ok(json!({
        "ok": true,
        "out": out.to_string_lossy(),
        "rel": format!("{folder}/{name}"),
        "digest": digest,
        "width": args.width,
        "height": args.height,
        "accent": as_hex(shape.accent),
        "polarity": shape.polarity.resolve().name(),
        "opacity": round3(shape.opacity),
        "fade_bottom": round3(shape.fade_bottom),
        "inset_x": round3(args.inset.0),
        "inset_y": round3(args.inset.1),
        "mean_alpha": round3(above),
        "mean_alpha_in_fade": round3(inside),
    })
    .to_string())
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match run(&argv) {
        Ok(line) => println!("{line}"),
        Err(error) => {
            println!("{}", json!({ "ok": false, "error": error }));
            std::process::exit(1);
        }
    }
}
