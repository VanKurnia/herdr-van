//! The pixel maths: a decoded source becomes an accent-coloured, alpha-only figure on a transparent
//! canvas.
//!
//! Luma and the source's alpha are reduced to two single-channel images before either is resized, so
//! no RGB filter ever runs across mixed alpha: resizing straight RGBA drags soft edges toward black.

use image::imageops::{self, FilterType};
use image::{GrayImage, Luma, Rgba, RgbaImage};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Polarity {
    /// `Light`, or `Source` when it is asked for deliberately. Only the command line's fallback.
    Auto,
    /// Dark ink on a light page: shading survives the way a photograph reads.
    Light,
    /// Light ink on a dark page, for line art whose outlines are dark and whose paper is white.
    Ink,
    /// One flat colour: levels and polarity are skipped.
    Source,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    Contain,
    Cover,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fade {
    Linear,
    Smooth,
}

pub struct Shape {
    pub accent: [u8; 3],
    pub polarity: Polarity,
    pub black: f32,
    pub white: f32,
    pub gamma: f32,
    pub opacity: f32,
    pub fade_bottom: f32,
    pub fade_curve: Fade,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            accent: [0x7a, 0xa2, 0xf7],
            polarity: Polarity::Light,
            black: 0.05,
            white: 0.95,
            gamma: 1.0,
            opacity: 0.80,
            fade_bottom: 0.40,
            fade_curve: Fade::Linear,
        }
    }
}

impl Polarity {
    pub fn name(self) -> &'static str {
        match self {
            Polarity::Auto => "auto",
            Polarity::Light => "light",
            Polarity::Ink => "ink",
            Polarity::Source => "source",
        }
    }

    /// `Auto` is `Light`: on a shaded cut-out any other reading threw the art away.
    pub fn resolve(self) -> Polarity {
        match self {
            Polarity::Auto => Polarity::Light,
            other => other,
        }
    }
}

impl Fit {
    pub fn parse(value: &str) -> Option<Fit> {
        match value {
            "contain" => Some(Fit::Contain),
            "cover" => Some(Fit::Cover),
            _ => None,
        }
    }
}

impl Fade {
    pub fn parse(value: &str) -> Option<Fade> {
        match value {
            "linear" => Some(Fade::Linear),
            "smooth" => Some(Fade::Smooth),
            _ => None,
        }
    }
}

impl Polarity {
    pub fn parse(value: &str) -> Option<Polarity> {
        match value {
            "auto" => Some(Polarity::Auto),
            "light" => Some(Polarity::Light),
            "ink" => Some(Polarity::Ink),
            "source" => Some(Polarity::Source),
            _ => None,
        }
    }
}

/// Where the art lands on the canvas, in canvas pixels.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub rect: (i32, i32, i32, i32),
}

/// The art box: `box_frac` of the canvas, its bottom-right corner at `(w, h)` less `inset` on each
/// axis. A negative inset pushes the art past the edge, so the app crops it; the two axes are separate
/// so a figure can sit above the bottom edge while still bleeding off the right one.
pub fn placement(
    (w, h): (u32, u32),
    box_frac: (f32, f32),
    inset: (f32, f32),
    source: (u32, u32),
    fit: Fit,
) -> Placement {
    let box_w = ((w as f32) * box_frac.0).round().max(1.0) as i32;
    let box_h = ((h as f32) * box_frac.1).round().max(1.0) as i32;
    let box_right = (w as f32 - inset.0 * w as f32).round() as i32;
    let box_bottom = (h as f32 - inset.1 * h as f32).round() as i32;
    let box_left = box_right - box_w;
    let box_top = box_bottom - box_h;

    let sw = source.0.max(1) as f32;
    let sh = source.1.max(1) as f32;
    let scale = match fit {
        Fit::Contain => (box_w as f32 / sw).min(box_h as f32 / sh),
        Fit::Cover => (box_w as f32 / sw).max(box_h as f32 / sh),
    };
    let width = ((sw * scale).round().max(1.0)) as u32;
    let height = ((sh * scale).round().max(1.0)) as u32;

    // `Contain` keeps the box's bottom-right corner: a figure peeking in from an edge stays there.
    // `Cover` fills the box and crops the overflow equally on both sides.
    let (x, y) = match fit {
        Fit::Contain => (
            box_right - width as i32,
            box_bottom - height as i32,
        ),
        Fit::Cover => (
            box_left + (box_w - width as i32) / 2,
            box_top + (box_h - height as i32) / 2,
        ),
    };

    Placement {
        x,
        y,
        width,
        height,
        rect: (box_left, box_top, box_w, box_h),
    }
}

/// The multiplier at row `row` of `art_h`: 1 above the band, falling to 0 at the art's bottom.
pub fn fade_at(row: u32, art_h: u32, fade_bottom: f32, curve: Fade) -> f32 {
    let start = (1.0 - fade_bottom) * art_h as f32;
    let y = row as f32;
    let fade = if y <= start {
        1.0
    } else {
        let span = art_h as f32 - start;
        if span <= 0.0 {
            1.0
        } else {
            (1.0 - (y - start) / span).clamp(0.0, 1.0)
        }
    };
    match curve {
        Fade::Linear => fade,
        Fade::Smooth => fade * fade * (3.0 - 2.0 * fade),
    }
}

fn level(luma: f32, shape: &Shape) -> f32 {
    let t = if shape.white > shape.black {
        ((luma - shape.black) / (shape.white - shape.black)).clamp(0.0, 1.0)
    } else {
        luma.clamp(0.0, 1.0)
    };
    t.powf(shape.gamma)
}

pub fn render(
    source: &RgbaImage,
    w: u32,
    h: u32,
    box_frac: (f32, f32),
    inset: (f32, f32),
    fit: Fit,
    shape: &Shape,
) -> RgbaImage {
    let mut canvas = RgbaImage::from_pixel(w.max(1), h.max(1), Rgba([0, 0, 0, 0]));
    if w == 0 || h == 0 || source.width() == 0 || source.height() == 0 {
        return canvas;
    }

    let place = placement((w, h), box_frac, inset, source.dimensions(), fit);
    let (box_left, box_top, box_w, box_h) = place.rect;

    let mut luma = GrayImage::new(source.width(), source.height());
    let mut alpha = GrayImage::new(source.width(), source.height());
    for (x, y, px) in source.enumerate_pixels() {
        let [r, g, b, a] = px.0;
        let grey = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
        luma.put_pixel(x, y, Luma([grey.round_ties_even().clamp(0.0, 255.0) as u8]));
        alpha.put_pixel(x, y, Luma([a]));
    }
    let luma = imageops::resize(&luma, place.width, place.height, FilterType::Lanczos3);
    let alpha = imageops::resize(&alpha, place.width, place.height, FilterType::Lanczos3);

    let left = place.x.max(box_left).max(0);
    let top = place.y.max(box_top).max(0);
    let right = (place.x + place.width as i32)
        .min(box_left + box_w)
        .min(w as i32);
    let bottom = (place.y + place.height as i32)
        .min(box_top + box_h)
        .min(h as i32);

    let polarity = shape.polarity.resolve();
    let [ar, ag, ab] = shape.accent;

    for y in top..bottom {
        let row = (y - place.y) as u32;
        let fade = fade_at(row, place.height, shape.fade_bottom, shape.fade_curve);
        for x in left..right {
            let col = (x - place.x) as u32;
            let grey = luma.get_pixel(col, row).0[0] as f32 / 255.0;
            let source_alpha = alpha.get_pixel(col, row).0[0] as f32 / 255.0;
            let coverage = match polarity {
                Polarity::Source => 1.0,
                Polarity::Light => level(grey, shape),
                _ => 1.0 - level(grey, shape),
            };
            let a = 255.0 * coverage * source_alpha * shape.opacity * fade;
            canvas.put_pixel(
                x as u32,
                y as u32,
                Rgba([ar, ag, ab, a.round_ties_even().clamp(0.0, 255.0) as u8]),
            );
        }
    }

    canvas
}

/// The two means the command line reports, both over the art box only: above the fade line — the
/// alpha that actually sits behind terminal text — and inside the band.
pub fn mean_alpha(canvas: &RgbaImage, place: &Placement, fade_bottom: f32) -> (f32, f32) {
    let (w, h) = canvas.dimensions();
    let (box_left, box_top, box_w, box_h) = place.rect;
    let band_from = place.y as f32 + (1.0 - fade_bottom) * place.height as f32;

    let mut above = (0.0f64, 0u64);
    let mut inside = (0.0f64, 0u64);
    for y in box_top.max(0)..(box_top + box_h).min(h as i32) {
        for x in box_left.max(0)..(box_left + box_w).min(w as i32) {
            let value = canvas.get_pixel(x as u32, y as u32).0[3] as f64 / 255.0;
            if (y as f32) < band_from {
                above.0 += value;
                above.1 += 1;
            } else {
                inside.0 += value;
                inside.1 += 1;
            }
        }
    }
    let mean = |sum: f64, n: u64| if n == 0 { 0.0 } else { (sum / n as f64) as f32 };
    (mean(above.0, above.1), mean(inside.0, inside.1))
}
