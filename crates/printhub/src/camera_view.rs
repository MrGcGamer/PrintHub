//! What the failure check shows the model: the camera frame and a drawing of what should be on
//! the bed by now, seen from the chamber camera's own position, both cropped to the same square
//! around the part.

use std::{
    fs::File,
    io::{self, BufReader},
    path::Path,
};

use crate::{
    jobs,
    preview::{self, Canvas, Kind, Line},
};

/// The CC2's chamber camera, measured with a calibration print (STATUS.md, 2026-12-14):
/// OpenCV's pinhole model with two radial distortion terms. World coordinates are the G-code's
/// X and Y, and Z up with the nozzle at 0, so the bed's top sits at minus the current layer's Z.
mod cc2 {
    pub const WIDTH: usize = 640;
    pub const HEIGHT: usize = 360;
    pub const F: f32 = 446.205;
    pub const CX: f32 = 320.0;
    pub const CY: f32 = 180.0;
    pub const K1: f32 = -0.425_993;
    pub const K2: f32 = 0.237_391;
    pub const R: [[f32; 3]; 3] = [
        [0.704_863, 0.709_245, 0.011_784],
        [0.098_247, -0.081_161, -0.991_847],
        [-0.702_506, 0.700_274, -0.126_888],
    ];
    pub const T: [f32; 3] = [-200.7366, -9.4902, 220.4004];
}

/// Side of both square pictures sent to the model, in pixels.
pub const OUT: usize = 448;
const SUPERSAMPLE: usize = 2;
/// The crop's side as a multiple of the part's size, so strands around it stay in view.
const MARGIN: f32 = 1.6;
const MIN_SIDE: f32 = 96.0;
/// Close to the textured plate as the camera shows it.
const BED: [u8; 3] = [0x2a, 0x2a, 0x2a];
/// From the camera's side and above, like the chamber light: walls facing the camera are lit.
const LIGHT: [f32; 3] = [0.5, -0.5, 0.7];
/// Beyond about the image corner the distortion polynomial no longer describes the lens.
const MAX_R2: f32 = 1.2;

/// `[x, y, depth]` in frame pixels, or `None` outside the camera's view.
fn project(p: [f32; 3]) -> Option<[f32; 3]> {
    let c = [0, 1, 2]
        .map(|i| cc2::R[i][0] * p[0] + cc2::R[i][1] * p[1] + cc2::R[i][2] * p[2] + cc2::T[i]);
    if c[2] < 10.0 {
        return None;
    }
    let (x, y) = (c[0] / c[2], c[1] / c[2]);
    let r2 = x * x + y * y;
    if r2 > MAX_R2 {
        return None;
    }
    let d = 1.0 + cc2::K1 * r2 + cc2::K2 * r2 * r2;
    Some([cc2::F * x * d + cc2::CX, cc2::F * y * d + cc2::CY, c[2]])
}

/// A square of the frame, in frame pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crop {
    pub x: f32,
    pub y: f32,
    pub side: f32,
}

/// Around everything drawn, with room for strands, kept inside the frame.
fn crop_around(points: impl Iterator<Item = [f32; 3]>) -> Option<Crop> {
    let (mut low, mut high) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in points {
        for axis in 0..2 {
            low[axis] = low[axis].min(p[axis]);
            high[axis] = high[axis].max(p[axis]);
        }
    }
    if !low[0].is_finite() {
        return None;
    }
    let side = ((high[0] - low[0]).max(high[1] - low[1]) * MARGIN)
        .max(MIN_SIDE)
        .min(cc2::HEIGHT as f32);
    let centre = [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0];
    let place = |c: f32, size: usize| (c - side / 2.0).clamp(0.0, size as f32 - side);
    Some(Crop {
        x: place(centre[0], cc2::WIDTH),
        y: place(centre[1], cc2::HEIGHT),
        side,
    })
}

/// Both pictures, PNG, `OUT` pixels square.
pub struct Views {
    pub frame: Vec<u8>,
    pub drawing: Vec<u8>,
}

/// `None` when the frame is not the calibrated camera's size, or nothing is printed yet by
/// `layer`.
pub fn views(gcode: &Path, layer: i64, frame_jpeg: &[u8]) -> io::Result<Option<Views>> {
    let mut decoder = zune_jpeg::JpegDecoder::new(io::Cursor::new(frame_jpeg));
    let rgb = decoder
        .decode()
        .map_err(|err| io::Error::other(format!("{err:?}")))?;
    if decoder.dimensions() != Some((cc2::WIDTH, cc2::HEIGHT))
        || rgb.len() != cc2::WIDTH * cc2::HEIGHT * 3
    {
        return Ok(None);
    }
    let layer = u32::try_from(layer).unwrap_or(0);
    let mut lines: Vec<Line> = Vec::new();
    let colors = preview::walk(BufReader::new(File::open(gcode)?), |line| {
        if line.layer <= layer {
            lines.push(line.clone())
        }
    })?;
    let Some(drawing) = draw(&lines, &colors) else {
        return Ok(None);
    };
    let (crop, drawing) = drawing?;
    Ok(Some(Views {
        frame: crop_frame(&rgb, crop)?,
        drawing,
    }))
}

/// The lines as the camera sees them with the bed lowered to the highest one, cropped to the part
/// (the purge line and other start G-code are drawn but do not widen the crop).
fn draw(lines: &[Line], colors: &[[u8; 3]]) -> Option<io::Result<(Crop, Vec<u8>)>> {
    let z_now = lines
        .iter()
        .filter(|line| line.kind != Kind::Custom)
        .map(|line| line.to[2])
        .fold(f32::NEG_INFINITY, f32::max);
    if !z_now.is_finite() {
        return None;
    }
    let world = |[x, y, z]: [f32; 3]| [x, y, z - z_now];
    let crop = crop_around(
        lines
            .iter()
            .filter(|line| line.kind != Kind::Custom)
            .flat_map(|line| [line.from, line.to])
            .filter_map(|p| project(world(p))),
    )?;
    let side = OUT * SUPERSAMPLE;
    let scale = side as f32 / crop.side;
    let mut canvas = Canvas::new(side, side);
    for line in lines {
        let (Some(a), Some(b)) = (project(world(line.from)), project(world(line.to))) else {
            continue;
        };
        let base = preview::color_of(colors, line);
        let base = match line.kind {
            Kind::Support => base.map(|c| c / 2 + 0x7f),
            _ => base,
        };
        let rgb = preview::shade_lit(
            base,
            preview::normal(line, |p| project(world(p)).unwrap_or([0.0, 0.0, f32::MAX])),
            LIGHT,
        );
        let depth = (a[2] + b[2]) / 2.0;
        let width = (preview::LINE_MM * cc2::F / depth * scale).max(1.0);
        let pixel = |p: [f32; 3]| [(p[0] - crop.x) * scale, (p[1] - crop.y) * scale, p[2]];
        canvas.line(pixel(a), pixel(b), width, rgb);
    }
    Some(canvas.png(SUPERSAMPLE, Some(BED)).map(|png| (crop, png)))
}

/// The crop of a 640x360 RGB frame, scaled to `OUT` square with bilinear filtering.
fn crop_frame(rgb: &[u8], crop: Crop) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(OUT * OUT * 3);
    let step = crop.side / OUT as f32;
    let at = |x: usize, y: usize, c: usize| f32::from(rgb[(y * cc2::WIDTH + x) * 3 + c]);
    for oy in 0..OUT {
        let fy = (crop.y + (oy as f32 + 0.5) * step - 0.5).clamp(0.0, (cc2::HEIGHT - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(cc2::HEIGHT - 1);
        for ox in 0..OUT {
            let fx = (crop.x + (ox as f32 + 0.5) * step - 0.5).clamp(0.0, (cc2::WIDTH - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(cc2::WIDTH - 1);
            for c in 0..3 {
                let top = at(x0, y0, c) * (1.0 - tx) + at(x1, y0, c) * tx;
                let bottom = at(x0, y1, c) * (1.0 - tx) + at(x1, y1, c) * tx;
                out.push((top * (1.0 - ty) + bottom * ty).round() as u8);
            }
        }
    }
    preview::encode_png(&out, OUT, OUT, png::ColorType::Rgb)
}

/// The views for a job's check, drawn off the async threads. `None`, logged, when they cannot be
/// drawn; the check then falls back to the whole frame and the queue's preview.
pub async fn for_check(data_dir: &Path, job: i64, layer: i64, frame: &[u8]) -> Option<Views> {
    let gcode = jobs::gcode_path(data_dir, job);
    let frame = frame.to_vec();
    let _rendering = preview::RENDERING.lock().await;
    match tokio::task::spawn_blocking(move || views(&gcode, layer, &frame)).await {
        Ok(Ok(views)) => views,
        Ok(Err(err)) => {
            tracing::warn!(job, %err, "drawing the camera view failed");
            None
        }
        Err(err) => {
            tracing::warn!(job, %err, "drawing the camera view panicked");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Peg tops of the calibration print in the frame taken at layer 193, read by hand: the model
    /// must put them back within a few pixels.
    #[test]
    fn the_calibration_pegs_land_where_the_camera_saw_them() {
        let z_bed = 193.0 * 0.2;
        for ((x, y, h), (u, v)) in [
            ((38.0, 38.0, 10.0), (67.0, 213.0)),
            ((218.0, 38.0, 18.0), (231.0, 309.0)),
            ((128.0, 128.0, 26.0), (280.0, 190.0)),
            ((38.0, 218.0, 34.0), (295.0, 155.0)),
        ] {
            let [px, py, _] = project([x, y, h - z_bed]).unwrap();
            assert!(
                (px - u).hypot(py - v) < 4.0,
                "({x}, {y}): ({px}, {py}) vs ({u}, {v})"
            );
        }
    }

    #[test]
    fn a_real_frame_is_cropped_to_the_part() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let frame = std::fs::read(fixtures.join("cc2-camera-frame.jpg")).unwrap();
        let gcode = fixtures.join("orca-2.4.2-cc2-pla-cube.gcode");
        let halfway = views(&gcode, 50, &frame).unwrap().unwrap();
        for png in [halfway.frame, halfway.drawing] {
            let reader = png::Decoder::new(io::Cursor::new(png)).read_info().unwrap();
            assert_eq!(
                (reader.info().width, reader.info().height),
                (OUT as u32, OUT as u32)
            );
        }
        assert!(
            views(&gcode, 0, &frame).unwrap().is_none(),
            "nothing printed before layer 1"
        );
    }

    #[test]
    fn the_crop_holds_the_part_and_stays_in_the_frame() {
        let crop = crop_around([[600.0, 340.0, 1.0], [630.0, 350.0, 1.0]].into_iter()).unwrap();
        assert_eq!(crop.side, MIN_SIDE);
        assert_eq!((crop.x, crop.y), (640.0 - MIN_SIDE, 360.0 - MIN_SIDE));
        let big = crop_around([[0.0, 0.0, 1.0], [640.0, 360.0, 1.0]].into_iter()).unwrap();
        assert_eq!(big.side, 360.0);
        assert!(crop_around(std::iter::empty()).is_none());
    }

    #[test]
    fn a_cube_halfway_is_drawn_from_the_camera() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/orca-2.4.2-cc2-pla-cube.gcode");
        let mut lines = Vec::new();
        let colors = preview::walk(BufReader::new(File::open(&fixture).unwrap()), |line| {
            if line.layer <= 50 {
                lines.push(line.clone())
            }
        })
        .unwrap();
        assert!(
            lines.iter().all(|line| line.to[2] <= 10.0 + 1e-3),
            "50 layers of 0.2 mm"
        );
        let (crop, png) = draw(&lines, &colors).unwrap().unwrap();
        assert!(crop.side >= MIN_SIDE && crop.x >= 0.0 && crop.y >= 0.0);
        let mut reader = png::Decoder::new(io::Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (OUT as u32, OUT as u32));
        let orange = pixels
            .chunks(4)
            .filter(|p| p[0] > 150 && p[0] > p[2] + 60)
            .count();
        assert!(
            orange > OUT * OUT / 50,
            "the cube shows: {orange} orange pixels"
        );
        assert_eq!(&pixels[..3], &BED, "the corner is plate");
    }
}
