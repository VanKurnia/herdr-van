//! The Step 3 number table: polarity, levels, gamma, source alpha, opacity, the fade, geometry and
//! the digest. Every source is built here, so nothing on disk can drift.

use background_silhouette::pixels::{fade_at, placement, render, Fade, Fit, Polarity, Shape};
use background_silhouette::sha1_hex12;
use image::{Rgba, RgbaImage};

const ACCENT: [u8; 3] = [0x7a, 0xa2, 0xf7];

/// The look-switches turned off, so a test's numbers are levels and polarity alone.
fn plain(polarity: Polarity) -> Shape {
    Shape {
        accent: ACCENT,
        polarity,
        black: 0.0,
        white: 1.0,
        gamma: 1.0,
        opacity: 1.0,
        fade_bottom: 0.0,
        fade_curve: Fade::Linear,
    }
}

fn chosen(polarity: Polarity) -> Shape {
    Shape {
        accent: ACCENT,
        polarity,
        ..Shape::default()
    }
}

fn image(pixels: &[[u8; 4]], width: u32, height: u32) -> RgbaImage {
    let mut image = RgbaImage::new(width, height);
    for (i, px) in pixels.iter().enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        image.put_pixel(x, y, Rgba(*px));
    }
    image
}

fn solid(width: u32, height: u32, px: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(width, height, Rgba(px))
}

fn alphas(canvas: &RgbaImage) -> Vec<u8> {
    canvas.pixels().map(|p| p.0[3]).collect()
}

fn whole(source: &RgbaImage, shape: &Shape) -> RgbaImage {
    let (w, h) = source.dimensions();
    render(source, w, h, (1.0, 1.0), (0.0, 0.0), Fit::Contain, shape)
}

#[test]
fn ink_polarity_inverts_plain_luma() {
    let source = image(
        &[
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [255, 0, 0, 255],
            [0, 255, 0, 255],
        ],
        2,
        2,
    );
    let canvas = whole(&source, &plain(Polarity::Ink));
    assert_eq!(alphas(&canvas), vec![255, 0, 201, 73]);
}

#[test]
fn light_polarity_is_plain_luma() {
    let source = image(
        &[
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [255, 0, 0, 255],
            [0, 255, 0, 255],
        ],
        2,
        2,
    );
    let canvas = whole(&source, &plain(Polarity::Light));
    assert_eq!(alphas(&canvas), vec![0, 255, 54, 182]);
}

#[test]
fn levels_stretch_the_midpoint() {
    // 128/255 through levels 0.25..0.75 is 0.50392, so the alpha is 128.5 and quantises up to 129.
    // Inverted it is 0.49608, i.e. 126.5, which quantises down to 126: the two mirror each other only
    // at a luma of exactly 0.5, which no 8-bit grey can express.
    let source = solid(2, 2, [128, 128, 128, 255]);
    let mut shape = plain(Polarity::Light);
    shape.black = 0.25;
    shape.white = 0.75;
    assert_eq!(alphas(&whole(&source, &shape)), vec![129, 129, 129, 129]);

    shape.polarity = Polarity::Ink;
    assert_eq!(alphas(&whole(&source, &shape)), vec![126, 126, 126, 126]);
}

#[test]
fn gamma_two_squares_the_luma() {
    let source = solid(2, 2, [128, 128, 128, 255]);
    let mut shape = plain(Polarity::Light);
    shape.gamma = 2.0;
    assert_eq!(alphas(&whole(&source, &shape)), vec![64, 64, 64, 64]);
}

#[test]
fn source_polarity_keeps_the_sources_alpha_flat() {
    let source = solid(2, 2, [255, 255, 255, 128]);
    let mut shape = plain(Polarity::Source);
    shape.black = 0.9; // levels are skipped for a flat silhouette
    assert_eq!(alphas(&whole(&source, &shape)), vec![128, 128, 128, 128]);
}

#[test]
fn opacity_scales_the_alpha() {
    let source = solid(2, 2, [255, 255, 255, 255]);
    let mut shape = plain(Polarity::Light);
    shape.opacity = 0.80;
    assert_eq!(alphas(&whole(&source, &shape)), vec![204, 204, 204, 204]);
}

#[test]
fn the_bottom_fade_falls_to_nothing_across_its_band() {
    assert_eq!(fade_at(6, 10, 0.40, Fade::Linear), 1.0);
    assert!((fade_at(8, 10, 0.40, Fade::Linear) - 0.5).abs() < 1e-6);
    assert!((fade_at(9, 10, 0.40, Fade::Linear) - 0.25).abs() < 1e-6);

    let source = solid(10, 10, [255, 255, 255, 255]);
    let mut shape = plain(Polarity::Light);
    shape.fade_bottom = 0.40;
    let canvas = render(&source, 10, 10, (1.0, 1.0), (0.0, 0.0), Fit::Contain, &shape);
    let column = alphas(&canvas);
    assert_eq!(column[6 * 10], 255);
    assert_eq!(column[8 * 10], 128);
    assert_eq!(column[9 * 10], 64);
}

#[test]
fn the_smooth_curve_hides_the_bands_onset() {
    let source = solid(10, 10, [255, 255, 255, 255]);
    let mut shape = plain(Polarity::Light);
    shape.fade_bottom = 0.40;
    shape.fade_curve = Fade::Smooth;
    let canvas = render(&source, 10, 10, (1.0, 1.0), (0.0, 0.0), Fit::Contain, &shape);
    // A quarter into the band: linear would read 191.
    assert_eq!(alphas(&canvas)[7 * 10], 215);
}

#[test]
fn the_chosen_look_end_to_end() {
    let source = solid(10, 10, [255, 255, 255, 255]);
    let canvas = render(&source, 10, 10, (1.0, 1.0), (0.0, 0.0), Fit::Contain, &chosen(Polarity::Light));
    let column = alphas(&canvas);
    assert_eq!(column[0], 204);
    assert_eq!(column[9 * 10], 51);
}

#[test]
fn nothing_outside_the_art_box_gains_alpha() {
    let source = solid(4, 4, [255, 255, 255, 255]);
    let canvas = render(&source, 10, 10, (0.5, 0.5), (0.1, 0.1), Fit::Contain, &chosen(Polarity::Light));
    for y in 0..10u32 {
        for x in 0..10u32 {
            let inside = (4..9).contains(&x) && (4..9).contains(&y);
            if !inside {
                assert_eq!(canvas.get_pixel(x, y).0[3], 0, "pixel ({x},{y}) is outside the art");
            }
        }
    }
}

#[test]
fn a_contained_art_fills_the_bottom_right_of_its_box() {
    let source = solid(4, 4, [255, 255, 255, 255]);
    let canvas = render(&source, 10, 10, (0.5, 0.5), (0.0, 0.0), Fit::Contain, &plain(Polarity::Light));
    for y in 0..10u32 {
        for x in 0..10u32 {
            let expected = if x >= 5 && y >= 5 { 255 } else { 0 };
            let px = canvas.get_pixel(x, y).0;
            assert_eq!(px[3], expected, "pixel ({x},{y})");
            if expected == 255 {
                assert_eq!([px[0], px[1], px[2]], ACCENT);
            }
        }
    }
}

#[test]
fn a_positive_inset_pulls_the_art_in_from_the_edge() {
    let source = solid(4, 4, [255, 255, 255, 255]);
    let canvas = render(&source, 10, 10, (0.5, 0.5), (0.1, 0.1), Fit::Contain, &plain(Polarity::Light));
    let place = placement((10, 10), (0.5, 0.5), (0.1, 0.1), (4, 4), Fit::Contain);
    assert_eq!((place.x, place.y), (4, 4));
    assert_eq!(canvas.get_pixel(9, 9).0[3], 0);
    assert_eq!(canvas.get_pixel(8, 8).0[3], 255);
}

#[test]
fn a_negative_inset_bleeds_the_art_past_the_edge() {
    let source = solid(4, 4, [255, 255, 255, 255]);
    let canvas = render(&source, 10, 10, (0.5, 0.5), (-0.1, -0.1), Fit::Contain, &plain(Polarity::Light));
    let place = placement((10, 10), (0.5, 0.5), (-0.1, -0.1), (4, 4), Fit::Contain);
    assert_eq!((place.x, place.y, place.width, place.height), (6, 6, 5, 5));
    assert_eq!(canvas.get_pixel(5, 5).0[3], 0);
    assert_eq!(canvas.get_pixel(6, 6).0[3], 255);
    assert_eq!(canvas.get_pixel(9, 9).0[3], 255);
    // One column and one row of the 5x5 art fell outside the canvas.
    let painted = alphas(&canvas).into_iter().filter(|a| *a > 0).count();
    assert_eq!(painted, 16);
}

#[test]
fn a_soft_edge_is_resampled_without_a_halo() {
    // 32x32: a transparent border wider than the resampling kernel reaches, then a 2 px alpha
    // falloff and a solid core. Alpha lives in its own channel, so the downscale cannot smear the
    // figure into the empty page around it.
    let mut source = RgbaImage::new(32, 32);
    for (x, y, px) in source.enumerate_pixels_mut() {
        let dx = (15.5 - x as f32).abs();
        let dy = (15.5 - y as f32).abs();
        let d = dx.max(dy);
        let falloff = ((7.5 - d) / 2.0).clamp(0.0, 1.0);
        let a = (255.0 * falloff).round() as u8;
        *px = Rgba([255, 255, 255, a]);
    }
    let canvas = render(&source, 16, 16, (1.0, 1.0), (0.0, 0.0), Fit::Contain, &plain(Polarity::Light));
    let at = |x: u32, y: u32| canvas.get_pixel(x, y).0[3];

    for (x, y) in [(0, 0), (15, 0), (0, 15), (15, 15)] {
        assert_eq!(at(x, y), 0, "corner ({x},{y}) gained alpha");
    }
    // Lanczos3 rings: 3 levels at the ramp's tail and a 1-level dip on the flat core. The figure is
    // still carried only where the source carries it, and rises from its edge to that core.
    let row: Vec<u8> = (0..16).map(|x| at(x, 8)).collect();
    assert!(row[..4].iter().all(|a| *a < 4), "ringing reached the empty page: {row:?}");
    let onset = row.iter().position(|a| *a > 16).expect("the figure never starts");
    let peak = row.iter().position(|a| *a == *row.iter().max().unwrap()).unwrap();
    assert!(
        row[onset..=peak]
            .windows(2)
            .all(|w| w[1] as i32 + 1 >= w[0] as i32),
        "the ramp dips on its way into the figure: {row:?}"
    );
    assert_eq!(row[onset..].iter().max(), Some(&255));
}

#[test]
fn the_digest_is_twelve_lowercase_hex_characters() {
    let first = sha1_hex12(b"background-silhouette");
    let second = sha1_hex12(b"background-silhouette");
    assert_eq!(first, second);
    assert_eq!(first.len(), 12);
    assert!(first.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    assert_ne!(first, sha1_hex12(b"background-silhouette "));
}
#[test]
fn each_axis_takes_its_own_inset() {
    // The person's layout: bleeding off the right edge, lifted 25% above the bottom one.
    let source = solid(4, 4, [255, 255, 255, 255]);
    let place = placement((100, 100), (0.5, 0.5), (-0.02, 0.25), (4, 4), Fit::Contain);
    // box: right at 102, bottom at 75, 50x50 -> the square source fills it exactly
    assert_eq!(place.rect, (52, 25, 50, 50));
    assert_eq!((place.x, place.y, place.width, place.height), (52, 25, 50, 50));

    let canvas = render(&source, 100, 100, (0.5, 0.5), (-0.02, 0.25), Fit::Contain, &plain(Polarity::Light));
    let at = |x: u32, y: u32| canvas.get_pixel(x, y).0[3];
    assert_eq!(at(99, 74), 255, "the art must reach its lifted bottom edge");
    assert_eq!(at(50, 74), 0, "nothing left of the art");
    assert_eq!(at(99, 76), 0, "nothing in the 25% padding below it");
}
