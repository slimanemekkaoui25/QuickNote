//! What goes out of focus: all but the button held under the finger, a page that follows another.

mod common;

use std::ops::Range;
use std::time::Duration;

use common::{SIZE, Window};
use quicknote_native::app::Screen;
use quicknote_native::controls::Switches;

/// Where the pages are drawn, right of the bar that stays and of the names it shows.
const PAGE: (Range<usize>, Range<usize>) = (140..1319, 0..830);
/// Where nothing is written on the home page nor in the settings.
const EMPTY: (Range<usize>, Range<usize>) = (700..1300, 500..820);
/// Where the home page says where to begin, and the settings nothing.
const INVITATION: (Range<usize>, Range<usize>) = (380..440, 155..185);

/// A window on a sea that does not move, to compare one picture with another.
fn still(screen: Option<Screen>, animations: bool) -> Window {
    let mut window = match screen {
        Some(screen) => Window::open_on(screen, None, animations, 1.0, SIZE),
        None => Window::open(None, animations, 1.0, SIZE),
    };
    window.app.held = Switches { animations, sea: false, ..Switches::default() };
    window.settle();
    window
}

fn picture(window: &Window) -> Vec<u32> {
    window.target.snapshot().pixels.to_vec()
}

fn dots((across, down): &(Range<usize>, Range<usize>)) -> impl Iterator<Item = usize> {
    down.clone().flat_map(move |y| across.clone().map(move |x| y * SIZE.0 as usize + x))
}

fn green(dot: u32) -> i32 {
    (dot >> 8 & 0xff) as i32
}

/// The steepest edges of an area: they go first as it goes out of focus.
fn sharpness(picture: &[u32], area: &(Range<usize>, Range<usize>)) -> i32 {
    dots(area).map(|at| (green(picture[at]) - green(picture[at + 1])).abs()).max().unwrap()
}

fn same(a: &[u32], b: &[u32], area: &(Range<usize>, Range<usize>)) -> bool {
    dots(area).all(|at| a[at] == b[at])
}

fn hold(window: &mut Window, name: &str) {
    window.context.input.pointer = window.find(name);
    window.settle();
    window.context.input.pressed = true;
    window.context.input.down = true;
    window.frame();
}

fn release(window: &mut Window) {
    window.context.input.down = false;
    window.context.input.released = true;
    window.frame();
}

fn later(window: &mut Window, milliseconds: u64) -> Vec<u32> {
    std::thread::sleep(Duration::from_millis(milliseconds));
    window.frame();
    picture(window)
}

/// The question on the card, and the sea under it.
const QUESTION: (Range<usize>, Range<usize>) = (450..940, 310..420);

#[test]
fn all_but_the_button_held_goes_out_of_focus_and_comes_back() {
    let mut window = still(None, true);
    let (x, y) = window.find("Voir la réponse").unwrap();
    window.point((x, y));
    let before = picture(&window);

    hold(&mut window, "Voir la réponse");
    let film: Vec<_> = [80, 120, 250].map(|wait| later(&mut window, wait)).into();
    let question: Vec<_> = film.iter().map(|seen| sharpness(seen, &QUESTION)).collect();
    // More and more, as it is held.
    assert!(sharpness(&before, &QUESTION) > question[0] && question[0] > question[1], "{question:?}");
    assert!(question[2] * 4 < sharpness(&before, &QUESTION), "{question:?}");
    // The button is as sharp as it was, and comes nearer: it is cream where the sea was.
    let held = film.last().unwrap();
    let label = (x as usize - 60..x as usize + 80, y as usize - 14..y as usize + 14);
    assert!(sharpness(held, &label) * 10 > sharpness(&before, &label) * 7);
    let around = (x as usize - 60..x as usize + 60, y as usize - 24..y as usize - 23);
    assert!(dots(&around).all(|at| green(before[at]) < 60 && green(held[at]) > 120));
    // All around it is darker.
    let light = |seen: &[u32]| dots(&QUESTION).map(|at| green(seen[at]) as i64).sum::<i64>();
    assert!(light(held) * 10 < light(&before) * 8 && light(held) * 10 > light(&before) * 6);

    // Let go elsewhere, it does nothing and is as it was, to the last dot.
    window.context.input.pointer = Some((5.0, 5.0));
    window.frame();
    release(&mut window);
    window.settle();
    window.point((x, y));
    assert!(picture(&window) == before);
}

#[test]
fn all_around_comes_back_into_focus_without_the_button() {
    let mut window = still(None, true);
    let (x, y) = window.find("Voir la réponse").unwrap();
    hold(&mut window, "Voir la réponse");
    later(&mut window, 400);
    release(&mut window);
    window.context.input.pointer = Some((5.0, 5.0));
    let film: Vec<_> = (0..4).map(|_| later(&mut window, 30)).collect();
    window.settle();
    let after = picture(&window);
    assert!(window.find("Acquis").is_some());
    // Nothing is left of it, and what takes its place comes into focus with all the rest.
    let (x, y) = (x as usize, y as usize);
    let place = (x - 80..x + 80, y - 20..y + 20);
    let cream = |seen: &[u32]| dots(&place).filter(|at| green(seen[*at]) > 190).count();
    assert!(film.iter().all(|seen| cream(seen) <= cream(&after)));
    let steps: Vec<_> = film.iter().chain([&after]).map(|seen| sharpness(seen, &place)).collect();
    assert!(steps.is_sorted() && steps[0] * 2 < steps[4], "{steps:?}");
}

#[test]
fn a_second_click_goes_on_from_the_first() {
    let mut window = still(None, true);
    window.point(window.find("Voir la réponse").unwrap());
    let sharp = sharpness(&picture(&window), &QUESTION);
    hold(&mut window, "Voir la réponse");
    later(&mut window, 500);
    window.context.input.pointer = Some((5.0, 5.0));
    window.frame();
    release(&mut window);
    window.settle();
    // Only just pressed again, all is nearly in focus still.
    hold(&mut window, "Voir la réponse");
    let first = later(&mut window, 10);
    assert!(sharpness(&first, &QUESTION) * 10 > sharp * 8);
}

#[test]
fn a_page_comes_into_focus_as_the_other_leaves() {
    let mut window = still(Some(Screen::Home), true);
    let home = picture(&window);
    hold(&mut window, "Paramètres");
    later(&mut window, 100);
    release(&mut window);
    let film: Vec<_> = [15, 85, 100].map(|wait| later(&mut window, wait)).into();
    window.settle();
    let after = picture(&window);

    // The page that leaves is still there at first, then gone.
    let light = |seen: &[u32]| dots(&INVITATION).map(|at| green(seen[at])).max().unwrap();
    assert!(light(&film[0]) > light(&after) + 15, "{} {}", light(&film[0]), light(&after));
    assert!(sharpness(&film[0], &PAGE) < sharpness(&home, &PAGE));
    assert!(light(&film[2]) <= light(&after) + 1);
    // The other one is sharper and sharper.
    let title = (440..900, 60..130);
    let steps: Vec<_> = film[1..].iter().chain([&after]).map(|seen| sharpness(seen, &title)).collect();
    assert!(steps.is_sorted() && steps[0] * 2 < steps[2], "{steps:?}");
    // The sea, a little blurred by so short a click, is soon in focus again behind them.
    let sea = |seen: &[u32]| dots(&EMPTY).map(|at| (green(seen[at]) - green(after[at])).abs()).max();
    assert!(sea(&film[0]) <= Some(14) && sea(&film[2]) <= Some(2), "{:?} {:?}", sea(&film[0]), sea(&film[2]));

    // Once there, it is the page itself. The two seas did not stop at quite the same moment.
    let mut alone = still(Some(Screen::Settings), true);
    alone.point(window.context.input.pointer.unwrap());
    let alone = picture(&alone);
    assert!(dots(&PAGE).all(|at| (green(alone[at]) - green(after[at])).abs() <= 1));
}

#[test]
fn it_goes_out_of_focus_in_a_window_of_any_size() {
    // The last ones as Windows enlarges everything on most laptops.
    let sizes = [
        (980.0, 640.0, 1.0),
        (1920.0, 1080.0, 1.0),
        (1921.0, 1009.0, 1.0),
        (2560.0, 1377.0, 1.0),
        (1536.0, 816.0, 1.25),
        (1093.0, 614.0, 1.25),
        (1280.0, 672.0, 1.5),
        (1097.0, 617.0, 1.75),
    ];
    for (w, h, scale) in sizes {
        let mut window = Window::open_on(Screen::Home, None, true, scale, (w, h));
        window.app.held = Switches { sea: false, ..Switches::default() };
        window.settle();
        let place = window.find("Paramètres").unwrap();
        window.point(place);
        let (width, dot) = (window.target.snapshot().width as usize, scale * window.context.zoom());
        // What is bright right of the bar.
        let page = |at: usize| (at % width) as f32 > 58.0 * dot;
        let bright = |seen: &[u32], area: &dyn Fn(usize) -> bool| {
            (0..seen.len()).filter(|at| area(*at) && green(seen[*at]) > 200).count()
        };
        let before = picture(&window);
        hold(&mut window, "Paramètres");
        let held = later(&mut window, 400);
        assert!(bright(&held, &page) * 3 < bright(&before, &page), "the button, {w} {h} {scale}");
        release(&mut window);
        let arriving = later(&mut window, 60);
        window.settle();
        let after = picture(&window);
        assert!(bright(&arriving, &page) * 3 < bright(&after, &page), "the page, {w} {h} {scale}");
    }
}

#[test]
fn nothing_goes_out_of_focus_without_animations() {
    let mut window = still(None, false);
    let button = window.find("Voir la réponse").unwrap();
    window.point(button);
    let before = picture(&window);
    hold(&mut window, "Voir la réponse");
    // It is darker under the finger, as large as before, and all is as sharp.
    let held = later(&mut window, 400);
    assert!(same(&held, &before, &QUESTION));
    let (x, y) = (button.0 as usize, button.1 as usize);
    let whole = (x - 84..x + 84, y - 10..y + 10);
    assert!(sharpness(&held, &whole) * 10 > sharpness(&before, &whole) * 8);
    let edge = (x - 82..x - 80, y - 10..y + 10);
    assert!(dots(&edge).all(|at| green(held[at]) * 10 > green(before[at]) * 8));

    let mut window = still(Some(Screen::Home), false);
    hold(&mut window, "Paramètres");
    release(&mut window);
    let first = later(&mut window, 10);
    window.settle();
    assert!(same(&first, &picture(&window), &PAGE));
}
