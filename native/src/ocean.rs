//! The sea, behind the interface and on the cards, moving without a video: one photograph whose
//! pixels drift with a swell computed on a thread of its own.
//!
//! The thread makes a frame only once the last one was shown, so a covered or minimized window
//! costs nothing. It also times itself, and does less, then nothing, on a machine too weak for it.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpui::{Bitmap, Color, Frame, Rect, Waker};

use crate::look;
use crate::warp::{Picture, mix};

/// Where the sea sits behind the text: the photograph at 16 %, nearly grey, as in the web version.
const OPACITY: f32 = 0.16;

/// Frames a second, most first. The thread steps down when one takes over 40 % of its time, and
/// stops after the last. It tries again later: the computer may only have been busy for a moment.
const PACES: [u32; 2] = [24, 12];
/// Frames before judging: the first ones compete with the window opening.
const PATIENCE: u32 = 24;
/// How long before a first new try. Each failed one doubles it, up to the second.
const RETRY: [Duration; 2] = [Duration::from_secs(8), Duration::from_secs(128)];

/// The front of a card without its water: words and veil, to lay over the waves.
struct Card {
    id: u64,
    layer: Arc<Picture>,
    radius: f32,
}

struct Shot {
    number: u64,
    size: (usize, usize),
    rgba: Vec<u8>,
    card: Option<(u64, Arc<Picture>)>,
}

struct State {
    size: (usize, usize),
    card: Option<Arc<Card>>,
    moving: bool,
    stopped: bool,
    shot: Option<Arc<Shot>>,
    shown: u64,
    /// Where in [`PACES`] the thread is.
    pace: usize,
    /// The time a frame takes, averaged.
    cost: Duration,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("the sea thread does not panic")
    }
}

pub struct Ocean {
    shared: Arc<Shared>,
    water: Water,
    started: Instant,
    /// The sea under the light of a result.
    lit: Vec<u8>,
    thread: Option<JoinHandle<()>>,
}

impl Ocean {
    pub fn new(photograph: &Bitmap, waker: Waker) -> Ocean {
        let state = State {
            size: (0, 0),
            card: None,
            moving: true,
            stopped: false,
            shot: None,
            shown: 0,
            pace: 0,
            cost: Duration::ZERO,
        };
        let shared = Arc::new(Shared { state: Mutex::new(state), changed: Condvar::new() });
        let (water, started) = (Water(photograph.clone()), Instant::now());
        let thread = std::thread::Builder::new().name("ocean".into()).spawn({
            let (shared, water) = (shared.clone(), Water(photograph.clone()));
            move || run(&shared, &water, started, &waker)
        });
        // Without a thread the window keeps its plain dark background.
        Ocean { shared, water, started, lit: Vec::new(), thread: thread.ok() }
    }

    pub fn set_moving(&self, moving: bool) {
        let mut state = self.shared.state();
        if state.moving != moving {
            (state.moving, state.pace) = (moving, 0);
            self.shared.changed.notify_one();
        }
    }

    /// The words of the card whose front is in view, or nothing while no front is.
    pub fn set_card(&self, card: Option<(u64, &Arc<Picture>, f32)>) {
        let mut state = self.shared.state();
        if state.card.as_ref().map(|c| c.id) != card.map(|c| c.0) {
            state.card = card.map(|(id, layer, radius)| Arc::new(Card { id, layer: layer.clone(), radius }));
        }
    }

    /// `layer` over the water as it is now: what to show until the thread has caught up.
    pub fn compose(&self, layer: &Picture, radius: f32) -> Picture {
        let time = self.started.elapsed().as_secs_f32();
        let mut out = Vec::new();
        compose(&self.water, layer, radius, time, &mut Vec::new(), &mut out);
        Picture { width: layer.width, height: layer.height, pixels: out }
    }

    /// Changes with every new frame.
    pub fn revision(&self) -> u64 {
        self.shared.state().shot.as_ref().map_or(0, |shot| shot.number)
    }

    /// The moving front of card `id`, once there is one.
    pub fn card(&self, id: u64) -> Option<Arc<Picture>> {
        let state = self.shared.state();
        let (made_for, picture) = state.shot.as_ref()?.card.as_ref()?;
        (*made_for == id).then(|| picture.clone())
    }

    /// The time one frame takes the thread, and how many times it had to slow down.
    pub fn cost(&self) -> (Duration, usize) {
        let state = self.shared.state();
        (state.cost, state.pace)
    }

    /// Draws the sea. `light` pours a colour over it, strongest at the bottom.
    pub fn paint(&mut self, frame: &mut Frame<'_>, area: Rect, light: Option<(Color, f32)>) {
        let scale = frame.scale();
        let size = ((area.w * scale).round() as usize, (area.h * scale).round() as usize);
        let shot = {
            let mut state = self.shared.state();
            let number = state.shot.as_ref().map_or(0, |shot| shot.number);
            if state.size != size || state.shown != number {
                (state.size, state.shown) = (size, number);
                self.shared.changed.notify_one();
            }
            state.shot.clone()
        };
        let Some(shot) = shot else {
            frame.rect(area, look::VOID);
            return;
        };
        let (w, h) = shot.size;
        let rgba = match light {
            Some((color, strength)) => {
                pour(&shot, color, strength, &mut self.lit);
                &self.lit
            }
            None => {
                self.lit = Vec::new();
                &shot.rgba
            }
        };
        if shot.size == size {
            frame.pixels((area.x, area.y), w as u32, h as u32, rgba, area);
        } else {
            frame.pixels_scaled(area, w as u32, h as u32, rgba, area);
        }
    }
}

/// The colour of a result over the sea. It only changes from one row to the next, which makes it
/// far cheaper than a gradient drawn over the window.
fn pour(shot: &Shot, color: Color, strength: f32, out: &mut Vec<u8>) {
    let (width, height) = shot.size;
    out.resize(shot.rgba.len(), 255);
    let tint = [color.b, color.g, color.r].map(|c| (c * 255.0) as u32);
    let tint = 0xff00_0000 | tint[0] << 16 | tint[1] << 8 | tint[2];
    let rows = out.chunks_exact_mut(width * 4).zip(shot.rgba.chunks_exact(width * 4));
    for (y, (row, sea)) in rows.enumerate() {
        let up = 1.0 - (y as f32 + 0.5) / height as f32;
        let share = if up < 0.6 { 0.34 - up / 0.6 * 0.27 } else { (1.0 - up) / 0.4 * 0.07 };
        let share = (share * strength * 256.0) as u32;
        for (pixel, sea) in row.chunks_exact_mut(4).zip(sea.chunks_exact(4)) {
            let sea = u32::from_le_bytes([sea[0], sea[1], sea[2], 255]);
            pixel.copy_from_slice(&mix(sea, tint, share).to_le_bytes());
        }
    }
}

impl Drop for Ocean {
    fn drop(&mut self) {
        self.shared.state().stopped = true;
        self.shared.changed.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Decides how many frames a second this computer can take.
struct Judge {
    frames: u32,
    slowed: Instant,
    retry: Duration,
}

impl Judge {
    fn new(now: Instant) -> Judge {
        Judge { frames: 0, slowed: now, retry: RETRY[0] / 2 }
    }

    /// Takes one more frame into account. Returns the pace to go on at.
    fn frame(&mut self, pace: usize, cost: Duration, now: Instant) -> usize {
        self.frames += 1;
        let interval = Duration::from_secs(1) / PACES[pace.min(PACES.len() - 1)];
        if self.frames <= PATIENCE || cost <= interval * 2 / 5 || pace >= PACES.len() {
            return pace;
        }
        (self.frames, self.slowed, self.retry) = (0, now, (self.retry * 2).min(RETRY[1]));
        pace + 1
    }

    /// How long until a faster pace is worth a try, at `pace`.
    fn rest(&self, pace: usize, now: Instant) -> Option<Duration> {
        (pace > 0).then(|| self.retry.saturating_sub(now.saturating_duration_since(self.slowed)))
    }

    fn faster(&mut self, pace: usize, now: Instant) -> usize {
        (self.frames, self.slowed) = (0, now);
        pace - 1
    }
}

fn run(shared: &Shared, water: &Water, started: Instant, waker: &Waker) {
    let grey = Grey::of(water);
    let (mut small, mut small_card) = (Vec::new(), Vec::new());
    let (mut number, mut drawn, mut judge) = (0, (0, 0), Judge::new(Instant::now()));
    let mut spare: Option<Arc<Shot>> = None;
    loop {
        let (size, card, pace) = {
            let mut state = shared.state();
            loop {
                if state.stopped {
                    return;
                }
                let now = Instant::now();
                let rest = judge.rest(state.pace, now).filter(|_| state.moving);
                if rest.is_some_and(|rest| rest.is_zero()) {
                    state.pace = judge.faster(state.pace, now);
                }
                let moving = state.moving && state.pace < PACES.len();
                let next = moving && state.shown == number;
                if state.size.0 > 0 && state.size.1 > 0 && (next || state.size != drawn) {
                    // A still sea needs no card: the window made that one itself.
                    break (state.size, state.card.clone().filter(|_| moving), state.pace);
                }
                state = match rest.filter(|_| !moving) {
                    Some(rest) => shared.changed.wait_timeout(state, rest).expect("ocean state").0,
                    None => shared.changed.wait(state).expect("ocean state"),
                };
            }
        };
        let begun = Instant::now();
        let time = started.elapsed().as_secs_f32();
        // The buffers of the frame before last are free again once the window let go of them.
        let old = spare.take().and_then(Arc::into_inner);
        let (mut rgba, old_card) = old.map_or((Vec::new(), None), |shot| (shot.rgba, shot.card));
        grey.draw(size, time, &mut small, &mut rgba);
        let card = card.map(|card| {
            let old = old_card.and_then(|(_, picture)| Arc::into_inner(picture));
            let mut pixels = old.map_or_else(Vec::new, |picture| picture.pixels);
            let layer = &card.layer;
            compose(water, layer, card.radius, time, &mut small_card, &mut pixels);
            (card.id, Arc::new(Picture { width: layer.width, height: layer.height, pixels }))
        });
        number += 1;
        drawn = size;
        let (spent, interval) = (begun.elapsed(), Duration::from_secs(1) / PACES[pace.min(PACES.len() - 1)]);
        {
            let mut state = shared.state();
            state.cost = if judge.frames < 2 { spent } else { (state.cost * 7 + spent) / 8 };
            state.pace = judge.frame(state.pace, state.cost, Instant::now());
            spare = state.shot.replace(Arc::new(Shot { number, size, rgba, card }));
        }
        waker.wake();
        std::thread::sleep(interval.saturating_sub(spent));
    }
}

// ------------------------------------------------------------------------------------ Swell --

/// How far the water travels before it starts over, as a share of the picture's width. Two layers
/// half a cycle apart fade into each other, so the restart never shows.
///
/// Together they make the water near the viewer go as fast as in the video this replaces, about
/// 30 pixels a second over a picture 1920 wide.
const DRIFT: f32 = 0.056;
const CYCLE_SECONDS: f32 = 4.5;
/// How much faster than in their formulas the waves go.
const WAVES: f32 = 2.2;

/// Where each pixel of a `size` picture takes its water from, at one moment.
struct Swell {
    /// For each column, its place in the photograph and how much it lifts.
    columns: Vec<(f32, f32)>,
    drift: [f32; 2],
    /// The share of the first layer, of 256.
    weight: u32,
    top: f32,
    cover: f32,
    height: f32,
    /// Pixels of the photograph for each one the waves are described in.
    unit: f32,
    time: f32,
    limit: (f32, f32),
}

impl Swell {
    fn new(photograph: (usize, usize), size: (usize, usize), time: f32) -> Swell {
        let (pw, ph) = (photograph.0 as f32, photograph.1 as f32);
        let (w, h) = (size.0 as f32, size.1 as f32);
        // Covers the picture, a little enlarged so that the swell never reaches past the edges.
        let cover = (pw / w).min(ph / h) / 1.07;
        let (left, unit) = ((pw - w * cover) / 2.0, pw / 960.0);
        let first = (time / CYCLE_SECONDS).fract();
        let time = time * WAVES;
        let drift = [first, (first + 0.5).fract()].map(|p| (p - 0.5) * DRIFT * pw);
        let columns = (0..size.0).map(|x| {
            let x = x as f32 / w;
            let lift = (x * 9.0 + time * 0.5).sin() * 1.6 + (x * 23.0 - time * 0.8).sin() * 0.7;
            (left + x * w * cover + (x * 14.0 + time * 0.35).sin() * 1.2 * unit, lift * unit)
        });
        Swell {
            columns: columns.collect(),
            drift,
            weight: ((1.0 - (2.0 * first - 1.0).abs()) * 256.0) as u32,
            top: (ph - h * cover) / 2.0,
            cover,
            height: h,
            unit,
            time,
            limit: (pw - 2.0, ph - 2.0),
        }
    }

    /// Fills row `y` through `pick`, which gets two places in the photograph and the share of the
    /// first.
    fn row<T>(&self, y: usize, row: &mut [T], pick: impl Fn([(f32, f32); 2], u32) -> T) {
        let far = y as f32 / self.height;
        // Waves near the viewer, at the bottom, travel further.
        let near = 0.75 + far * 0.5;
        let roll = (far * 17.0 - self.time * 0.6).sin() * 1.1 * near * self.unit;
        let line = self.top + y as f32 * self.cover + roll;
        let sway = (far * 11.0 + self.time * 0.45).sin() * 1.8 * near * self.unit;
        for (pixel, (x, lift)) in row.iter_mut().zip(&self.columns) {
            let y = (line + lift * near).clamp(0.0, self.limit.1);
            let at = self.drift.map(|d| ((x + sway + d * near).clamp(0.0, self.limit.0), y));
            *pixel = pick(at, self.weight);
        }
    }
}

// ------------------------------------------------------------------------------------- Card --

/// The photograph in colour.
struct Water(Bitmap);

impl Water {
    fn size(&self) -> (usize, usize) {
        let (w, h) = self.0.size();
        (w as usize, h as usize)
    }

    /// The colour at (`x`, `y`), which lies inside the picture, between its neighbours.
    fn at(&self, (x, y): (f32, f32)) -> u32 {
        let (x, y) = ((x * 256.0) as usize, (y * 256.0) as usize);
        let stride = self.0.size().0 as usize * 4;
        let start = (y >> 8) * stride + (x >> 8) * 4;
        let rgba = self.0.rgba();
        let pair = |start: usize| {
            let p = &rgba[start..start + 8];
            let color = |p: &[u8]| u32::from_be_bytes([255, p[0], p[1], p[2]]);
            mix(color(&p[..4]), color(&p[4..]), (x & 255) as u32)
        };
        mix(pair(start), pair(start + stride), (y & 255) as u32)
    }
}

/// Lays `layer` over the waves, into `out`. The waves are computed for one pixel in four and
/// doubled: side by side with all of them, the eye finds no difference.
fn compose(water: &Water, layer: &Picture, radius: f32, time: f32, small: &mut Vec<u32>, out: &mut Vec<u32>) {
    let (width, height) = (layer.width, layer.height);
    out.resize(width * height, 0);
    let pick = |at: [(f32, f32); 2], weight| mix(water.at(at[1]), water.at(at[0]), weight);
    let over = |sea: u32, words: u32| {
        let alpha = words >> 24;
        words.wrapping_add(mix(sea, 0, alpha + (alpha >> 7)) & 0xffffff) | 0xff00_0000
    };
    let (stride, rows) = (width / 2 + 2, height / 2 + 2);
    small.resize(stride * rows, 0);
    let swell = Swell::new(water.size(), (stride, rows), time);
    for (y, row) in small.chunks_exact_mut(stride).enumerate() {
        swell.row(y, row, pick);
    }
    for (y, row) in out.chunks_exact_mut(width).enumerate() {
        let upper = &small[y / 2 * stride..][..stride];
        let lower = &small[(y / 2 + y % 2) * stride..][..stride];
        for (x, (pixel, words)) in row.iter_mut().zip(&layer.pixels[y * width..]).enumerate() {
            let (near, next) = (x / 2, x / 2 + x % 2);
            let sea = mix(mix(upper[near], upper[next], 128), mix(lower[near], lower[next], 128), 128);
            *pixel = over(sea, *words);
        }
    }
    round(out, (width, height), radius);
}

/// Rounds the corners of a picture by clearing what lies outside them.
pub fn round(pixels: &mut [u32], (w, h): (usize, usize), radius: f32) {
    let reach = (radius.ceil() as usize).min(w / 2).min(h / 2);
    for y in 0..reach {
        for x in 0..reach {
            let (dx, dy) = (radius - x as f32 - 0.5, radius - y as f32 - 0.5);
            let cleared = 256 - ((radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0) * 256.0) as u32;
            if cleared > 0 {
                for at in [y * w + x, y * w + w - 1 - x, (h - 1 - y) * w + x, (h - 1 - y) * w + w - 1 - x] {
                    pixels[at] = mix(pixels[at], 0, cleared);
                }
            }
        }
    }
}

// ------------------------------------------------------------------------------- Background --

/// The photograph in grey and half its size: behind the interface it is too dark for the
/// difference to show.
struct Grey {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Grey {
    fn of(water: &Water) -> Grey {
        let (width, rgba) = (water.size().0, water.0.rgba());
        let (w, h) = (width / 2, water.size().1 / 2);
        let luma = |x: usize, y: usize| {
            let p = &rgba[(y * width + x) * 4..];
            (u32::from(p[0]) * 54 + u32::from(p[1]) * 183 + u32::from(p[2]) * 19) / 256
        };
        let mut pixels = Vec::with_capacity(w * h);
        for y in (0..h * 2).step_by(2) {
            for x in (0..w * 2).step_by(2) {
                let sum = luma(x, y) + luma(x + 1, y) + luma(x, y + 1) + luma(x + 1, y + 1);
                pixels.push((sum / 4) as u8);
            }
        }
        Grey { width: w, height: h, pixels }
    }

    /// The pixel at (`x`, `y`), which lies inside the picture, between its neighbours.
    fn at(&self, (x, y): (f32, f32)) -> u32 {
        let (x, y) = ((x * 256.0) as usize, (y * 256.0) as usize);
        let (fx, fy) = ((x & 255) as u32, (y & 255) as u32);
        let at = (y >> 8) * self.width + (x >> 8);
        let (upper, lower) = (&self.pixels[at..at + 2], &self.pixels[at + self.width..][..2]);
        let across = |p: &[u8]| u32::from(p[0]) * (256 - fx) + u32::from(p[1]) * fx;
        (across(upper) * (256 - fy) + across(lower) * fy) >> 16
    }

    /// The sea behind the interface: computed at half the window's size, then doubled.
    fn draw(&self, (width, height): (usize, usize), time: f32, small: &mut Vec<u8>, rgba: &mut Vec<u8>) {
        // One more column and row to interpolate toward.
        let (w, h) = (width / 2 + 2, height / 2 + 2);
        small.resize(w * h, 0);
        let swell = Swell::new((self.width, self.height), (w, h), time);
        for (y, row) in small.chunks_exact_mut(w).enumerate() {
            swell.row(y, row, |[a, b], weight| {
                ((self.at(a) * weight + self.at(b) * (256 - weight)) >> 8) as u8
            });
        }
        let table = tint();
        rgba.resize(width * height * 4, 255);
        for (y, row) in rgba.chunks_exact_mut(width * 4).enumerate() {
            let upper = &small[y / 2 * w..][..w];
            let lower = &small[(y / 2 + y % 2) * w..][..w];
            for (x, pair) in row.chunks_mut(8).enumerate() {
                let here = (u32::from(upper[x]) + u32::from(lower[x])) / 2;
                let next = (u32::from(upper[x + 1]) + u32::from(lower[x + 1])) / 2;
                pair[..4].copy_from_slice(&table[here as usize]);
                if let Some(second) = pair.get_mut(4..8) {
                    second.copy_from_slice(&table[((here + next) / 2) as usize]);
                }
            }
        }
    }
}

/// The colour of each level of grey: contrast 1.08 and brightness 0.72, then 16 % over the
/// near-black of the app.
fn tint() -> [[u8; 4]; 256] {
    let Color { r, g, b, .. } = look::VOID;
    std::array::from_fn(|level| {
        let light = ((level as f32 / 255.0 - 0.5) * 1.08 + 0.5).clamp(0.0, 1.0) * 0.72;
        let over =
            |void: f32, tint: f32| ((void * (1.0 - OPACITY) + light * tint * OPACITY) * 255.0).round() as u8;
        [over(r, 0.97), over(g, 1.0), over(b, 1.03), 255]
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use cpui::Bitmap;

    use super::{Grey, Judge, PACES, PATIENCE, RETRY, Water, compose};
    use crate::warp::Picture;

    fn water() -> Water {
        let rgba: Vec<u8> = (0..192 * 108).flat_map(|i| [(i * 7 % 251) as u8, 90, 140, 255]).collect();
        Water(Bitmap::from_rgba(192, 108, rgba).unwrap())
    }

    /// A computer that was busy for a moment gets its full sea back. A weak one is asked less and
    /// less often.
    #[test]
    fn slows_down_and_picks_up_again() {
        let (slow, quick) = (Duration::from_millis(60), Duration::from_millis(3));
        let mut now = Instant::now();
        let mut judge = Judge::new(now);
        let run = |judge: &mut Judge, mut pace: usize, cost: Duration, now: Instant| {
            for _ in 0..=PATIENCE {
                pace = judge.frame(pace, cost, now);
            }
            pace
        };
        let mut pace = run(&mut judge, 0, slow, now);
        pace = run(&mut judge, pace, slow, now);
        assert_eq!((pace, judge.rest(0, now)), (PACES.len(), None), "stopped");
        for _ in 0..PACES.len() {
            now += judge.rest(pace, now).expect("a new try is due");
            pace = judge.faster(pace, now);
            pace = run(&mut judge, pace, quick, now);
        }
        assert_eq!(pace, 0);
        for _ in 0..10 {
            pace = run(&mut judge, 0, slow, now);
        }
        assert_eq!(judge.rest(pace, now), Some(RETRY[1]));
    }

    #[test]
    fn fills_any_window_and_moves() {
        let grey = Grey::of(&water());
        let mut small = Vec::new();
        for size in [(1, 1), (101, 57), (640, 360), (300, 900)] {
            let (mut first, mut later) = (Vec::new(), Vec::new());
            grey.draw(size, 0.0, &mut small, &mut first);
            grey.draw(size, 1.5, &mut small, &mut later);
            assert_eq!(first.len(), size.0 * size.1 * 4);
            assert!(first.chunks_exact(4).all(|p| p[3] == 255));
            assert!(size.0 < 100 || first != later, "{size:?} stands still");
        }
    }

    #[test]
    fn waves_move_under_the_words_and_not_over_them() {
        let (width, height) = (121, 67);
        let mut layer = Picture { width, height, pixels: vec![0; width * height] };
        let word = 30 * width + 60;
        layer.pixels[word] = 0xffff_eedd;
        let draw = |time| {
            let mut out = Vec::new();
            compose(&water(), &layer, 8.0, time, &mut Vec::new(), &mut out);
            out
        };
        let (first, later) = (draw(0.0), draw(1.5));
        assert_ne!(first, later, "the water moves");
        assert_eq!((first[word], later[word]), (0xffff_eedd, 0xffff_eedd), "the words do not");
        assert_eq!(first[0], 0, "the corners are cut");
        assert_eq!(first[word + 1] >> 24, 255, "and the rest is whole");
    }
}
