//! Turns a flat picture in space: what the web version asks of CSS 3D transforms.

use cpui::{Frame, Snapshot};

/// The distance from the eye to the window, in logical pixels.
const PERSPECTIVE: f32 = 1500.0;

/// A picture with premultiplied ARGB pixels, as cpui draws them off screen.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

impl From<&Snapshot> for Picture {
    fn from(shot: &Snapshot) -> Picture {
        Picture { width: shot.width as usize, height: shot.height as usize, pixels: shot.pixels.clone() }
    }
}

/// Where a picture is and how it is turned, around its middle. Angles are in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub turn_x: f32,
    pub turn_y: f32,
    pub roll: f32,
    pub zoom: f32,
    pub shift: (f32, f32),
    pub opacity: f32,
    /// Below 1 the picture darkens, as a card does when it turns away from the light.
    pub light: f32,
}

impl Pose {
    pub const FLAT: Pose =
        Pose { turn_x: 0.0, turn_y: 0.0, roll: 0.0, zoom: 1.0, shift: (0.0, 0.0), opacity: 1.0, light: 1.0 };
}

/// Keeps its pixels from one frame to the next.
#[derive(Default)]
pub struct Warp {
    rgba: Vec<u8>,
}

impl Warp {
    /// Draws `picture` in `pose` with its middle at `center` (logical pixels).
    pub fn draw(&mut self, frame: &mut Frame<'_>, picture: &Picture, center: (f32, f32), pose: Pose) {
        let scale = frame.scale();
        let bounds = frame.bounds();
        let limit = ((bounds.w * scale) as i32, (bounds.h * scale) as i32);
        let middle = ((center.0 + pose.shift.0) * scale, (center.1 + pose.shift.1) * scale);
        if pose == Pose::FLAT {
            self.copy(frame, picture, middle);
            return;
        }
        let Some(area) = self.render(picture, middle, pose, PERSPECTIVE * scale, limit) else { return };
        let at = (area.0 as f32 / scale, area.1 as f32 / scale);
        frame.pixels(at, area.2 as u32, area.3 as u32, &self.rgba, bounds);
    }

    /// A card at rest is only copied, pixel for pixel: it is what the sea redraws all day.
    fn copy(&mut self, frame: &mut Frame<'_>, picture: &Picture, (cx, cy): (f32, f32)) {
        self.rgba.clear();
        self.rgba.extend(picture.pixels.iter().flat_map(|&p| plain(p)));
        let scale = frame.scale();
        let x = (cx - picture.width as f32 / 2.0).round() / scale;
        let y = (cy - picture.height as f32 / 2.0).round() / scale;
        let bounds = frame.bounds();
        frame.pixels((x, y), picture.width as u32, picture.height as u32, &self.rgba, bounds);
    }

    /// Fills `self.rgba` and returns its place in physical pixels: left, top, width, height.
    fn render(
        &mut self,
        picture: &Picture,
        (cx, cy): (f32, f32),
        pose: Pose,
        eye: f32,
        limit: (i32, i32),
    ) -> Option<(i32, i32, usize, usize)> {
        let (w, h) = (picture.width as f32, picture.height as f32);
        let matrix = matrix(pose, eye);
        let mut corners = [(0.0, 0.0); 4];
        for (corner, (u, v)) in corners.iter_mut().zip([(-w, -h), (w, -h), (w, h), (-w, h)]) {
            let [x, y, d] = apply(&matrix, u / 2.0, v / 2.0);
            if d < 0.05 {
                return None;
            }
            *corner = (x / d + cx, y / d + cy);
        }
        let reach = |f: fn(f32, f32) -> f32, pick: fn(&(f32, f32)) -> f32| {
            corners.iter().map(pick).reduce(f).expect("four corners")
        };
        let x0 = (reach(f32::min, |c| c.0).floor() as i32 - 1).max(0);
        let y0 = (reach(f32::min, |c| c.1).floor() as i32 - 1).max(0);
        let x1 = (reach(f32::max, |c| c.0).ceil() as i32 + 1).min(limit.0);
        let y1 = (reach(f32::max, |c| c.1).ceil() as i32 + 1).min(limit.1);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let back = invert(&matrix)?;
        let (width, height) = ((x1 - x0) as usize, (y1 - y0) as usize);
        self.rgba.resize(width * height * 4, 0);

        let shade = (pose.light.clamp(0.0, 1.0) * 256.0) as u32;
        let fade = (pose.opacity.clamp(0.0, 1.0) * 256.0) as u32;
        let rows = |first: usize, rows: &mut [u8]| {
            for (i, row) in rows.chunks_exact_mut(width * 4).enumerate() {
                let y = (y0 as usize + first + i) as f32 + 0.5 - cy;
                let start = apply(&back, x0 as f32 + 0.5 - cx, y);
                let (mut u, mut v, mut d) = (start[0], start[1], start[2]);
                for out in row.chunks_exact_mut(4) {
                    let near = 1.0 / d;
                    let (x, y) = (u * near + w / 2.0 - 0.5, v * near + h / 2.0 - 0.5);
                    out.copy_from_slice(&picture.sample(x, y, shade, fade));
                    u += back[0][0];
                    v += back[1][0];
                    d += back[2][0];
                }
            }
        };
        // Worth sharing between two threads from about a quarter of a megapixel.
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        if cores > 1 && width * height > 250_000 {
            let half = height / 2;
            let (upper, lower) = self.rgba.split_at_mut(half * width * 4);
            std::thread::scope(|scope| {
                scope.spawn(|| rows(0, upper));
                rows(half, lower);
            });
        } else {
            rows(0, &mut self.rgba);
        }
        Some((x0, y0, width, height))
    }
}

/// A premultiplied pixel as RGBA with its alpha apart.
fn plain(p: u32) -> [u8; 4] {
    let [alpha, r, g, b] = p.to_be_bytes();
    if alpha == 255 || alpha == 0 {
        return [r, g, b, alpha];
    }
    let channel = |c: u8| (u32::from(c) * 255 / u32::from(alpha)).min(255) as u8;
    [channel(r), channel(g), channel(b), alpha]
}

impl Picture {
    /// The colour at (`x`, `y`) as plain RGBA; outside the picture is clear, which also smooths
    /// its edges.
    fn sample(&self, x: f32, y: f32, shade: u32, fade: u32) -> [u8; 4] {
        let (w, h) = (self.width as i32, self.height as i32);
        if !(x > -1.0 && y > -1.0 && x < w as f32 && y < h as f32) {
            return [0; 4];
        }
        let (x, y) = (((x + 1.0) * 256.0) as i32 - 256, ((y + 1.0) * 256.0) as i32 - 256);
        let (fx, fy) = ((x & 255) as u32, (y & 255) as u32);
        let (x, y) = (x >> 8, y >> 8);
        let [a, b, c, d] = if x >= 0 && y >= 0 && x + 1 < w && y + 1 < h {
            let at = y as usize * self.width + x as usize;
            let (upper, lower) = (&self.pixels[at..at + 2], &self.pixels[at + self.width..][..2]);
            [upper[0], upper[1], lower[0], lower[1]]
        } else {
            let pixel = |x: i32, y: i32| {
                let inside = x >= 0 && y >= 0 && x < w && y < h;
                if inside { self.pixels[y as usize * self.width + x as usize] } else { 0 }
            };
            [pixel(x, y), pixel(x + 1, y), pixel(x, y + 1), pixel(x + 1, y + 1)]
        };
        let p = mix(mix(a, b, fx), mix(c, d, fx), fy);
        let alpha = p >> 24;
        if alpha == 0 {
            return [0; 4];
        }
        let channel = |shift: u32| {
            let value = (p >> shift & 0xff) * shade >> 8;
            if alpha >= 254 { value as u8 } else { (value * 255 / alpha).min(255) as u8 }
        };
        let alpha = if alpha >= 254 { 255 } else { alpha };
        [channel(16), channel(8), channel(0), (alpha * fade >> 8).min(255) as u8]
    }
}

/// `p` turned into `q` by `t` of 256, two channels at a time, each in 16 bits.
pub fn mix(p: u32, q: u32, t: u32) -> u32 {
    let even = ((p & 0xff00ff) * (256 - t) + (q & 0xff00ff) * t) >> 8 & 0xff00ff;
    let odd = ((p >> 8 & 0xff00ff) * (256 - t) + (q >> 8 & 0xff00ff) * t) & 0xff00ff00;
    even | odd
}

type Matrix = [[f32; 3]; 3];

/// Takes a point of the picture to (x·d, y·d, d) in the window, all from the middle.
fn matrix(pose: Pose, eye: f32) -> Matrix {
    let (sx, cx) = pose.turn_x.to_radians().sin_cos();
    let (sy, cy) = pose.turn_y.to_radians().sin_cos();
    let (sr, cr) = pose.roll.to_radians().sin_cos();
    let zoom = pose.zoom;
    // Roll, then around the vertical axis, then around the horizontal one.
    let u = [cy * cr, sx * sy * cr + cx * sr, -cx * sy * cr + sx * sr];
    let v = [-cy * sr, -sx * sy * sr + cx * cr, cx * sy * sr + sx * cr];
    [
        [u[0] * zoom, v[0] * zoom, 0.0],
        [u[1] * zoom, v[1] * zoom, 0.0],
        [-u[2] * zoom / eye, -v[2] * zoom / eye, 1.0],
    ]
}

fn apply(m: &Matrix, x: f32, y: f32) -> [f32; 3] {
    m.map(|row| row[0] * x + row[1] * y + row[2])
}

/// `None` for a picture seen edge on.
fn invert(m: &Matrix) -> Option<Matrix> {
    let minor = |r0: usize, r1: usize, c0: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    let det = m[0][0] * minor(1, 2, 1, 2) - m[0][1] * minor(1, 2, 0, 2) + m[0][2] * minor(1, 2, 0, 1);
    if det.abs() < 1e-4 {
        return None;
    }
    let d = 1.0 / det;
    Some([
        [minor(1, 2, 1, 2) * d, -minor(0, 2, 1, 2) * d, minor(0, 1, 1, 2) * d],
        [-minor(1, 2, 0, 2) * d, minor(0, 2, 0, 2) * d, -minor(0, 1, 0, 2) * d],
        [minor(1, 2, 0, 1) * d, -minor(0, 2, 0, 1) * d, minor(0, 1, 0, 1) * d],
    ])
}

#[cfg(test)]
mod tests {
    use super::{Picture, Pose, Warp};

    fn picture() -> Picture {
        let pixels = (0..80 * 40).map(|i| 0xff000000 | (i % 80 * 3) << 16 | i / 80 * 5).collect();
        Picture { width: 80, height: 40, pixels }
    }

    fn render(pose: Pose) -> (Option<(i32, i32, usize, usize)>, Vec<u8>) {
        let mut warp = Warp::default();
        let area = warp.render(&picture(), (100.0, 100.0), pose, 1500.0, (200, 200));
        (area, warp.rgba)
    }

    #[test]
    fn a_flat_picture_comes_out_as_it_went_in() {
        let (area, rgba) = render(Pose::FLAT);
        let (x, y, width, _) = area.unwrap();
        let source = picture();
        for (u, v) in [(0, 0), (40, 20), (79, 39), (12, 33)] {
            let at = ((v + 80 - y as usize) * width + u + 60 - x as usize) * 4;
            let p = source.pixels[v * 80 + u];
            let expected = [(p >> 16) as u8, (p >> 8) as u8, p as u8, 255];
            assert_eq!(rgba[at..at + 4], expected, "at {u}, {v}");
        }
    }

    #[test]
    fn a_turned_picture_narrows_and_vanishes_edge_on() {
        let turned = |turn_y| render(Pose { turn_y, ..Pose::FLAT }).0;
        assert!(turned(60.0).unwrap().2 < 50);
        assert_eq!(turned(90.0), None);
        let far = Pose { shift: (5000.0, 0.0), ..Pose::FLAT };
        let mut warp = Warp::default();
        assert!(warp.render(&picture(), (5100.0, 100.0), far, 1500.0, (200, 200)).is_none());
    }
}
