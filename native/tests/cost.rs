//! Not checks: what a frame costs on each screen, the sea moving or still, full screen.
//! `cargo test --release --test cost -- --ignored --nocapture --test-threads=1`
mod common;

use std::time::{Duration, Instant};

use common::Window;
use quicknote_native::app::Screen;
use quicknote_native::controls::Switches;

fn report(name: &str, window: &mut Window) {
    window.frames.clear();
    let begun = Instant::now();
    let mut asked = 0;
    while begun.elapsed() < Duration::from_millis(1500) {
        if window.frame() {
            asked += 1;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    window.frames.sort();
    let at = |share: f32| window.frames[(window.frames.len() as f32 * share) as usize].as_secs_f32() * 1000.0;
    let busy: f32 = window.frames.iter().map(Duration::as_secs_f32).sum::<f32>() / 1.5 * 100.0;
    let (sea, slowed) = window.app.ocean_cost();
    print!("sea frame {:5.1} ms (slowed {slowed})  ", sea.as_secs_f32() * 1000.0);
    println!(
        "{name:40} median {:5.1} ms  p95 {:5.1} ms  {:3} frames asked  window thread busy {busy:3.0} %",
        at(0.5),
        at(0.95),
        asked
    );
}

#[test]
#[ignore = "a measurement"]
fn what_each_screen_costs() {
    for (scale, size) in [(1.0, (1920.0, 1080.0)), (1.5, (1706.67, 960.0))] {
        println!("--- {}x{} at {scale}", size.0, size.1);
        let screens = [("Home", 0), ("Chat", 1), ("Courses", 2), ("Marathon", 3), ("Settings", 4)];
        for (name, at) in screens {
            for (sea, animations) in [(true, true), (false, true), (false, false)] {
                let screen =
                    [Screen::Home, Screen::Chat, Screen::Courses, Screen::Marathon, Screen::Settings]
                        .into_iter()
                        .nth(at)
                        .unwrap();
                let mut window = Window::open_on(screen, None, animations, scale, size);
                window.app.held = Switches { animations, sea, ..Switches::default() };
                window.settle();
                report(&format!("{name} sea={sea} anim={animations}"), &mut window);
            }
        }
    }
}
