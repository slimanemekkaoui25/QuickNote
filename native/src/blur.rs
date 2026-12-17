//! What is out of focus for a moment: all but the button held under the finger, which comes nearer,
//! and a page as it arrives.

use std::cell::Cell;
use std::time::{Duration, Instant};

use cpui::{App, Color, Context, Frame, Id, Offscreen, Rect, Response, Sizing, Theme, Ui};

/// How far the edges of a thing spread, in logical pixels: on a page that arrives, and around a
/// button held.
const PAGE: f32 = 9.0;
const HELD: f32 = 7.0;
/// How much darker it is around a button held.
const DIM: f32 = 0.3;
/// How much a page grows as it arrives, and a button under the finger: a share of it, and no more
/// than so many pixels of its width.
const GROWTH: f32 = 0.03;
const LIFT: (f32, f32) = (0.08, 10.0);
/// How long a page takes to come into focus.
const ARRIVE: f32 = 0.34;
/// How long a button takes to come nearer, all around it to blur, and what a short click does of it.
const RISE: f32 = 0.1;
const HOLD: f32 = 0.35;
const SHORT: f32 = 0.12;
/// Once let go, how long all around comes back into focus, and the button springs back.
const CLEAR: f32 = 0.28;
const RELEASE: f32 = 0.45;

thread_local! {
    /// The button pressed in this frame. Buttons are drawn everywhere, the blur over them all.
    static PRESSED: Cell<Option<(Id, Rect)>> = const { Cell::new(None) };
    /// The one that came nearer, and where it is in this frame, if it still is.
    static FOLLOWED: Cell<Option<Id>> = const { Cell::new(None) };
    static THERE: Cell<Option<Rect>> = const { Cell::new(None) };
}

/// To be told of every button, once it is declared.
pub fn felt(button: &Response) {
    if button.pressed() || button.clicked() {
        PRESSED.set(Some((button.id(), button.rect())));
    }
    if FOLLOWED.get() == Some(button.id()) {
        THERE.set(Some(button.rect()));
    }
}

#[derive(Clone, Copy)]
struct Press {
    id: Id,
    /// Where the button is, as long as it is.
    button: Option<Rect>,
    since: Instant,
    /// The last time it was seen pressed, and whether it still is.
    held: Instant,
    down: bool,
    /// Where what stays from one page to the next ends, once the button led elsewhere.
    within: Option<f32>,
}

impl Press {
    /// How blurred it is around the button, from 0 to 1, and how near the button came: a little
    /// below 0 as it springs back. Nothing once it is over.
    fn depth(&self, now: Instant) -> Option<(f32, f32)> {
        let seconds = |until: Instant| until.saturating_duration_since(self.since).as_secs_f32();
        let held = seconds(now).min(seconds(self.held).max(SHORT));
        let back = seconds(now) - held;
        let blurred = smooth(held / HOLD) * (1.0 - back / CLEAR).max(0.0).powi(2);
        let near = 1.0 - (1.0 - (held / RISE).min(1.0)).powi(2);
        (back < RELEASE).then(|| (blurred, near * (-11.0 * back).exp() * (17.0 * back).cos()))
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where [`smooth`] gives that.
fn smoothed(value: f32) -> f32 {
    0.5 - ((1.0 - 2.0 * value.clamp(0.0, 1.0)).asin() / 3.0).sin()
}

/// What is drawn again out of focus, and how.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lens {
    rect: Rect,
    look: Look,
    /// The button that stays in focus, and its size.
    lifted: Option<(Rect, f32)>,
    /// The page that leaves, if it was kept.
    former: Option<Look>,
}

/// How far the edges spread, how much of it shows, its size, how much of the sea is blurred with it
/// or whether it is one with it, and how dark it is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    spread: f32,
    shown: f32,
    zoom: f32,
    sea: f32,
    whole: bool,
    dim: f32,
}

/// The areas that [`Blur::paint`] draws: the page, then around the button.
pub const GLASS: [u32; 2] = [u32::MAX - 1, u32::MAX - 2];

pub struct Blur<K> {
    /// The page on screen, since when it arrives and from where, and how blurred the former was.
    page: Option<K>,
    arrived: Option<(Instant, f32, f32)>,
    press: Option<Press>,
    /// The page is to be kept the next time it is drawn: a button went down, that may lead to
    /// another.
    keeps: bool,
    lenses: [Option<Lens>; 2],
    made: u64,
    eye: Eye,
}

impl<K> Default for Blur<K> {
    fn default() -> Blur<K> {
        let eye = Eye::default();
        Blur { page: None, arrived: None, press: None, keeps: false, lenses: [None; 2], made: 0, eye }
    }
}

impl<K: PartialEq> Blur<K> {
    /// Declares what is out of focus, after everything else. `page` names what was just declared,
    /// and what stays from one page to the next ends at `edge`.
    pub fn show(&mut self, ui: &mut Ui<'_>, page: K, edge: f32) {
        let (pressed, there, now) = (PRESSED.take(), THERE.take(), Instant::now());
        FOLLOWED.set(None);
        if ui.theme().motion <= 0.0 {
            (self.page, self.arrived, self.press) = (Some(page), None, None);
            (self.keeps, self.lenses) = (false, [None; 2]);
            return;
        }
        if self.page.as_ref() != Some(&page) {
            // The first one has nothing to follow.
            let follows = self.page.replace(page).is_some();
            let depth = self.press.and_then(|press| press.depth(now)).map_or(0.0, |(blurred, _)| blurred);
            self.arrived = follows.then_some((now, edge, depth));
            self.press = self.press.filter(|_| edge > 0.0);
            if let Some(press) = &mut self.press {
                press.within = Some(edge);
            }
            self.keeps = false;
        }
        if let Some(press) = &mut self.press {
            // Another one may have taken its place, as the answers do once the card is turned.
            let same = |rect: &Rect| press.button.is_some_and(|was| (was.w, was.h) == (rect.w, rect.h));
            let kept = |rect: &Rect| press.within.is_none_or(|edge| rect.right() <= edge);
            press.button = there.filter(|rect| same(rect) && kept(rect));
        }
        match (pressed, &mut self.press) {
            (Some((id, _)), Some(press)) if press.id == id && press.down => press.held = now,
            (Some((id, rect)), press) => {
                // It goes on from where the last one left it.
                let depth = press.and_then(|press| press.depth(now)).map_or(0.0, |(blurred, _)| blurred);
                let since = now - Duration::from_secs_f32(HOLD * smoothed(depth));
                let button = Some(rect);
                *press = Some(Press { id, button, since, held: now, down: true, within: None });
                self.keeps = self.arrived.is_none();
            }
            (None, Some(press)) => press.down = false,
            _ => {}
        }
        let (width, height) = ui.window_size();
        let window = Rect::new(0.0, 0.0, width, height);
        self.lenses = [self.arriving(now, window), self.holding(now, window)];
        if self.lenses[0].is_none() {
            self.arrived = None;
        }
        if self.lenses[1].is_none() {
            self.press = None;
        }
        if self.keeps {
            // Not before the page is kept as it is.
            self.lenses[1] = None;
        }
        FOLLOWED.set(self.press.map(|press| press.id));
        for (at, tag) in GLASS.into_iter().enumerate() {
            // All of the window has to be drawn again to be kept.
            let whole = (at == 0 && self.keeps).then_some(window);
            let Some(rect) = whole.or(self.lenses[at].map(|lens| lens.rect)) else { continue };
            self.made += 1;
            ui.column().absolute().left(rect.x).top(rect.y).w(rect.w).h(rect.h).children(|ui| {
                let area = ui.custom_area(tag, Sizing::FILL, Sizing::FILL).revision(self.made);
                area.pointer_events_none();
            });
            ui.request_repaint();
        }
    }

    /// The page on screen until now.
    pub fn page(&self) -> Option<&K> {
        self.page.as_ref()
    }

    fn arriving(&self, now: Instant, window: Rect) -> Option<Lens> {
        let (since, edge, depth) = self.arrived?;
        let left = 1.0 - now.saturating_duration_since(since).as_secs_f32() / ARRIVE;
        let gone = 1.0 - left;
        let look = Look {
            spread: PAGE * left.powi(2),
            shown: 1.0 - left.powi(3),
            zoom: 1.0 - GROWTH * left.powi(3),
            sea: depth * left.powi(2),
            whole: false,
            dim: DIM * depth * left.powi(2),
        };
        let former = Look {
            spread: (PAGE * (2.5 * gone).min(1.0)).max(HELD * depth),
            shown: (1.0 - 2.2 * gone).max(0.0).powi(2),
            zoom: 1.0 + GROWTH * gone,
            ..look
        };
        let rect = Rect { x: edge, w: window.w - edge, ..window };
        let former = (former.shown > 0.0).then_some(former);
        (left > 0.0).then_some(Lens { rect, look, lifted: None, former })
    }

    fn holding(&self, now: Instant, window: Rect) -> Option<Lens> {
        let press = self.press?;
        let (blurred, near) = press.depth(now)?;
        let lifted = press.button.map(|rect| (rect, 1.0 + LIFT.0.min(LIFT.1 / rect.w.max(1.0)) * near));
        let (spread, dim) = (HELD * blurred, DIM * blurred);
        let look = Look { spread, shown: 1.0, zoom: 1.0, sea: 0.0, whole: true, dim };
        let rect = Rect { w: press.within.unwrap_or(window.w), ..window };
        Some(Lens { rect, look, lifted, former: None })
    }

    /// Keeps what is behind the page, as soon as it is drawn. Around a button, it is blurred with all
    /// the rest.
    pub fn behind(&mut self, frame: &mut Frame<'_>) {
        let whole = self.keeps.then(|| frame.bounds());
        if let Some(rect) = whole.or(self.lenses[0].map(|lens| lens.rect)) {
            self.eye.see(frame, rect);
            std::mem::swap(&mut self.eye.seen, &mut self.eye.behind);
        }
    }

    /// Draws again, out of focus, all that came over it since.
    pub fn paint(&mut self, tag: u32, frame: &mut Frame<'_>) {
        let at = (GLASS[0] - tag) as usize;
        if at == 0 && std::mem::take(&mut self.keeps) {
            self.eye.see(frame, frame.bounds());
            self.eye.keep(Area::new(frame.bounds(), frame.scale()));
        } else if let Some(lens) = self.lenses[at] {
            self.eye.see(frame, lens.rect);
            self.eye.paint(frame, lens);
        }
    }
}

/// What a dot of an area differs by from what is behind it, channel by channel.
type Dot = [f32; 3];

/// Reads what is on screen, which a frame only gives back to another one.
#[derive(Default)]
struct Eye {
    target: Option<(Offscreen, (f32, f32), f32)>,
    seen: Vec<u32>,
    behind: Vec<u32>,
    /// What is behind a button, as nothing is taken apart there.
    nothing: Vec<u32>,
    /// What came over the sea, in a smaller picture, and where each step of the blur is written.
    over: Plane,
    other: Plane,
    /// The whole window before a button led elsewhere, [`FAR`] times smaller.
    former: Plane,
    leaving: Plane,
    /// The button in focus, as it was.
    lifted: Vec<u32>,
    rgba: Vec<u8>,
}

/// How many times smaller the picture of a page is. Out of focus nobody sees it, and nearly in focus
/// it is mixed with the page as it is.
const FAR: usize = 4;

#[derive(Default, Clone)]
struct Plane {
    dots: Vec<Dot>,
    w: usize,
    h: usize,
}

impl Plane {
    fn size(&mut self, w: usize, h: usize) {
        (self.w, self.h) = (w, h);
        self.dots.resize(w * h, [0.0; 3]);
    }

    /// Its line at that height, between two of its own.
    fn line(&self, y: f32, into: &mut Vec<Dot>) {
        let (above, below, part) = between(y, self.h);
        let line = |y: usize| &self.dots[y * self.w..(y + 1) * self.w];
        into.clear();
        into.extend(line(above).iter().zip(line(below)).map(|(a, b)| mix(*a, *b, part)));
    }

    /// Spreads each dot that far around it. Three boxes one after the other are nearly a lens.
    fn blur(&mut self, spread: f32, other: &mut Plane) {
        if spread < 0.05 {
            return;
        }
        let reach = ((4.0 * spread.powi(2) + 1.0).sqrt() - 1.0) / 2.0;
        other.size(self.h, self.w);
        for _ in 0..3 {
            boxed(&self.dots, &mut other.dots, (self.w, self.h), reach);
            boxed(&other.dots, &mut self.dots, (self.h, self.w), reach);
        }
    }

    /// What came over `behind`, `step` times smaller: so much of it, and of what is behind.
    fn over(&mut self, (behind, whole): (&[u32], &[u32]), w: usize, step: usize, part: (f32, f32)) {
        let h = whole.len() / w;
        self.size(w.div_ceil(step), h.div_ceil(step));
        shared(&mut self.dots, self.w, |y, row| {
            let lines = y * step..((y + 1) * step).min(h);
            for (x, dot) in row.iter_mut().enumerate() {
                let (from, to) = (x * step, ((x + 1) * step).min(w));
                let (mut sum, mut sea) = ([0; 3], [0; 3]);
                for line in lines.clone() {
                    let at = line * w + from..line * w + to;
                    for (a, b) in behind[at.clone()].iter().zip(&whole[at]) {
                        let over = apart(*a, *b);
                        (0..3).for_each(|c| sum[c] += over[c]);
                        if part.1 > 0.0 {
                            let behind = channels(*a);
                            (0..3).for_each(|c| sea[c] += behind[c]);
                        }
                    }
                }
                let count = (lines.len() * (to - from)) as f32;
                *dot = [0, 1, 2].map(|c| (sum[c] as f32 * part.0 + sea[c] as f32 * part.1) / count);
            }
        });
    }
}

/// An area in dots of the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl Area {
    fn new(rect: Rect, scale: f32) -> Area {
        let dot = |at: f32| (at * scale).round().max(0.0) as usize;
        let (x, y) = (dot(rect.x), dot(rect.y));
        Area { x, y, w: dot(rect.right()).max(x) - x, h: dot(rect.bottom()).max(y) - y }
    }

    /// What of it is in another one, from where that one begins.
    fn within(self, of: Area) -> Area {
        let cut = |from: usize, size: usize, start: usize, most: usize| {
            let inside = |at: usize| at.saturating_sub(start).min(most);
            (inside(from), inside(from + size) - inside(from))
        };
        let ((x, w), (y, h)) = (cut(self.x, self.w, of.x, of.w), cut(self.y, self.h, of.y, of.h));
        Area { x, y, w, h }
    }
}

struct Pasted<F>(F);

impl<F: Fn(&mut Frame<'_>) + 'static> App for Pasted<F> {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.custom_area(0, Sizing::FILL, Sizing::FILL);
    }

    fn paint(&mut self, _: u32, frame: &mut Frame<'_>, _: Rect) {
        (self.0)(frame);
    }
}

impl Eye {
    /// Fills `self.seen`.
    fn see(&mut self, frame: &mut Frame<'_>, rect: Rect) {
        let (bounds, scale) = (frame.bounds(), frame.scale());
        let size = (bounds.w, bounds.h);
        if self.target.as_ref().is_none_or(|(_, of, at)| (*of, *at) != (size, scale)) {
            // Zoomed, the window is a hair narrower than its dots, and what is left over is cut.
            let side = |length: f32| ((length * scale).round() + 0.5) / scale;
            let target = Offscreen::new_transparent(side(bounds.w), side(bounds.h), scale).ok();
            self.target = target.map(|target| (target, size, scale));
        }
        self.seen.clear();
        let Some((target, ..)) = &mut self.target else { return };
        let capture = frame.capture(rect);
        let paste = move |frame: &mut Frame<'_>| frame.restore(&capture, Color::hex(0).alpha(0.0));
        target.invalidate();
        Context::new(Theme::dark()).frame(target, &mut Pasted(paste));
        let (shot, area) = (target.snapshot(), Area::new(rect, scale));
        let rows = shot.pixels.chunks_exact((shot.width as usize).max(1)).skip(area.y).take(area.h);
        for row in rows {
            self.seen.extend(row.iter().skip(area.x).take(area.w));
        }
    }

    fn keep(&mut self, Area { w, h, .. }: Area) {
        self.former.size(0, 0);
        if self.seen.len() == w * h && self.behind.len() == w * h {
            self.former.over((&self.behind, &self.seen), w, FAR, (1.0, 0.0));
        }
    }

    fn paint(&mut self, frame: &mut Frame<'_>, lens: Lens) {
        let scale = frame.scale();
        let area = Area::new(lens.rect, scale);
        let dots = area.w * area.h;
        let behind = lens.look.whole || self.behind.len() == dots;
        if dots == 0 || !behind || self.seen.len() != dots {
            return;
        }
        let lifted = lens.lifted.map(|(rect, zoom)| (Area::new(rect, scale).within(area), zoom));
        if let Some((button, _)) = lifted {
            self.take(area.w, button);
        }
        self.blur(area, lens, scale);
        if let Some((button, zoom)) = lifted {
            self.lift((area.w, area.h), button, zoom);
        }
        let place = (area.x as f32 / scale, area.y as f32 / scale);
        frame.pixels(place, area.w as u32, area.h as u32, &self.rgba, frame.bounds());
    }

    /// Takes the button away, and leaves in its place what is on both sides of it.
    fn take(&mut self, w: usize, button: Area) {
        self.lifted.clear();
        for row in self.seen.chunks_exact_mut(w).skip(button.y).take(button.h) {
            let end = button.x + button.w;
            self.lifted.extend_from_slice(&row[button.x..end]);
            let (left, right) = (button.x.checked_sub(1).map(|x| row[x]), row.get(end).copied());
            let Some(left) = left.or(right) else { continue };
            let (from, to) = (channels(left), channels(right.unwrap_or(left)));
            for (x, dot) in row[button.x..end].iter_mut().enumerate() {
                let x = x as i32 + 1;
                let channel = |c: usize| (from[c] + (to[c] - from[c]) * x / (button.w as i32 + 1)) as u32;
                *dot = 0xff00_0000 | channel(0) << 16 | channel(1) << 8 | channel(2);
            }
        }
    }

    /// Draws the button over the blur, in focus.
    fn lift(&mut self, (w, h): (usize, usize), button: Area, zoom: f32) {
        // How much of a solid thing a difference is.
        const SOLID: f32 = 48.0;
        if button.w == 0 || button.h == 0 {
            return;
        }
        // From the middle of a dot, how far it is in the button, and how much of it is.
        let within = |at: usize, from: usize, size: usize| {
            let half = size as f32 / 2.0;
            let out = at as f32 + 0.5 - from as f32 - half;
            let covered = (half * zoom - out.abs() + 0.5).clamp(0.0, 1.0);
            (between(out / zoom + half - 0.5, size), covered)
        };
        let reach = |from: usize, size: usize, most: usize| {
            let more = (size as f32 * (zoom - 1.0).max(0.0) / 2.0).ceil() as usize;
            from.saturating_sub(more)..(from + size + more).min(most)
        };
        let columns = reach(button.x, button.w, w);
        for y in reach(button.y, button.h, h) {
            let ((above, below, down), tall) = within(y, button.y, button.h);
            for x in columns.clone() {
                let ((left, right, across), wide) = within(x, button.x, button.w);
                let sample = |dot: &dyn Fn(usize, usize) -> Dot| {
                    let line = |y: usize| mix(dot(left, y), dot(right, y), across);
                    mix(line(above), line(below), down)
                };
                let is = |x: usize, y: usize| channels(self.lifted[y * button.w + x]).map(|c| c as f32);
                let was = |x: usize, y: usize| {
                    channels(self.seen[(button.y + y) * w + button.x + x]).map(|c| c as f32)
                };
                let (color, under) = (sample(&is), sample(&was));
                let over = [0, 1, 2].map(|c| color[c] - under[c]);
                let solid = smooth(over.iter().fold(0.0, |most: f32, c| most.max(c.abs())) / SOLID);
                let at = (y * w + x) * 4;
                let dot = [0, 1, 2].map(|c| self.rgba[at + c] as f32);
                let drawn = mix(add(dot, over, 1.0), color, solid);
                for (c, value) in mix(dot, drawn, tall * wide).into_iter().enumerate() {
                    self.rgba[at + c] = (value + 0.5) as u8;
                }
            }
        }
    }

    /// Fills `self.rgba`.
    fn blur(&mut self, area: Area, Lens { look, former, .. }: Lens, scale: f32) {
        let (w, h, spread) = (area.w, area.h, look.spread * scale);
        let former = former.filter(|_| self.former.w > 0);
        let step = if w * h < 60_000 { 1 } else { FAR };
        if look.whole {
            self.nothing.resize(w * h, 0);
        }
        let (behind, seen) = (if look.whole { &self.nothing } else { &self.behind }, &self.seen);
        let share = (look.shown, look.sea);
        self.over.over((behind, seen), w, step, share);
        self.over.blur(spread / step as f32, &mut self.other);
        if let Some(former) = former {
            self.leaving.clone_from(&self.former);
            self.leaving.blur(former.spread * scale / FAR as f32, &mut self.other);
            let (leaving, across, down) = (&self.leaving, self.over.w, self.over.h);
            // The middle of the area, in dots of the smaller picture, from which it grows.
            let middle = |from: usize, size: usize| from as f32 / FAR as f32 + size as f32 / 2.0;
            let (cx, cy) = (middle(area.x, across), middle(area.y, down));
            let place = |at: usize, size: usize, c: f32| c + (at as f32 - size as f32 / 2.0) / former.zoom;
            let columns: Vec<_> = (0..across).map(|x| between(place(x, across, cx), leaving.w)).collect();
            let mut line = Vec::new();
            for (y, row) in self.over.dots.chunks_exact_mut(across).enumerate() {
                leaving.line(place(y, down, cy), &mut line);
                for (dot, (left, right, part)) in row.iter_mut().zip(&columns) {
                    *dot = add(*dot, mix(line[*left], line[*right], *part), former.shown);
                }
            }
        }
        // Almost in focus, it is as sharp as it was.
        let soft = if step == 1 { 1.0 } else { (spread / 2.0).min(1.0) };
        // Where each dot of the screen comes from, in the area as it is and in the smaller picture.
        let from = |at: usize, most: usize| (at as f32 - most as f32 / 2.0) / look.zoom + most as f32 / 2.0;
        let small = |at: f32| (at + 0.5) / step as f32 - 0.5;
        let over = &self.over;
        let columns: Vec<_> =
            (0..w).map(|x| (between(small(from(x, w)), over.w), between(from(x, w), w))).collect();
        self.rgba.resize(w * h * 4, 0);
        shared(self.rgba.as_chunks_mut::<4>().0, w, |y, row| {
            let mut line = Vec::with_capacity(over.w);
            over.line(small(from(y, h)), &mut line);
            let rows = between(from(y, h), h);
            let seas = &behind[y * w..(y + 1) * w];
            for ((dot, sea), ((left, right, part), column)) in row.iter_mut().zip(seas).zip(&columns) {
                let mut came = mix(line[*left], line[*right], *part);
                if look.sea == 0.0 && came.iter().all(|c| c.abs() < 0.02) {
                    // Nothing but the sea, as nearly everywhere.
                    let [r, g, b] = channels(*sea).map(|c| c as u8);
                    *dot = [r, g, b, 255];
                    continue;
                }
                if soft < 1.0 {
                    came = mix(sharp((behind, seen), w, *column, rows, share), came, soft);
                }
                let sea = channels(*sea);
                let light = 1.0 - look.dim;
                let channel = |c: usize| ((sea[c] as f32 * (1.0 - look.sea) + came[c]) * light + 0.5) as u8;
                *dot = [channel(0), channel(1), channel(2), 255];
            }
        });
    }
}

/// The two dots around a place on a line of `size`, and how far it is from one to the other.
type Between = (usize, usize, f32);

fn between(at: f32, size: usize) -> Between {
    let at = at.clamp(0.0, size as f32 - 1.0);
    (at as usize, (at as usize + 1).min(size - 1), at.fract())
}

/// What came over `behind` at a place between its dots: so much of it, and of what is behind.
fn sharp(
    (behind, seen): (&[u32], &[u32]),
    w: usize,
    (left, right, x): Between,
    (above, below, y): Between,
    part: (f32, f32),
) -> Dot {
    let dot = |x: usize, y: usize| {
        let (behind, seen) = (behind[y * w + x], seen[y * w + x]);
        let (over, behind) = (apart(behind, seen), channels(behind));
        [0, 1, 2].map(|c| over[c] as f32 * part.0 + behind[c] as f32 * part.1)
    };
    if x == 0.0 && y == 0.0 {
        // Around a button, all keeps its size.
        return dot(left, above);
    }
    let line = |y: usize| mix(dot(left, y), dot(right, y), x);
    mix(line(above), line(below), y)
}

fn channels(dot: u32) -> [i32; 3] {
    [16, 8, 0].map(|shift| (dot >> shift & 0xff) as i32)
}

fn apart(a: u32, b: u32) -> [i32; 3] {
    if a == b {
        return [0; 3];
    }
    let (a, b) = (channels(a), channels(b));
    [b[0] - a[0], b[1] - a[1], b[2] - a[2]]
}

fn mix(a: Dot, b: Dot, t: f32) -> Dot {
    [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * t)
}

/// Writes each line of `from`, averaged around each dot as far as `reach`, as a column of `to`.
fn boxed(from: &[Dot], to: &mut [Dot], (w, h): (usize, usize), reach: f32) {
    let (whole, part) = (reach as usize, reach.fract());
    let share = 1.0 / (2.0 * reach + 1.0);
    for (y, line) in from.chunks_exact(w).enumerate() {
        // Past the edge, it goes on as it is there.
        let at = |x: isize| line[x.clamp(0, w as isize - 1) as usize];
        let (n, mut sum) = (whole as isize, [0.0; 3]);
        for x in -n..=n {
            sum = add(sum, at(x), 1.0);
        }
        for x in 0..w as isize {
            let ends = add(at(x - n - 1), at(x + n + 1), 1.0);
            to[x as usize * h + y] = add(sum, ends, part).map(|sum| sum * share);
            sum = add(add(sum, at(x + n + 1), 1.0), at(x - n), -1.0);
        }
    }
}

fn add(a: Dot, b: Dot, times: f32) -> Dot {
    [0, 1, 2].map(|c| a[c] + b[c] * times)
}

/// Does each line of `width`, on a few threads when there is enough of it.
fn shared<T: Send>(all: &mut [T], width: usize, line: impl Fn(usize, &mut [T]) + Sync) {
    let lines = |first: usize, part: &mut [T]| {
        part.chunks_exact_mut(width).enumerate().for_each(|(y, row)| line(first + y, row));
    };
    let cores = std::thread::available_parallelism().map_or(1, usize::from).min(4);
    if cores < 2 || all.len() < 60_000 {
        return lines(0, all);
    }
    let each = (all.len() / width).div_ceil(cores);
    std::thread::scope(|scope| {
        for (n, part) in all.chunks_mut(each * width).enumerate() {
            let lines = &lines;
            scope.spawn(move || lines(n * each, part));
        }
    });
}
