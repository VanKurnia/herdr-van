//! The ramp's 3-row sawtooth must go, and the grid must not feel it.
//!
//! At the window's own size the base's gradient is painted 1:1, so its own per-row texture (a 3-4
//! code oscillation every ~3 rows) is at full contrast across the whole width. The eye reads that
//! as flat terraces with hard cliffs — "the bit depth looks smaller and more visible". `paint_wallpaper`
//! now low-passes the ramp with a 7-tap binomial before the grid deltas are added, which nulls a
//! 3-row rhythm and leaves DC exactly where it was.
//!
//! So this asserts the two halves of that bargain, on the pixels:
//!   (a) the ramp is smooth: the row-to-row delta reverses direction rarely between lines;
//!   (b) the grid is still the grid: every line is one row, a strict maximum, and as strong as the
//!       base meant it to be in the stretch before the base fades it out;
//!   (c) the plateau under the horizon is still one colour.

mod common;

use common::{corpus, exe, temp_home};
use image::RgbImage;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// The window the wallpaper is painted for: what the person complained about.
const SIZE: (u32, u32) = (1906, 1017);
/// The base's height, which is what its 20-px pitch is a constant of.
const BASE_HEIGHT: u32 = 1440;
/// Rows the sawtooth is measured over: the ramp proper, well clear of the horizon.
const BAND: (i64, i64) = (50, 650);
/// Rows over which the base's own line deltas are at full strength.
///
/// The base fades its horizontal lines out towards the horizon (its `dh` deltas run 14 down to 0),
/// so a "lines are 10 codes tall" bar can only hold above that fade. Measured in this stretch: 9.1
/// to 18.1 codes without the filter, 11.1 to 14.2 with it.
const STRONG: (i64, i64) = (50, 400);
/// Direction reversals per gap row. 0.53 without the filter, 0.04 with it — the bar separates them.
const MAX_REVERSAL_RATE: f64 = 0.35;

/// Run the binary the way the mod runs it, at the window's size, and decode the wallpaper it wrote.
fn generate(cover: &Path, home: &Path) -> RgbImage {
    let size_arg = format!("{}x{}", SIZE.0, SIZE.1);
    let out = Command::new(exe())
        .args([
            "--cover",
            &cover.to_string_lossy(),
            "--app-home",
            &home.to_string_lossy(),
            "--data-dir",
            &home.join("data").to_string_lossy(),
            "--title",
            "ramp",
            "--size",
            &size_arg,
        ])
        .output()
        .expect("cannot run the pywal exe");
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .expect("no stdout line");
    let payload: serde_json::Value = serde_json::from_str(line).unwrap();
    assert_eq!(payload["ok"], true, "generation failed: {payload}");
    let path = PathBuf::from(payload["wallpaper_path"].as_str().unwrap());
    image::ImageReader::open(&path)
        .unwrap()
        .decode()
        .unwrap()
        .into_rgb8()
}

/// The fit the run cached: the horizon as a fraction of the height, which is what the model says.
fn horizon_fraction(home: &Path) -> f64 {
    let entry = std::fs::read_dir(home.join("data"))
        .expect("data dir")
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with("model2-"))
        .expect("no model cache");
    let text = std::fs::read_to_string(entry.path()).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["horizon"].as_f64().expect("horizon is not a number")
}

/// One painted wallpaper at the window's size: its rows and the grid that size implies.
struct Grid {
    /// Mean luma of each row over the columns that are not vertical grid lines: those carry their
    /// own per-row deltas and would swamp the row's value.
    rows: Vec<f64>,
    pitch: i64,
    offset: i64,
    width: u32,
    height: u32,
}

fn grid(img: &RgbImage) -> Grid {
    let (width, height) = img.dimensions();
    let scale = height as f64 / BASE_HEIGHT as f64;
    let pitch = ((20.0 * scale).round() as i64).max(2);
    let offset = ((10.0 * scale).round() as i64).clamp(1, pitch - 1);
    let rows = (0..height)
        .map(|y| {
            let (mut sum, mut n) = (0.0, 0u32);
            for x in 0..width as i64 {
                if (x - offset).rem_euclid(pitch) == 0 {
                    continue;
                }
                let p = img.get_pixel(x as u32, y).0;
                sum += p[0] as f64 * 0.2126 + p[1] as f64 * 0.7152 + p[2] as f64 * 0.0722;
                n += 1;
            }
            sum / n as f64
        })
        .collect();
    Grid {
        rows,
        pitch,
        offset,
        width,
        height,
    }
}

impl Grid {
    fn is_line(&self, y: i64) -> bool {
        (y - self.offset).rem_euclid(self.pitch) == 0
    }

    /// A row between lines, and not touching one: the ramp, undiluted by a line's own step.
    fn is_gap(&self, y: i64) -> bool {
        !self.is_line(y) && !self.is_line(y - 1) && !self.is_line(y + 1)
    }

    /// Direction reversals of the row-to-row delta, and the gap rows they were measured over.
    ///
    /// A run restarts after every line: the step a line adds is the grid, not the ramp's rhythm, and
    /// counting it would make this measure about the grid.
    fn reversals(&self, from: i64, to: i64) -> (usize, usize) {
        let (mut revs, mut gap_rows) = (0usize, 0usize);
        let mut prev: Option<f64> = None;
        let mut last = 0i8;
        for y in from..to {
            if !self.is_gap(y) {
                prev = None;
                last = 0;
                continue;
            }
            gap_rows += 1;
            if let Some(p) = prev {
                let d = self.rows[y as usize] - p;
                if d.abs() > 1e-9 {
                    let s: i8 = if d > 0.0 { 1 } else { -1 };
                    if last != 0 && s != last {
                        revs += 1;
                    }
                    last = s;
                }
            }
            prev = Some(self.rows[y as usize]);
        }
        (revs, gap_rows)
    }

    fn mean_luma(&self, from: i64, to: i64) -> f64 {
        let rows: Vec<f64> = (from..to)
            .filter(|&y| self.is_gap(y))
            .map(|y| self.rows[y as usize])
            .collect();
        rows.iter().sum::<f64>() / rows.len() as f64
    }

    /// How far the line row stands above the row `dy` rows away, on both sides, and the smaller.
    fn lift(&self, y: i64, dy: i64) -> f64 {
        let lo = self.rows[y as usize] - self.rows[(y - dy) as usize];
        let hi = self.rows[y as usize] - self.rows[(y + dy) as usize];
        lo.min(hi)
    }
}

/// The picture, painted once for all three tests: the corpus gradient cover at the window's size.
fn painted() -> &'static (RgbImage, PathBuf) {
    static PAINTED: OnceLock<(RgbImage, PathBuf)> = OnceLock::new();
    PAINTED.get_or_init(|| {
        let cover = corpus()
            .into_iter()
            .find(|p| p.file_name().unwrap().to_string_lossy().contains("gradient"))
            .expect("gradient cover");
        let home = temp_home("ramp");
        let img = generate(&cover, &home);
        (img, home)
    })
}

/// (a) The sawtooth is gone. This is the assertion that fails before the filter and passes after.
#[test]
fn the_ramp_between_the_lines_does_not_oscillate() {
    let (img, _) = painted();
    let g = grid(img);
    let (revs, gap_rows) = g.reversals(BAND.0, BAND.1);
    let rate = revs as f64 / gap_rows as f64;
    println!(
        "{}x{} pitch {} offset {}: {} reversals over {gap_rows} gap rows in {}..{} = {rate:.3} per row (bar {MAX_REVERSAL_RATE}); mean luma {:.3}",
        g.width,
        g.height,
        g.pitch,
        g.offset,
        revs,
        BAND.0,
        BAND.1,
        g.mean_luma(BAND.0, BAND.1),
    );
    assert!(
        rate <= MAX_REVERSAL_RATE,
        "the ramp still oscillates: {rate:.3} reversals per gap row (bar {MAX_REVERSAL_RATE})"
    );
}

/// (b) The grid survived the filter: one sharp row per line, at the strength the base meant.
#[test]
fn the_grid_is_still_one_sharp_row() {
    let (img, home) = painted();
    let g = grid(img);
    let horizon = (horizon_fraction(home) * g.height as f64).round() as i64;
    let (mut drawn, mut strongest, mut weakest) = (0, f64::MIN, f64::MAX);
    for y in (g.offset..g.height as i64 - 2).step_by(g.pitch as usize) {
        if y >= horizon {
            // Below the horizon the grid is gone; the plateau test covers what is there instead.
            continue;
        }
        let lift = g.lift(y, 1);
        if lift <= 0.5 {
            // The base does not paint every line: its own deltas run out before the horizon, and a
            // zero delta is painted as nothing. There is no line here to be one row thick, and a
            // row that has no lift cannot have a smeared neighbour either — a smeared line keeps
            // half its lift and is caught by the checks above. Measured on the base: `dh` runs 14
            // down to 0 over 48 lines, so this is the tail of the taper, not a defect.
            continue;
        }
        drawn += 1;
        assert!(
            g.lift(y, 1) > 0.5 && g.lift(y, 2) > 0.5,
            "the line at {y} is not a local maximum over two rows ({} / {})",
            g.lift(y, 1),
            g.lift(y, 2)
        );
        if y >= STRONG.0 && y < STRONG.1 {
            strongest = strongest.max(lift);
            weakest = weakest.min(lift);
            assert!(
                lift >= 10.0,
                "the line at {y} stands only {lift:.2} codes above its neighbours: the filter reached the grid"
            );
        }
    }
    println!(
        "{} lines above the horizon row {horizon}; in {}..{} the rise is {weakest:.2}..{strongest:.2} codes",
        drawn, STRONG.0, STRONG.1
    );
    assert!(drawn > 20, "only {drawn} lines were painted");
}

/// (c) The clamp at the horizon holds: below it the picture is one flat colour, the plateau's.
#[test]
fn the_plateau_below_the_horizon_is_one_colour() {
    let (img, home) = painted();
    let g = grid(img);
    let horizon = (horizon_fraction(home) * g.height as f64).round() as i64;
    let flat = *img.get_pixel(g.width - 1, g.height - 1);
    for y in horizon..g.height as i64 {
        for x in 0..g.width {
            let p = img.get_pixel(x, y as u32);
            assert_eq!(
                p, &flat,
                "row {y} (below the horizon row {horizon}) is {} at x={x}, not the plateau {flat:?}",
                format_args!("{p:?}")
            );
        }
    }
    println!("rows {horizon}..{} are all {flat:?}", g.height);
}
