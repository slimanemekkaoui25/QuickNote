//! Buttons drawn by the app, where cpui's own only take its own icons.

use std::time::{Duration, Instant};

use cpui::accesskit::Role;
use cpui::{Align, Color, CursorIcon, Font, FontWeight, Path, Rect, Response, Side, StrokeStyle, Ui};

use crate::api::{Interface, Setting};
use crate::blur;
use crate::icons::Icon;
use crate::look;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// The one thing to do next: cream, dark words.
    Filled,
    /// Everything else: a hairline.
    Outlined,
    /// The same, in a row of a list.
    Small,
    /// The same again, for what cannot be undone.
    Danger,
}

/// What every button does under the hand, whatever it looks like.
pub fn feel(ui: &mut Ui<'_>, button: &Response) {
    if button.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    blur::felt(button);
}

/// Returns whether it was clicked, or Space or Enter pressed on it.
pub fn button(ui: &mut Ui<'_>, label: &str, icon: Icon, look: Look) -> bool {
    press(ui, label, Some(icon), look).clicked()
}

pub fn press(ui: &mut Ui<'_>, label: &str, icon: Option<Icon>, look: Look) -> Response {
    const ICON: f32 = 18.0;
    let (size, pad, height) = match look {
        Look::Filled => (15.0, 18.0, 48.0),
        Look::Outlined => (15.0, 18.0, 44.0),
        Look::Small | Look::Danger => (14.0, 14.0, 36.0),
    };
    let font = Font::ui(size).weight(FontWeight(if height < 40.0 { 400 } else { 500 }));
    let start = pad + if icon.is_some() { ICON + 10.0 } else { 0.0 };
    let width = (start + pad + ui.font_system().measure(font, label)).ceil();
    let button = ui.canvas(width, height).focusable().rounded(8);
    let pressed = button.aria_role(Role::Button).aria_label(label).paint(|p| {
        let state = p.response();
        let whole = Rect::new(0.0, 0.0, width, height);
        let ink = if look == Look::Filled {
            let shade = if state.pressed() {
                0.16
            } else if state.hovered() {
                0.07
            } else {
                0.0
            };
            p.rounded(whole, 8.0, look::CREAM.mix(look::INK, shade));
            Color::hex(0x111111)
        } else {
            let fill = if state.pressed() {
                0.12
            } else if state.hovered() {
                0.07
            } else {
                0.03
            };
            let ink = if look == Look::Danger { look::BAD } else { look::CREAM };
            p.rounded(whole, 8.0, ink.alpha(fill));
            outline(p, whole, 8.0, ink.alpha(if state.hovered() { 0.5 } else { 0.24 }));
            ink
        };
        if let Some(icon) = icon {
            icon.paint(p, Rect::new(pad, (height - ICON) / 2.0, ICON, ICON), ink);
        }
        p.text(font, (start, height / 2.0 - size * 0.67), label, ink);
    });
    feel(ui, &pressed);
    pressed
}

/// The one thing to do next, when it may have to wait. Returns whether it was done.
pub fn go(ui: &mut Ui<'_>, label: &str, icon: Option<Icon>, ready: bool) -> bool {
    let main = ui.row().disabled(!ready).opacity(if ready { 1.0 } else { 0.4 });
    main.children(|ui| press(ui, label, icon, Look::Filled).clicked()) && ready
}

/// A line of the column on the left: an icon, a name, and how many. [`mark`] outlines the chosen one.
pub fn entry(ui: &mut Ui<'_>, label: &str, icon: Icon, count: Option<usize>, chosen: bool) -> bool {
    let (font, mono) = (Font::ui(15.0).weight(FontWeight(if chosen { 500 } else { 400 })), Font::mono(13.0));
    let count = count.map(|count| count.to_string());
    let tile = count.as_ref().map(|count| ui.font_system().measure(mono, count).max(12.0) + 12.0);
    let name = shorten(ui, label, font, ASIDE - 45.0 - tile.unwrap_or(0.0) - 24.0);
    let entry = ui.canvas(ASIDE, ENTRY).focusable().rounded(8).aria_role(Role::Button);
    let entry = match &count {
        Some(count) => entry.aria_label(format_args!("{label}, {count}")),
        None => entry.aria_label(label),
    };
    let entry = entry.paint(|p| {
        let lit = chosen || p.response().hovered();
        if p.response().hovered() {
            p.rounded(Rect::new(0.0, 0.0, ASIDE, ENTRY), 8.0, look::CREAM.alpha(0.045));
        }
        let ink = if lit { look::CREAM } else { DIM };
        icon.paint(p, Rect::new(14.0, 12.5, 19.0, 19.0), ink);
        p.text(font, (45.0, 12.0), &name, ink);
        if let (Some(count), Some(tile)) = (&count, tile) {
            let plate = Rect::new(ASIDE - 14.0 - tile, 11.0, tile, 22.0);
            p.rounded(plate, 5.0, look::CREAM.alpha(0.08));
            let x = plate.x + (tile - p.measure(mono, count)) / 2.0;
            p.text(mono, (x, 13.5), count, look::SOFT);
        }
    });
    feel(ui, &entry);
    entry.clicked()
}

/// A place of the app in the bar on the left edge, its name beside it when pointed at.
pub fn place(ui: &mut Ui<'_>, label: &str, icon: Icon, chosen: bool) -> bool {
    let place = ui.canvas(PLACE, PLACE).focusable().rounded(8).aria_role(Role::Button);
    let place = place.aria_label(label).paint(|p| {
        let lit = chosen || p.response().hovered();
        if p.response().hovered() {
            p.rounded(Rect::new(0.0, 0.0, PLACE, PLACE), 8.0, look::CREAM.alpha(0.045));
        }
        icon.paint(p, Rect::new(10.0, 10.0, 20.0, 20.0), if lit { look::CREAM } else { DIM });
    });
    feel(ui, &place);
    ui.tooltip_with(&place, label).side(Side::Right).align(Align::Center);
    place.clicked()
}

/// The outline of the chosen line in a column of them, `size` each and [`STEP`] apart. It slides to
/// the next one chosen. To be declared in the column, before its lines.
pub fn mark(ui: &mut Ui<'_>, chosen: usize, size: (f32, f32)) {
    #[derive(Clone, Copy)]
    struct Way {
        from: f32,
        to: f32,
        since: Instant,
    }
    let (now, to) = (Instant::now(), chosen as f32 * (size.1 + STEP));
    let at = |way: &Way| {
        let left = 1.0 - (now.saturating_duration_since(way.since).as_secs_f32() / 0.24).min(1.0);
        (way.to + (way.from - way.to) * left.powi(3), left > 0.0)
    };
    let (y, moving) = ui.local_mut(
        "mark",
        || Way { from: to, to, since: now },
        |way| {
            if way.to != to {
                *way = Way { from: at(way).0, to, since: now };
            }
            at(way)
        },
    );
    let moving = moving && ui.theme().motion > 0.0;
    let y = if moving { y } else { to };
    ui.column().absolute().top(y).left(0).children(|ui| {
        ui.canvas(size.0, size.1).pointer_events_none().paint(|p| {
            outline(p, Rect::new(0.0, 0.0, size.0, size.1), 8.0, look::CREAM.alpha(0.3));
        });
    });
    if moving {
        ui.request_repaint();
    }
}

/// `text`, or as much of it as fits in `room` with « … » after it.
pub fn shorten(ui: &Ui<'_>, text: &str, font: Font, room: f32) -> String {
    let fonts = ui.font_system();
    if fonts.measure(font, text) <= room {
        return text.into();
    }
    let mut kept = text.to_string();
    while kept.pop().is_some() {
        let short = format!("{}…", kept.trim_end());
        if fonts.measure(font, &short) <= room {
            return short;
        }
    }
    "…".into()
}

/// What moves and what does not, as chosen in Paramètres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switches {
    pub animations: bool,
    pub sea: bool,
    /// The sea takes the colour of the answer.
    pub light: bool,
    /// The sea rests while nobody touches anything.
    pub saving: bool,
}

impl Default for Switches {
    fn default() -> Switches {
        Switches { animations: true, sea: true, light: true, saving: false }
    }
}

impl Switches {
    /// What is saved, less what was turned off when the window was started.
    pub fn new(saved: &Interface, held: &Switches) -> Switches {
        Switches {
            animations: held.animations && saved.get(Setting::Animations),
            sea: held.sea && saved.get(Setting::Sea),
            light: held.light && saved.get(Setting::Light),
            saving: held.saving || saved.get(Setting::Saver),
        }
    }

    /// Whether the sea moves, for someone last seen that long ago.
    pub fn moving_sea(&self, quiet: Duration) -> bool {
        self.animations && self.sea && !(self.saving && quiet >= REST)
    }
}

/// How long the sea goes on alone when it has to spare the computer.
pub const REST: Duration = Duration::from_secs(45);

/// What is not chosen, in a column of choices.
const DIM: Color = Color::hex(0xc2b8a9);
/// The bar of the places on the left edge, and the square of each.
pub const BAR: f32 = 56.0;
pub const PLACE: f32 = 40.0;
/// A line of the column on the left, and the room between two.
pub const ENTRY: f32 = 44.0;
pub const STEP: f32 = 4.0;
/// How wide the column on the left is, the space after it, and the widest the page gets.
pub const ASIDE: f32 = 250.0;
pub const GAP: f32 = 74.0;
pub const COLUMN: f32 = 800.0;
/// Kept free above and below a page.
pub const MARGIN: f32 = 48.0;
/// Kept free on the right of the page for its scroll bar.
pub const RAIL: f32 = 20.0;

/// How wide the field at the end of a line is.
pub const FIELD: f32 = 320.0;

/// The width of the page in this window.
pub fn column_width(ui: &Ui<'_>) -> f32 {
    (ui.window_size().0 - 2.0 * 40.0 - GAP - ASIDE).min(COLUMN).floor()
}

/// What scrolls only when it is taller than the window, and is in its middle otherwise.
pub fn centered<R>(ui: &mut Ui<'_>, f: impl FnOnce(&mut Ui<'_>) -> R) -> R {
    let room = ui.window_size().1;
    let shift = crate::elastic::shift(ui);
    let ((made, held), area) = ui.scroll().w_fill().h_fill().pr(RAIL).children_with_response(|ui| {
        let page = ui.column().w_fill().min_h(room).pt(MARGIN).pb(MARGIN);
        page.justify_center().offset(0.0, shift).children_with_response(f)
    });
    crate::elastic::after(ui, &area, &held);
    made
}

/// The title of a part of a page, over its hairline.
pub fn group(ui: &mut Ui<'_>, name: &str) {
    ui.column().w_fill().pt(52).gap(14).children(|ui| {
        ui.text(name).font(look::display()).text_size(26).line_height(34).aria_role(Role::Heading);
        ui.row().w_fill().h(1).bg(look::CREAM.alpha(0.2)).children(|_| {});
    });
}

/// A line of a group: what it is, a word about it, and what changes it.
pub fn line<R>(
    ui: &mut Ui<'_>,
    title: &str,
    note: &str,
    control: impl FnOnce(&mut Ui<'_>) -> R,
) -> (R, Response) {
    ui.row().w_fill().min_h(72).py(12).gap(40).children_with_response(|ui| {
        let edge = ui.row().absolute().left(0).right(0).h(1).bg(look::CREAM.alpha(0.08));
        edge.bottom(0).children(|_| {});
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text(title).text_size(16).line_height(24);
            if !note.is_empty() {
                ui.text(note).muted().text_size(14).line_height(20);
            }
        });
        control(ui)
    })
}

/// A line whose field takes a few words. Returns whether it is being written in.
pub fn field(
    ui: &mut Ui<'_>,
    title: &str,
    note: &str,
    text: &mut String,
    empty: &str,
    longest: usize,
) -> bool {
    let (focused, _) = line(ui, title, note, |ui| {
        ui.column().w(FIELD).children(|ui| {
            let input = ui.text_input(text).placeholder(empty).unframed().max_length(longest);
            let focused = input.aria_label(title).w_fill().response().focused();
            let lit = if focused { 0.8 } else { 0.22 };
            ui.row().w_fill().h(1).bg(look::CREAM.alpha(lit)).children(|_| {});
            focused
        })
    });
    focused
}

/// One choice among a few, side by side: the one made is outlined. Returns whether it changed.
pub fn choices<V: PartialEq + Copy>(ui: &mut Ui<'_>, title: &str, value: &mut V, all: &[(V, &str)]) -> bool {
    const HEIGHT: f32 = 36.0;
    let before = *value;
    ui.row().gap(4).children(|ui| {
        for &(choice, name) in all {
            let (on, font) = (choice == *value, Font::ui(15.0));
            let width = (ui.font_system().measure(font, name) + 28.0).ceil();
            let button = ui.canvas(width, HEIGHT).focusable().rounded(8).aria_role(Role::Button);
            let button = button.aria_label(name).aria_description(title);
            let button = button.aria_value(if on { "choisi" } else { "" }).paint(|p| {
                let (whole, over) = (Rect::new(0.0, 0.0, width, HEIGHT), p.response().hovered());
                if over {
                    p.rounded(whole, 8.0, look::CREAM.alpha(0.06));
                }
                if on {
                    outline(p, whole, 8.0, look::CREAM.alpha(0.6));
                }
                p.text(font, (14.0, 8.0), name, if on || over { look::CREAM } else { DIM });
            });
            feel(ui, &button);
            if button.clicked() && !on {
                *value = choice;
                ui.request_repaint();
            }
        }
    });
    *value != before
}

/// Where a session was left: the one thing to do next. Returns whether it goes on.
pub fn resume(ui: &mut Ui<'_>, title: &str, detail: &str, more: impl FnOnce(&mut Ui<'_>)) -> bool {
    let (mut clicked, name) = (false, title);
    ui.column().w_fill().pt(44).children(|ui| {
        let (fill, edge, lit) = (look::CREAM.alpha(0.045), look::CREAM.alpha(0.16), look::CREAM.alpha(0.36));
        let panel = ui.row().w_fill().px(24).py(24).gap(24).rounded(16).bg(fill).border(1, edge);
        let (play, panel) = panel.hover(|s| s.border(1, lit)).children_with_response(|ui| {
            ui.column().w_fill().gap(4).children(|ui| {
                let title = ui.text(title).font(look::display()).line_clamp(2);
                title.text_size(28).line_height(36);
                ui.text(detail).muted().text_size(14);
                more(ui);
            });
            let play = ui.canvas(48.0, 48.0).focusable().rounded(8).aria_role(Role::Button);
            play.aria_label(name).aria_description(detail).paint(|p| {
                p.rounded(Rect::new(0.0, 0.0, 48.0, 48.0), 8.0, look::CREAM);
                Icon::Play.paint(p, Rect::new(14.0, 14.0, 20.0, 20.0), Color::hex(0x111111));
            })
        });
        if panel.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        feel(ui, &play);
        clicked = panel.clicked() || play.clicked();
    });
    clicked
}

/// A bare arrow, when there is somewhere to go that way. Returns whether it was clicked.
pub fn arrow(ui: &mut Ui<'_>, label: &str, icon: Icon, free: bool) -> bool {
    ui.row().disabled(!free).opacity(if free { 1.0 } else { 0.3 }).children(|ui| {
        let arrow = ui.canvas(36.0, 36.0).focusable().rounded(8).aria_role(Role::Button);
        let arrow = arrow.aria_label(label).paint(|p| {
            if p.response().hovered() {
                p.rounded(Rect::new(0.0, 0.0, 36.0, 36.0), 8.0, look::CREAM.alpha(0.07));
            }
            icon.paint(p, Rect::new(9.0, 9.0, 18.0, 18.0), look::CREAM);
        });
        feel(ui, &arrow);
        arrow.clicked()
    }) && free
}

/// A line that leads somewhere else. Returns whether it was taken.
pub fn idea(ui: &mut Ui<'_>, icon: Icon, title: &str, note: &str) -> bool {
    let (go, line) = ui
        .row()
        .w_fill()
        .h(if note.is_empty() { 60 } else { 76 })
        .px(4)
        .gap(20)
        .items_center()
        .children_with_response(|ui| {
            let edge = ui.row().absolute().left(0).right(0).h(1).bg(look::CREAM.alpha(0.08));
            edge.bottom(0).children(|_| {});
            ui.canvas(20.0, 20.0).pointer_events_none().paint(|p| {
                icon.paint(p, Rect::new(0.0, 0.0, 20.0, 20.0), look::SOFT);
            });
            ui.column().w_fill().gap(2).children(|ui| {
                ui.text(title).text_size(16).line_height(24).truncate();
                if !note.is_empty() {
                    ui.text(note).muted().text_size(14).line_height(20).truncate();
                }
            });
            let go = ui.canvas(36.0, 36.0).focusable().rounded(8).aria_role(Role::Button);
            go.aria_label(title).aria_description(note).paint(|p| {
                let ink = if p.response().hovered() { look::CREAM } else { look::SOFT };
                Icon::ArrowRight.paint(p, Rect::new(9.0, 9.0, 18.0, 18.0), ink);
            })
        });
    if line.hovered() || go.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    line.clicked() || go.clicked()
}

/// A word or two that do something small, without a frame. Returns whether it was clicked.
pub fn link(ui: &mut Ui<'_>, label: &str) -> bool {
    words(ui, label).clicked()
}

/// The same, for what opens over it.
pub fn words(ui: &mut Ui<'_>, label: &str) -> Response {
    const HEIGHT: f32 = 22.0;
    let font = Font::ui(14.0);
    let width = ui.font_system().measure(font, label).ceil();
    let link = ui.canvas(width, HEIGHT).focusable().rounded(4).aria_role(Role::Button);
    let link = link.aria_label(label).paint(|p| {
        let over = p.response().hovered();
        p.text(font, (0.0, 2.0), label, if over { look::CREAM } else { look::SOFT });
        let line = look::CREAM.alpha(if over { 0.7 } else { 0.25 });
        p.rect(Rect::new(0.0, HEIGHT - 2.0, width, 1.0), line);
    });
    feel(ui, &link);
    link
}

pub fn plural(count: usize) -> &'static str {
    if count > 1 { "s" } else { "" }
}

/// « 2 anciens traitements ».
pub fn many(count: usize, name: &str) -> String {
    let words: Vec<String> = name.split(' ').map(|word| format!("{word}{}", plural(count))).collect();
    format!("{count} {}", words.join(" "))
}

/// Opens a web address in the browser. It may come from a model: nothing but an address gets through.
pub fn browse(page: &str) {
    if page.starts_with("https://") || page.starts_with("http://") {
        launch(page.into());
    }
}

/// Asks Windows itself, which takes the address whole: a command line would read signs in it.
#[cfg(windows)]
fn launch(page: String) {
    use std::ffi::c_void;
    use std::ptr::null;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            window: *const c_void,
            verb: *const u16,
            file: *const u16,
            parameters: *const u16,
            folder: *const u16,
            show: i32,
        ) -> *const c_void;
    }
    // The browser may take a moment to start, which the window does not wait for.
    std::thread::spawn(move || {
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (verb, page) = (wide("open"), wide(&page));
        // SAFETY: both texts end with a zero and outlive the call; null is allowed everywhere else.
        unsafe { ShellExecuteW(null(), verb.as_ptr(), page.as_ptr(), null(), null(), 1) };
    });
}

#[cfg(not(windows))]
fn launch(page: String) {
    let _ = std::process::Command::new("xdg-open").arg(page).spawn();
}

/// A line one pixel wide just inside `rect`.
pub fn outline(painter: &mut cpui::Painter<'_>, rect: Rect, radius: f32, color: Color) {
    let mut edge = Path::new();
    edge.rounded_rect(Rect::new(rect.x + 0.5, rect.y + 0.5, rect.w - 1.0, rect.h - 1.0), radius - 0.5);
    painter.stroke_path(&edge, StrokeStyle::new(1.0), color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_then_on_again_moves_again() {
        let held = Switches::default();
        let mut saved = Interface::default();
        for on in [false, true] {
            saved.set(Setting::Animations, on);
            assert_eq!(Switches::new(&saved, &held).animations, on);
        }
        let held = Switches { animations: false, ..held };
        assert!(!Switches::new(&saved, &held).animations, "held back for as long as the window is open");
    }

    #[test]
    fn the_sea_rests_only_when_asked_and_alone() {
        let mut switches = Switches::default();
        assert!(switches.moving_sea(REST * 2));
        switches.saving = true;
        assert!(switches.moving_sea(REST / 2) && !switches.moving_sea(REST));
        switches.animations = false;
        assert!(!switches.moving_sea(Duration::ZERO));
    }
}
