//! Passages read again beside their place on the page.

mod common;

use std::time::{Duration, Instant};

use common::{Profile, SIZE, Window};
use cpui::Key;
use quicknote_native::app::Screen;
use quicknote_native::doubt::Zone;

fn seeded(name: &str) -> Profile {
    let profile = Profile::seeded(name, 0);
    profile.sheet_and_photo();
    profile
}

/// The list of texts to read again, once it came.
fn open_at(profile: &Profile, size: (f32, f32)) -> Window {
    let mut window = Window::open(Some(profile.place()), false, 1.0, size);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window.click_on("Textes à relire");
    window.wait("the list", |app| app.corrections.queue().is_some_and(|queue| !queue.is_empty()));
    window
}

fn on_the_bench(window: &mut Window) {
    window.click_on("Photo du cahier");
    window.wait("the passages", |app| app.corrections.bench().is_some());
    window.wait("the page", |app| app.corrections.scans().is_some_and(|scans| scans.page(1).is_some()));
}

fn says(window: &Window, words: &str) -> bool {
    window.names().iter().any(|name| name.contains(words))
}

fn zone(window: &Window) -> (Zone, String) {
    let (zone, text) = window.app.corrections.zone().expect("a passage is open");
    (zone.clone(), text.into())
}

fn correct(window: &mut Window, text: &str) {
    window.click_on("Ta correction");
    window.press(Key::SelectAll);
    window.type_text(text);
    assert_eq!(zone(window).1, text);
}

#[test]
fn a_passage_is_put_right_and_the_course_with_it() {
    let profile = seeded("corrections");
    let mut window = open_at(&profile, SIZE);
    window.capture("relire-1-liste");
    assert!(says(&window, "SVT, 3 passages à relire"), "{:#?}", window.names());
    on_the_bench(&mut window);
    window.capture("relire-2-passage");
    let (first, text) = zone(&window);
    assert_eq!(text, "avec la chlorofhyle de leurs feuilles.");
    // The outline is around the line it speaks of, on a photo lying on its side in its file.
    let place = first.place();
    let picture = window.app.corrections.scans().unwrap().page(1).unwrap().as_ref().unwrap().clone();
    let (w, h) = picture.size();
    let ink = |from: f32, to: f32| {
        let rows = (h as f32 * from) as u32..(h as f32 * to) as u32;
        let columns = (w as f32 * place.x) as u32..(w as f32 * (place.x + place.width)) as u32;
        let dots = rows.flat_map(|y| columns.clone().map(move |x| (y * w + x) as usize * 4));
        dots.filter(|at| picture.rgba()[at + 2] < 120 && picture.rgba()[*at] < 90).count()
    };
    let (inside, below) = (ink(place.y, place.y + place.height), ink(0.25, 0.295));
    assert!(inside > 200 && below == 0, "{inside} {below} {place:?}");

    correct(&mut window, "avec la chlorophylle de leurs feuilles.");
    window.press(Key::Enter);
    window.settle();
    assert_eq!(zone(&window).1, "Elles transforment l'eau et le dioxyde", "on to the next");
    assert!(says(&window, "2 passages à relire"));
    window.wait("the server", |app| app.corrections.bench().unwrap().zones[0].resolution_kind.is_some());
    window.click_on("Passage précédent");
    window.capture("relire-3-corrige");
    assert!(says(&window, "Corrigé"));
    // Taken up again, and right after all on another visit: the course gets its first text back.
    window.click_on("Reprendre ce passage");
    window.press(Key::Escape);
    window.settle();
    window.click_on("Photo du cahier");
    window.wait("the passages", |app| app.corrections.bench().is_some());
    window.wait("the page", |app| app.corrections.scans().is_some_and(|scans| scans.page(1).is_some()));
    assert_eq!(zone(&window).1, "avec la chlorofhyle de leurs feuilles.");
    window.click_on("C'était juste");
    window.click_on("Relire tout le texte");
    window.wait("the text", |app| {
        app.reader.as_ref().unwrap().written().is_some_and(|text| text.contains("chlorofhyle"))
    });
    window.click_on("Textes à relire");
    window.click_on("Photo du cahier");
    window.wait("the passages", |app| app.corrections.bench().is_some());
    // Then the good one.
    window.click_on("Passage 1");
    assert!(says(&window, "Jugé juste"));
    window.click_on("Passage suivant");
    window.click_on("Passage précédent");
    window.click_on("Reprendre ce passage");
    assert_eq!(zone(&window).1, "avec la chlorofhyle de leurs feuilles.");
    correct(&mut window, "avec la chlorophylle de leurs feuilles.");
    window.press(Key::Enter);
    window.settle();

    // The others were right as they were read.
    window.click_on("C'était juste");
    assert_eq!(zone(&window).1, "Cela se fasse dans les chloroplastes.");
    window.click_on("C'était juste");
    assert!(says(&window, "Tout est relu"));
    window.capture("relire-4-fini");
    window.click_on("Textes à relire");
    window.wait("it is done", |app| app.corrections.queue().unwrap()[0].unresolved_count == 0);
    assert!(says(&window, "Rien à relire"), "{:#?}", window.names());
    window.capture("relire-5-vide");
    window.click_on("Terminés, 1");
    assert!(says(&window, "3 passages relus"));

    // The text of the course is the one that was put right.
    window.click_on("Mes cours");
    window.click_on("Photo du cahier");
    window.wait("the course", |app| app.reader.as_ref().unwrap().reading().is_some());
    window.click_on("Texte");
    assert!(says(&window, "avec la chlorophylle"), "{:#?}", window.names());
    assert!(says(&window, "Cela se fasse"));
}

#[test]
fn what_is_begun_is_found_again() {
    let profile = seeded("drafts");
    let mut window = open_at(&profile, SIZE);
    on_the_bench(&mut window);
    correct(&mut window, "avec la chloro");
    // Elsewhere at once, then closed at once: neither loses it.
    window.click_on("Passage suivant");
    correct(&mut window, "Elles changent");
    drop(window);

    let mut window = open_at(&profile, SIZE);
    on_the_bench(&mut window);
    assert_eq!(zone(&window).1, "avec la chloro");
    window.click_on("Passage 2");
    assert_eq!(zone(&window).1, "Elles changent");

    // Put aside, then taken up again.
    window.click_on("Ignorer");
    window.click_on("Passage 2");
    assert!(says(&window, "Ignoré"));
    window.click_on("Reprendre ce passage");
    let begun = Instant::now();
    while zone(&window).0.resolution_kind.is_some() {
        assert!(begun.elapsed() < Duration::from_secs(20));
        window.settle();
    }
    assert_eq!(zone(&window).1, "Elles transforment l'eau et le dioxyde");

    // A quiet moment is enough to keep what is written.
    correct(&mut window, "Elles changent l'eau");
    std::thread::sleep(Duration::from_millis(750));
    window.settle();
    assert_eq!(zone(&window).0.correction_text, "Elles changent l'eau");
}

#[test]
fn it_is_reached_from_the_course_and_leads_to_its_text() {
    let profile = seeded("ways");
    let mut window = Window::open(Some(profile.place()), false, 1.0, (980.0, 640.0));
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window.click_on("Rechercher dans les documents");
    window.type_text("cahier");
    window.wait("the search", |app| app.courses.documents().len() == 1);
    window.click_on("Photo du cahier");
    window.wait("the course", |app| app.reader.as_ref().unwrap().reading().is_some());
    window.click_on("Outils");
    window.capture("relire-6-outils");
    window.click_on("Revoir les passages douteux");
    window.wait("the passages", |app| app.corrections.bench().is_some());
    window.wait("the page", |app| app.corrections.scans().is_some_and(|scans| scans.page(1).is_some()));
    window.capture("relire-7-petite");
    window.click_on("Illisible");
    window.settle();
    window.click_on("Relire tout le texte");
    window.wait("the text", |app| app.reader.as_ref().is_some_and(|reader| reader.written().is_some()));
    assert!(matches!(window.app.screen, Screen::Reader));
    window.wait("what was decided", |app| {
        app.reader.as_ref().unwrap().written().is_some_and(|text| text.contains("[illisible]"))
    });
    window.capture("relire-8-texte");
    window.click_on("Textes à relire");
    window.settle();
    assert!(matches!(window.app.screen, Screen::Corrections));
}
