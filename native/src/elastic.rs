//! A page that gives a little when it is pushed past its top or its end, then comes back, as a
//! sheet of paper would. Only with animations on.
//!
//! Around a scroll area: [`shift`] before it, to move what it holds, and [`after`] once it is
//! laid out, with its response.

use std::time::{Duration, Instant};

use cpui::{Response, Ui};

use crate::skeleton;

/// Never further than that.
const MOST: f32 = 90.0;
/// How much of a push past the end shows.
const GIVE: f32 = 0.3;
/// How fast it comes back, once nothing pushes it any more.
const BACK: f32 = 14.0;
/// A wheel turns by notches: one push lasts that long.
const HELD: Duration = Duration::from_millis(90);

#[derive(Clone, Copy, Default)]
struct Give {
    /// Down past the top when positive, up past the end when negative.
    shift: f32,
    pushed: Option<Instant>,
    at: Option<Instant>,
}

const KEY: &str = "elastic";

/// How far to move what the area holds, this frame.
pub fn shift(ui: &mut Ui<'_>) -> f32 {
    ui.local_mut(KEY, Give::default, |give| give.shift)
}

/// Follows the wheel over the area, or over what it holds when it is too short to scroll and
/// has no place of its own: past one of its ends, the page gives.
pub fn after(ui: &mut Ui<'_>, area: &Response, held: &Response) {
    let animated = skeleton::animated();
    let (wheel, pointer) = (ui.input().scroll, ui.input().pointer);
    let over = |rect: cpui::Rect| pointer.is_some_and(|(x, y)| rect.w > 0.0 && rect.contains(x, y));
    let inside = over(area.rect()) || over(held.rect());
    let (offset, end) =
        ui.scroll_metrics(area).map_or((0.0, 0.0), |metrics| (metrics.offset, metrics.max_offset()));
    let push = match inside {
        true => pushed(wheel, offset, end),
        false => 0.0,
    };
    let now = Instant::now();
    let moving = ui.local_mut(KEY, Give::default, |give| {
        let dt = give.at.map_or(0.016, |at| (now - at).as_secs_f32().min(0.05));
        give.at = Some(now);
        if !animated {
            give.shift = 0.0;
            return false;
        }
        give.shift = step(give.shift, push, dt, give.pushed.is_some_and(|at| now - at < HELD));
        if push != 0.0 {
            give.pushed = Some(now);
        }
        give.shift != 0.0
    });
    if moving {
        ui.request_repaint();
    }
}

/// How the wheel pushes the page past an end: down past the top, up past the end.
fn pushed(wheel: f32, offset: f32, end: f32) -> f32 {
    match () {
        _ if wheel < 0.0 && offset <= 0.5 => -wheel,
        _ if wheel > 0.0 && offset >= end - 0.5 => -wheel,
        _ => 0.0,
    }
}

/// Where the page is a moment later: further the less room it has left, back once let go.
fn step(shift: f32, push: f32, dt: f32, held: bool) -> f32 {
    if push != 0.0 {
        let room = 1.0 - (shift.abs() / MOST).min(1.0);
        return (shift + push * GIVE * room).clamp(-MOST, MOST);
    }
    if held {
        return shift;
    }
    let back = shift * (-dt * BACK).exp();
    if back.abs() < 0.3 { 0.0 } else { back }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_past_an_end_does_it_give() {
        assert_eq!(pushed(-40.0, 0.0, 500.0), 40.0, "past the top, it goes down");
        assert_eq!(pushed(40.0, 500.0, 500.0), -40.0, "past the end, it goes up");
        assert_eq!(pushed(40.0, 200.0, 500.0), 0.0, "in the middle it scrolls");
        assert_eq!(pushed(-40.0, 200.0, 500.0), 0.0);
        assert_eq!(pushed(0.0, 0.0, 0.0), 0.0);
    }

    #[test]
    fn it_gives_less_and_less_then_comes_back() {
        let first = step(0.0, 100.0, 0.016, false);
        let second = step(first, 100.0, 0.016, false) - first;
        assert!(first > 0.0 && second < first, "{first} then {second}");
        let mut shift = 0.0;
        for _ in 0..200 {
            shift = step(shift, -100.0, 0.016, false);
        }
        assert!((-MOST..-MOST * 0.9).contains(&shift), "{shift}");
        assert_eq!(step(shift, 0.0, 0.016, true), shift, "held between two notches");
        for _ in 0..120 {
            shift = step(shift, 0.0, 0.016, false);
        }
        assert_eq!(shift, 0.0, "back in place");
    }
}
