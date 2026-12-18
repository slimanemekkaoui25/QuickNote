//! The window: the sea, the screen in front of it, and what goes to and comes from the server.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use cpui::{App, AppControl, Bitmap, Color, Frame, Rect, Sizing, TextAntialias, Ui, Waker, Window};

use crate::api::{Action, Ask, Desk, Document, Event, Notion, Reminder, Session, Strategy};
use crate::blur::{self, Blur};
use crate::chat::{Chat, Errand};
use crate::controls::{self, Switches};
use crate::corrections::{Corrections, Way};
use crate::courses::Courses;
use crate::deck::{Choice, Deck, Origin, description, display_name};
use crate::home::{Goal, Home};
use crate::icons::Icon;
use crate::look;
use crate::marathon::Marathon;
use crate::ocean::Ocean;
use crate::pomodoro::Pomodoro;
use crate::quiz::Quiz;
use crate::reader::{Reader, Step, untitled};
use crate::server::Place;
use crate::session::{Exit, Play};
use crate::settings::{Category, Settings};
use crate::study::Study;
use crate::tray::{Signal, Tray};
use crate::works::{News, Works};
use crate::written::Written;

const SEA: u32 = 0;

/// Which screen, what it shows, and whether it has the window to itself.
type Page = (std::mem::Discriminant<Screen>, String, bool);

#[allow(clippy::large_enum_variant)] // There is one, for as long as the window is open.
pub enum Screen {
    Home,
    Chat,
    Courses,
    Corrections,
    Deck(Deck),
    /// The session, and the deck it belongs to.
    Study(Play, Deck),
    Marathon,
    Settings,
    /// The document open in [`QuickNote::reader`], which stays there while what was made of it is
    /// played.
    Reader,
}

/// What was asked for while a text was being written.
enum Wait {
    Screen(Box<Screen>),
    Goal(Box<Option<Goal>>),
    Close,
}

/// What becomes of the window once something happened outside of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    Show,
    Quit,
}

pub struct QuickNote {
    photograph: Bitmap,
    ocean: Option<Ocean>,
    /// Where the person's files are. Without one, the window only shows the example.
    place: Option<Place>,
    desk: Option<Desk>,
    /// What the server said and the window has not taken in yet: it does nothing while put away.
    heard: VecDeque<Event>,
    /// How often to see whether there is something to remind. Without it, never: the tests put
    /// nothing near the clock.
    pub reminding: Option<Duration>,
    tray: Option<Tray>,
    waker: Option<Waker>,
    /// The looks for a newer version, once the app installed has a window.
    updates: Option<crate::update::Updates>,
    /// Whether it was seen if this app looks for them: once is enough.
    updates_tried: bool,
    /// The card of a ready version was drawn once, and the version put off by the person.
    newer_seen: bool,
    newer_later: Option<String>,
    /// What was last said near the clock.
    pub reminded: Option<Reminder>,
    /// The window was closed, and goes away without closing.
    hiding: bool,
    /// Another screen came from outside the window.
    moved: bool,
    /// What was turned off when the window was started, for as long as it is open.
    pub held: Switches,
    /// How tall the window is.
    room: f32,
    /// The last time the person did anything.
    touched: Instant,
    pointer: Option<(f32, f32)>,
    /// Another session was asked for from the one on screen: one is enough.
    opening: bool,
    pub home: Home,
    pub chat: Chat,
    pub courses: Courses,
    pub corrections: Corrections,
    pub marathon: Marathon,
    pub pomodoro: Pomodoro,
    blur: Blur<Page>,
    pub settings: Settings,
    pub reader: Option<Reader>,
    /// What the server does on its own time, whatever is on screen.
    pub works: Works,
    waiting: Option<Wait>,
    /// Closed for good, once nothing is being written any more.
    closing: bool,
    pub screen: Screen,
}

impl QuickNote {
    pub fn new(place: Option<Place>, screen: Screen, photograph: Bitmap) -> QuickNote {
        let durations = place.as_ref().map(|place| place.profile.join("pomodoro.json"));
        QuickNote {
            photograph,
            ocean: None,
            place,
            desk: None,
            heard: VecDeque::new(),
            reminding: None,
            tray: None,
            waker: None,
            updates: None,
            updates_tried: false,
            newer_seen: false,
            newer_later: None,
            reminded: None,
            hiding: false,
            moved: false,
            held: Switches::default(),
            room: 0.0,
            touched: Instant::now(),
            pointer: None,
            opening: false,
            home: Home::default(),
            chat: Chat::default(),
            courses: Courses::default(),
            corrections: Corrections::default(),
            marathon: Marathon::default(),
            pomodoro: Pomodoro::new(durations),
            blur: Blur::default(),
            settings: Settings::default(),
            reader: None,
            works: Works::default(),
            waiting: None,
            closing: false,
            screen,
        }
    }

    pub fn ocean_cost(&self) -> (Duration, usize) {
        self.ocean.as_ref().map_or((Duration::ZERO, 0), Ocean::cost)
    }

    /// What moves now.
    pub fn switches(&self) -> Switches {
        Switches::new(&self.settings.interface(), &self.held)
    }

    pub fn study(&mut self) -> Option<&mut Study> {
        match &mut self.screen {
            Screen::Study(Play::Cards(study), _) => Some(study),
            _ => None,
        }
    }

    pub fn quiz(&mut self) -> Option<&mut Quiz> {
        match &mut self.screen {
            Screen::Study(Play::Quiz(quiz), _) => Some(quiz),
            _ => None,
        }
    }

    pub fn written(&mut self) -> Option<&mut Written> {
        match &mut self.screen {
            Screen::Study(Play::Written(written), _) => Some(written),
            _ => None,
        }
    }

    pub fn ask(&self, ask: Ask) {
        if let Some(desk) = &self.desk {
            desk.ask(ask);
        }
    }

    /// Sends what was asked for, whatever is on screen: a backup that comes back brings other
    /// documents.
    fn send(&mut self) {
        if let (Some(message), Some(desk)) = (self.chat.take_hushed(), &self.desk) {
            desk.hush(message);
        }
        for ticket in self.works.take_dropped() {
            if let Some(desk) = &self.desk {
                desk.give_up(ticket);
            }
        }
        self.send_written();
        // The home last: it tells what the others have just changed.
        let asks = [
            self.courses.take_asks(),
            self.settings.take_asks(),
            self.marathon.take_asks(),
            self.chat.take_asks(),
            self.reader.as_mut().map(Reader::take_asks).unwrap_or_default(),
            self.corrections.take_asks(),
            self.works.take_asks(),
            self.home.take_asks(),
        ];
        for ask in asks.into_iter().flatten() {
            self.ask(ask);
        }
    }

    /// Sends the answer being written, and has the AI read it or stop reading it.
    fn send_written(&mut self) {
        let Screen::Study(Play::Written(written), _) = &mut self.screen else { return };
        let session = written.session().id.clone();
        let (actions, stopped) = (written.take_actions(), written.take_stopped());
        let asks = written.take_asks();
        if let (Some(ticket), Some(desk)) = (stopped, &self.desk) {
            desk.stop_correcting(ticket);
        }
        for action in actions {
            self.ask(Ask::Act { session: session.clone(), action });
        }
        for ask in asks {
            self.ask(ask);
        }
    }

    /// Nobody writes any more: what is on the sheet is kept.
    fn leave_written(&mut self) {
        if let Some(written) = self.written() {
            written.leave();
        }
    }

    fn open_desk(&mut self, ui: &Ui<'_>) {
        if self.desk.is_none()
            && let Some(place) = &self.place
        {
            self.desk = Some(Desk::open(place.clone(), ui.waker()));
            self.ask(Ask::ReadInterface);
            self.ask(Ask::Works);
            self.settings.reminders.refresh();
            match self.screen {
                Screen::Home => self.home.refresh(),
                Screen::Chat => self.chat.refresh(),
                _ => self.courses.refresh(),
            }
        }
    }

    /// Takes what the server said, and sees at once to what does not wait for the window.
    fn listen(&mut self) {
        while let Some(event) = self.desk.as_ref().and_then(Desk::next) {
            match event {
                Event::Reminders(answer) => self.settings.reminders.read(answer),
                Event::RemindersSaved(answer) => self.settings.reminders.answered(answer),
                Event::Remind(Ok(Some(reminder))) => {
                    if let Some(tray) = &self.tray {
                        tray.say(&reminder.title, &reminder.body);
                    }
                    self.reminded = Some(reminder);
                }
                // Nothing to say, or not now: it is asked again later.
                Event::Remind(_) => {}
                event => self.heard.push_back(event),
            }
        }
        if let Some(tray) = &self.tray {
            tray.stay(self.settings.reminders.stays());
        }
    }

    /// Follows what happened near the clock, with or without a window on screen.
    pub fn follow(&mut self, signal: Signal) -> Option<Wish> {
        match signal {
            Signal::Check => {
                self.ask(Ask::Remind);
                None
            }
            Signal::Quit => Some(Wish::Quit),
            Signal::Open => Some(Wish::Show),
            Signal::Reminder => {
                let reminder = self.reminded.take().unwrap_or_default();
                // Kept for later, as when its window closes.
                self.marathon.stop();
                let goal = match (reminder.document, reminder.subject) {
                    (Some(document), _) => Some(Goal::Due(document)),
                    (_, Some(subject)) => Some(Goal::Strengthen(Notion { topic: String::new(), subject })),
                    _ => None,
                };
                if self.writing() {
                    self.wait(Wait::Goal(Box::new(goal)));
                } else {
                    self.remind(goal);
                }
                self.send();
                Some(Wish::Show)
            }
        }
    }

    fn remind(&mut self, goal: Option<Goal>) {
        match goal {
            Some(goal) => self.go(goal),
            None => self.back(Origin::Home),
        }
        self.moved = true;
    }

    /// Whether a text is being written, that leaving would lose.
    fn writing(&self) -> bool {
        match &self.screen {
            Screen::Reader => self.reader.as_ref().is_some_and(Reader::busy),
            Screen::Deck(deck) => deck.busy(),
            _ => false,
        }
    }

    /// Keeps something for when what is being written is given up, and asks whether it is.
    fn wait(&mut self, wait: Wait) {
        self.waiting = Some(wait);
        if let Screen::Deck(deck) = &mut self.screen {
            if let Some(rework) = &mut deck.rework {
                rework.leave();
            }
        } else if let Some(reader) = &mut self.reader {
            reader.leave();
        }
    }

    /// Whether the window goes near the clock instead of closing. A marathon under way stops there:
    /// its time would go on alone.
    pub fn put_away(&mut self) -> bool {
        if !self.settings.reminders.stays() {
            return false;
        }
        self.marathon.stop();
        self.leave_written();
        self.send();
        self.hiding = true;
        true
    }

    fn hear(&mut self, ui: &mut Ui<'_>) {
        self.listen();
        if let Some(trouble) = self.settings.reminders.trouble.take() {
            ui.toast(trouble).danger();
        }
        while let Some(event) = self.heard.pop_front() {
            match event {
                // Already seen to.
                Event::Reminders(_) | Event::RemindersSaved(_) | Event::Remind(_) => {}
                // The question already asked carries the reason, in the place it concerns.
                Event::Started(_) | Event::CaughtUp => {}
                Event::Talk(serial, answer) => self.chat.read(serial, answer),
                Event::Said(message, word) => self.chat.heard(message, word),
                Event::Kept(message, answer) => self.chat.kept(&message, answer),
                Event::Quotes(message, answer) => self.chat.quoted(&message, answer),
                Event::Sources(serial, answer) => self.chat.picker.found(serial, answer),
                Event::Today(answer) => self.home.read(answer),
                Event::Interface(answer) => self.settings.interface_read(answer),
                Event::Lenses(answer) => self.settings.lenses_read(answer),
                Event::Installing(progress) => self.settings.installing(progress),
                Event::Installed(answer) => self.settings.installed(answer),
                Event::InterfaceSaved(setting, answer) => self.settings.interface_saved(setting, answer, ui),
                Event::Profile(answer) => self.settings.profile_read(answer),
                Event::ProfileSaved(answer) => self.settings.profile_saved(answer),
                Event::Upkeep(upkeep, answer) => {
                    if self.settings.kept(&upkeep, answer) {
                        self.settings.refresh();
                        self.marathon = Marathon::default();
                        (self.home, self.courses) = (Home::default(), Courses::default());
                        self.courses.refresh();
                        self.chat.reset();
                        self.reader = None;
                        self.corrections = Corrections::default();
                        self.chat.refresh();
                        if matches!(self.screen, Screen::Home) {
                            self.home.refresh();
                        }
                    }
                }
                Event::Access(answer) => self.settings.mind.read(answer),
                Event::AccessSaved(answer) => self.settings.mind.answered(answer),
                Event::Models(turn, answer) => self.settings.mind.listed(turn, answer),
                Event::Tried(turn, answer) => self.settings.mind.tried(turn, answer),
                Event::Marathons(answer) => self.marathon.read(answer),
                Event::MarathonSaved(answer) => self.marathon.saved(answer),
                Event::Written { marathon, batch, answer } => self.marathon.written(&marathon, batch, answer),
                Event::Library { serial, more, answer } => self.courses.filled(serial, more, answer),
                Event::Changed(change, answer) => self.courses.changed(&change, answer, ui),
                Event::Read(document, answer) => {
                    if let Some(reader) = &mut self.reader {
                        reader.read(&document, answer);
                    }
                }
                Event::Versions(document, answer) => {
                    if let Some(reader) = &mut self.reader {
                        reader.versioned(&document, answer);
                    }
                }
                Event::Rewritten(document, answer) => {
                    if let Screen::Deck(deck) = &mut self.screen
                        && deck.document.id == document
                    {
                        if deck.rewritten(answer) {
                            ui.toast("Modifications enregistrées");
                            self.ask(Ask::Deck(document));
                            self.courses.refresh();
                        }
                        continue;
                    }
                    if let Some(reader) = &mut self.reader {
                        reader.rewritten(&document, answer, ui);
                    }
                }
                Event::Picture(wanted, answer) => {
                    // Each keeps only what it asked for.
                    if let Some(reader) = &mut self.reader {
                        reader.pictured(&wanted, answer.clone());
                    }
                    self.corrections.pictured(&wanted, answer);
                }
                Event::Doubts(answer) => self.corrections.filled(answer),
                Event::Bench(document, answer) => self.corrections.benched(&document, answer),
                Event::Judged(zone, answer) => self.corrections.judged(&zone, answer, ui),
                Event::Created(answer) => {
                    self.courses.created();
                    match answer {
                        Ok(document) => {
                            self.reader = Some(Reader::new(document, Origin::Courses).writing());
                            self.screen = Screen::Reader;
                        }
                        Err(trouble) => {
                            ui.toast(trouble.text).danger();
                        }
                    }
                }
                Event::Copied(to, answer) => match answer {
                    Ok(()) => {
                        let name = to.file_name().unwrap_or_default().to_string_lossy();
                        ui.toast(format_args!("« {name} » est enregistré"));
                    }
                    Err(trouble) => {
                        ui.toast(trouble.text).danger();
                    }
                },
                Event::Work(ticket, stage) => match self.works.told(ticket, stage) {
                    Some(News::Library) => {
                        self.courses.refresh();
                        self.corrections.refresh();
                    }
                    Some(News::Document(id)) => {
                        self.courses.refresh();
                        self.corrections.refresh();
                        if let Some(reader) = self.reader.as_mut().filter(|r| r.document().id == id) {
                            reader.refresh();
                        }
                    }
                    None => {}
                },
                Event::Works(jobs) => self.works.found(jobs),
                Event::Prepared(id) => {
                    self.courses.prepared();
                    if let Some(reader) = self.reader.as_mut().filter(|r| r.document().id == id) {
                        reader.refresh();
                    }
                }
                Event::Deck(document, answer) => {
                    if let Screen::Deck(deck) | Screen::Study(_, deck) = &mut self.screen
                        && deck.document.id == document
                    {
                        deck.filled(answer);
                    }
                }
                Event::Opened(document, answer) => self.opened(&document, answer),
                Event::Corrected(ticket, answer) => {
                    if let Some(written) = self.written() {
                        written.heard(ticket, answer);
                    }
                }
                Event::Acted(action, session, answer) => {
                    if let Screen::Study(study, _) = &mut self.screen
                        && study.session().id == session
                    {
                        study.saved(&action, answer);
                        if action == Action::Finish
                            && let Screen::Study(study, deck) = &self.screen
                            && study.finished()
                        {
                            // The attempt just made belongs in the list the person goes back to.
                            let document = deck.document.id.clone();
                            self.ask(Ask::Deck(document));
                        }
                    }
                }
            }
        }
        for (text, well) in self.works.take_notices() {
            let toast = ui.toast(text);
            if !well {
                toast.danger();
            }
        }
    }

    fn opened(&mut self, document: &str, answer: Result<Session, crate::api::Trouble>) {
        self.opening = false;
        let (Screen::Deck(deck) | Screen::Study(_, deck)) = &self.screen else { return };
        if deck.document.id != document {
            return;
        }
        let screen = std::mem::replace(&mut self.screen, Screen::Courses);
        let (Screen::Deck(mut deck) | Screen::Study(_, mut deck)) = screen else { return };
        let title = display_name(&deck.document.name).to_string();
        let study = match answer {
            Ok(session) => Play::new(&title, session),
            Err(trouble) => Err(trouble.text),
        };
        self.screen = match study {
            Ok(study) => {
                let mut fresh = Deck::new(deck.document);
                (fresh.shuffle, fresh.origin) = (deck.shuffle, deck.origin);
                Screen::Study(study, fresh)
            }
            Err(text) => {
                deck.refused(text);
                if !deck.loaded() {
                    self.ask(Ask::Deck(deck.document.id.clone()));
                }
                Screen::Deck(deck)
            }
        };
    }

    fn home(&mut self, ui: &mut Ui<'_>) {
        let Some(goal) = self.home.show(ui) else { return };
        self.go(goal);
        ui.clear_focus();
        ui.request_repaint();
    }

    fn go(&mut self, goal: Goal) {
        let open = |document: Document, strategy: Option<Strategy>| {
            let id = document.id.clone();
            let mut deck = Deck::new(document);
            deck.origin = Origin::Home;
            self.ask(match strategy {
                Some(strategy) => Ask::Open { document: id, strategy, shuffle: deck.shuffle },
                None => Ask::Deck(id),
            });
            Screen::Deck(deck)
        };
        self.screen = match goal {
            Goal::Resume(document) => open(document, Some(Strategy::Resume)),
            Goal::Due(document) => open(document, Some(Strategy::Due)),
            Goal::Deck(document) => open(document, None),
            Goal::TakeUp => {
                self.marathon.take_up();
                Screen::Marathon
            }
            Goal::Strengthen(notion) => {
                self.marathon.suggest(notion.subject, notion.topic);
                Screen::Marathon
            }
            Goal::Marathon => {
                self.marathon.refresh();
                Screen::Marathon
            }
            Goal::Say(prompt, discovery) => {
                self.chat.begin(&prompt, discovery);
                Screen::Chat
            }
            Goal::Chat => {
                self.chat.fresh();
                Screen::Chat
            }
            Goal::Courses => {
                self.courses.refresh();
                Screen::Courses
            }
        };
    }

    /// Where a deck was opened from.
    fn back(&mut self, origin: Origin) {
        // Another window may have changed the lists meanwhile.
        self.screen = match origin {
            Origin::Home => {
                self.home.refresh();
                Screen::Home
            }
            Origin::Chat => {
                self.chat.refresh();
                Screen::Chat
            }
            Origin::Reader if self.reader.is_some() => {
                // It may have been put right, or played, meanwhile.
                self.reader.as_mut().into_iter().for_each(Reader::refresh);
                Screen::Reader
            }
            Origin::Corrections => {
                self.corrections.refresh();
                Screen::Corrections
            }
            Origin::Courses | Origin::Reader => {
                self.courses.refresh();
                Screen::Courses
            }
        };
    }

    /// Opens a document to be read.
    fn read(&mut self, document: Document, origin: Origin) {
        self.reader = Some(Reader::new(document, origin));
        self.screen = Screen::Reader;
    }

    fn corrections(&mut self, ui: &mut Ui<'_>) {
        let Some(way) = self.corrections.show(ui) else { return };
        match way {
            Way::Back => self.back(Origin::Reader),
            Way::Read(document) => {
                // The way out leads where the document was first opened from.
                let origin = match &self.reader {
                    Some(reader) if self.corrections.origin() == Some(Origin::Reader) => reader.origin,
                    _ => Origin::Corrections,
                };
                self.reader = Some(Reader::new(*document, origin).writing());
                self.screen = Screen::Reader;
            }
        }
        ui.clear_focus();
        ui.request_repaint();
    }

    /// Does what waited for a text to be given up, unless it was given up for another reason.
    fn resume(&mut self, called: bool) {
        let waited = self.waiting.take();
        if !called && matches!(waited, Some(Wait::Close)) {
            crate::update::forget();
        }
        match waited.filter(|_| called) {
            Some(Wait::Screen(screen)) => self.enter(*screen),
            Some(Wait::Goal(goal)) => self.remind(*goal),
            Some(Wait::Close) => {
                self.closing = true;
                if let Some(waker) = &self.waker {
                    waker.wake();
                }
            }
            None => {}
        }
    }

    fn reader(&mut self, ui: &mut Ui<'_>) {
        let animations = self.switches().animations;
        let Some(reader) = &mut self.reader else { return };
        let origin = reader.origin;
        let Some(step) = reader.show(ui, &mut self.works, animations) else { return };
        match step {
            Step::Back => self.back(origin),
            Step::Deck(document) => {
                let id = document.id.clone();
                let mut deck = Deck::new(document);
                deck.origin = Origin::Reader;
                self.ask(Ask::Deck(id));
                self.screen = Screen::Deck(deck);
            }
            Step::Correct(document) => {
                self.corrections.open(document, Origin::Reader);
                self.screen = Screen::Corrections;
            }
            Step::Free(called) => self.resume(called),
            Step::Chat(message, sent) => {
                self.chat.fresh();
                self.chat.draft = message;
                if sent {
                    self.chat.send(ui);
                }
                self.screen = Screen::Chat;
            }
        }
        ui.clear_focus();
        ui.request_repaint();
    }

    fn chat(&mut self, ui: &mut Ui<'_>) {
        let animations = self.switches().animations;
        let Some(errand) = self.chat.show(ui, animations) else { return };
        match errand {
            Errand::Deck(document) => {
                let id = document.id.clone();
                let mut deck = Deck::new(document);
                deck.origin = Origin::Chat;
                self.ask(Ask::Deck(id));
                self.screen = Screen::Deck(deck);
            }
            Errand::Read(document, page) => {
                self.read(document, Origin::Chat);
                self.reader.as_mut().into_iter().for_each(|reader| reader.at(page));
            }
            Errand::Mind => self.open_mind(),
        }
        ui.clear_focus();
        ui.request_repaint();
    }

    fn open_mind(&mut self) {
        self.settings.refresh();
        self.settings.enter(Category::Mind);
        self.screen = Screen::Settings;
    }

    fn courses(&mut self, ui: &mut Ui<'_>) {
        let opened = self.courses.show(ui, &mut self.works);
        if let Some(document) = opened {
            self.works.tidy();
            if document.playable() {
                self.ask(Ask::Deck(document.id.clone()));
                self.screen = Screen::Deck(Deck::new(document));
            } else {
                self.read(document, Origin::Courses);
            }
            ui.clear_focus();
            ui.request_repaint();
        }
    }

    fn settings(&mut self, ui: &mut Ui<'_>) {
        let folder = self.place.as_ref().map(|place| place.profile.as_path());
        self.settings.show(ui, &self.held, folder);
    }

    /// The bar on the left edge. A session has the window to itself.
    fn places(&mut self, ui: &mut Ui<'_>) {
        let here = match self.screen {
            Screen::Home => 0,
            Screen::Chat => 1,
            Screen::Corrections => 3,
            Screen::Marathon => 4,
            Screen::Settings => 5,
            _ => 2,
        };
        let mut gone = None;
        ui.column().w(controls::BAR).h_fill().items_center().justify_center().children(|ui| {
            let edge = ui.row().absolute().top(0).right(0).w(1).h_fill().bg(look::CREAM.alpha(0.1));
            edge.bottom(0).children(|_| {});
            ui.column().w(controls::PLACE).gap(controls::STEP).children(|ui| {
                controls::mark(ui, here, (controls::PLACE, controls::PLACE));
                if controls::place(ui, "Accueil", Icon::Home, here == 0) && here != 0 {
                    gone = Some(Screen::Home);
                }
                if controls::place(ui, "Chat", Icon::Bubble, here == 1) && here != 1 {
                    gone = Some(Screen::Chat);
                }
                if controls::place(ui, "Mes cours", Icon::Folder, here == 2) {
                    gone = Some(Screen::Courses);
                }
                if controls::place(ui, "Textes à relire", Icon::Pen, here == 3) {
                    gone = Some(Screen::Corrections);
                }
                if controls::place(ui, "Marathon", Icon::Clock, here == 4) && here != 4 {
                    gone = Some(Screen::Marathon);
                }
                if controls::place(ui, "Paramètres", Icon::Gear, here == 5) && here != 5 {
                    gone = Some(Screen::Settings);
                }
            });
        });
        let Some(screen) = gone else { return };
        if self.writing() {
            self.wait(Wait::Screen(Box::new(screen)));
        } else if !matches!((&screen, &self.screen), (Screen::Courses, Screen::Courses)) {
            self.enter(screen);
        }
        ui.request_repaint();
    }

    /// Goes to one of the places of the bar, and reads it again.
    fn enter(&mut self, screen: Screen) {
        self.corrections.flush();
        match screen {
            Screen::Home => self.home.refresh(),
            Screen::Chat => self.chat.refresh(),
            Screen::Settings => self.settings.refresh(),
            Screen::Marathon => self.marathon.refresh(),
            Screen::Corrections => {
                self.corrections.close();
                self.corrections.refresh();
            }
            _ => {
                self.works.tidy();
                self.courses.refresh();
            }
        }
        self.screen = screen;
    }

    fn marathon(&mut self, ui: &mut Ui<'_>) {
        let animations = self.switches().animations;
        let Some(ocean) = &self.ocean else { return };
        if self.marathon.run().is_some() {
            self.marathon.play(ui, ocean, &mut self.pomodoro, animations);
        } else {
            self.marathon.show(ui, &mut self.pomodoro);
        }
        if std::mem::take(&mut self.marathon.to_the_ai) {
            self.open_mind();
            ui.clear_focus();
        }
    }

    /// The Pomodoro over the screens that have no place of their own for it, once it was started.
    fn timer(&mut self, ui: &mut Ui<'_>) {
        if self.pomodoro.started() || self.pomodoro.open() {
            // Over the column on the left, which never starts this high: on the right it would
            // cover the bars of a long question.
            let bar = if matches!(self.screen, Screen::Study(..)) { 0.0 } else { controls::BAR };
            ui.column().absolute().top(12).left(bar + 40.0).children(|ui| self.pomodoro.show(ui, true));
        }
    }

    /// The colour of the last answer, for the sea.
    fn light(&self) -> Option<(Color, f32)> {
        let light = match &self.screen {
            Screen::Study(study, _) => study.light(),
            Screen::Marathon => self.marathon.light(),
            _ => None,
        };
        light.filter(|_| self.switches().light)
    }

    /// Notes whether the person is there.
    fn watch(&mut self, ui: &Ui<'_>) {
        let input = ui.input();
        let moved = input.pointer != self.pointer;
        let typed = !input.keys.is_empty() || !input.text.is_empty();
        if moved || typed || input.down || input.pressed || input.scroll != 0.0 {
            (self.touched, self.pointer) = (Instant::now(), input.pointer);
        }
    }

    fn deck(&mut self, ui: &mut Ui<'_>) {
        let animations = self.switches().animations;
        let (Screen::Deck(deck), Some(ocean)) = (&mut self.screen, &self.ocean) else { return };
        let Some(choice) = deck.show(ui, ocean, animations) else { return };
        let (document, shuffle, origin) = (deck.document.id.clone(), deck.shuffle, deck.origin);
        match choice {
            Choice::Back => {
                self.back(origin);
                ui.clear_focus();
                ui.request_repaint();
            }
            Choice::Play(strategy) => self.ask(Ask::Open { document, strategy, shuffle }),
            Choice::Retry => self.ask(Ask::Deck(document)),
            Choice::Save => {
                let quiz = deck.quiz();
                let Some(rework) = &deck.rework else { return };
                let (items, version) = (rework.items().to_vec(), rework.version);
                self.ask(Ask::SaveCards { document, quiz, items, version });
            }
            Choice::Paper(to) => {
                let (name, text) = (display_name(&deck.document.name), deck.text().unwrap_or_default());
                let (title, text) = (name.to_string(), untitled(text, name).to_string());
                let note = description(&deck.document);
                self.ask(Ask::Paper { title, note, text, to });
            }
            Choice::Free(called) => {
                // Someone else may have changed it meanwhile.
                self.ask(Ask::Deck(document));
                self.resume(called);
                ui.clear_focus();
                ui.request_repaint();
            }
        }
    }

    fn playing(&mut self, ui: &mut Ui<'_>) {
        let animations = self.switches().animations;
        let (Screen::Study(study, deck), Some(ocean)) = (&mut self.screen, &self.ocean) else { return };
        let (exit, origin) = (study.show(ui, ocean, animations), deck.origin);
        if matches!(study, Play::Written(_)) {
            self.send_written();
        }
        let (Screen::Study(study, deck), Some(_)) = (&mut self.screen, &self.ocean) else { return };
        let (session, document, shuffle) =
            (study.session().id.clone(), deck.document.id.clone(), deck.shuffle);
        for action in study.take_actions() {
            if self.desk.is_some() {
                self.ask(Ask::Act { session: session.clone(), action });
            } else if action == Action::Finish
                && let Screen::Study(study, _) = &mut self.screen
            {
                let over = Session { status: "completed".into(), ..study.session().clone() };
                study.saved(&action, Ok(over));
            }
        }
        let strategy = match exit {
            Some(Exit::Restart) => Some(Strategy::Restart),
            Some(Exit::Reload) => Some(Strategy::Resume),
            Some(Exit::Mistakes) => Some(Strategy::Mistakes(session)),
            _ => None,
        };
        match exit {
            Some(Exit::Restart) if self.desk.is_none() => self.example(),
            // The example has no list to go back to.
            Some(Exit::Leave) if self.desk.is_some() && origin == Origin::Home => {
                self.back(origin);
                ui.clear_focus();
                ui.request_repaint();
            }
            Some(Exit::Leave) if self.desk.is_some() => {
                let screen = std::mem::replace(&mut self.screen, Screen::Courses);
                if let Screen::Study(_, deck) = screen {
                    self.ask(Ask::Deck(document));
                    let mut fresh = Deck::new(deck.document);
                    fresh.origin = origin;
                    self.screen = Screen::Deck(fresh);
                }
                ui.clear_focus();
                ui.request_repaint();
            }
            _ => {
                if let Some(strategy) = strategy
                    && !std::mem::replace(&mut self.opening, true)
                {
                    self.ask(Ask::Open { document, strategy, shuffle });
                }
            }
        }
    }

    /// What is on screen, for one page to follow another, and where what stays between them ends.
    fn page(&self) -> (Page, f32) {
        let (id, alone) = match &self.screen {
            Screen::Study(study, _) => (study.session().id.clone(), true),
            Screen::Deck(deck) => (deck.document.id.clone(), false),
            Screen::Marathon => (String::new(), self.marathon.run().is_some()),
            _ => (String::new(), false),
        };
        let page = (std::mem::discriminant(&self.screen), id, alone);
        let both = !alone && self.blur.page().is_none_or(|former| !former.2);
        (page, if both { controls::BAR } else { 0.0 })
    }

    fn declare(&mut self, ui: &mut Ui<'_>, marathon: bool) {
        if let Screen::Study(study, _) = &self.screen {
            ui.key(study.session().id.clone(), |ui| self.playing(ui));
            return self.timer(ui);
        }
        if marathon {
            return ui.key("marathon running", |ui| self.marathon(ui));
        }
        ui.row().fill().children(|ui| {
            self.places(ui);
            ui.column().w_fill().h_fill().children(|ui| match &self.screen {
                Screen::Home => ui.key("home", |ui| self.home(ui)),
                Screen::Chat => ui.key("chat", |ui| self.chat(ui)),
                Screen::Courses => ui.key("courses", |ui| self.courses(ui)),
                Screen::Corrections => ui.key("corrections", |ui| self.corrections(ui)),
                Screen::Deck(_) => ui.key("deck", |ui| self.deck(ui)),
                Screen::Marathon => ui.key("marathon", |ui| self.marathon(ui)),
                Screen::Settings => ui.key("settings", |ui| self.settings(ui)),
                Screen::Reader => ui.key("reader", |ui| self.reader(ui)),
                Screen::Study(..) => {}
            });
        });
        if !matches!(self.screen, Screen::Marathon) {
            self.timer(ui);
        }
        self.newer(ui);
    }

    /// Starts the looks for a newer version, once, for the app installed on real data.
    fn look_for_updates(&mut self, ui: &Ui<'_>) {
        if self.updates_tried {
            return;
        }
        let Some(place) = &self.place else { return };
        self.updates_tried = true;
        let told = |name: &str| {
            let named = place.settings.iter().rev().find(|(told, _)| *told == name);
            named.map(|(_, value)| value.clone()).or_else(|| std::env::var(name).ok())
        };
        if let Some(source) = crate::update::Source::find(told) {
            let updates = crate::update::Updates::start(source, ui.waker());
            self.settings.updates = Some(updates.clone());
            self.updates = Some(updates);
        }
    }

    /// A newer version fetched: a card at the foot of the window, which restarts into it.
    fn newer(&mut self, ui: &mut Ui<'_>) {
        let Some(updates) = &self.updates else { return };
        let crate::update::State::Ready(version) = updates.state() else { return };
        if self.newer_later.as_deref() == Some(version.as_str()) {
            return;
        }
        // Rises once: from 0 the first time it is drawn, then towards 1.
        let target = if self.newer_seen { 1.0 } else { 0.0 };
        self.newer_seen = true;
        let shown = if self.switches().animations { ui.animate("newer version", target) } else { 1.0 };
        if shown < 1.0 {
            ui.request_repaint();
        }
        match crate::newer::show(ui, &version, shown) {
            Some(crate::newer::Choice::Restart) => updates.restart(),
            // Still in « À propos », for when the person wants it.
            Some(crate::newer::Choice::Later) => self.newer_later = Some(version),
            None => return,
        }
        ui.request_repaint();
    }

    /// Deals the example again.
    fn example(&mut self) {
        self.screen = crate::sample::screen();
    }
}

impl App for QuickNote {
    /// Runs whatever the window does, even put away.
    fn update(&mut self, app: &mut AppControl<'_>) {
        if app.windows().is_empty() {
            return app.quit();
        }
        if self.closing {
            return app.quit();
        }
        self.waker.get_or_insert_with(|| app.waker());
        if let Some(place) = &self.place
            && let Some(every) = self.reminding.take()
        {
            self.tray = Tray::open(&place.profile, every, app.waker());
            self.settings.reminders.near_clock = self.tray.is_some();
        }
        if self.updates.as_ref().is_some_and(crate::update::Updates::take_restart) {
            // As when the window closes: what is being written is asked about first.
            if self.writing() {
                self.wait(Wait::Close);
            } else {
                return app.quit();
            }
        }
        self.listen();
        while let Some(signal) = self.tray.as_ref().and_then(Tray::next) {
            match self.follow(signal) {
                Some(Wish::Quit) => return app.quit(),
                Some(Wish::Show) => {
                    self.hiding = false;
                    self.touched = Instant::now();
                    app.focus_window(Window::MAIN);
                }
                None => {}
            }
        }
        if std::mem::take(&mut self.hiding) {
            app.hide_window(Window::MAIN);
        }
        // Nobody sees the sea: it waits. The window sets it going again when it is drawn.
        if (!app.is_window_visible(Window::MAIN) || app.is_window_minimized(Window::MAIN))
            && let Some(ocean) = &self.ocean
        {
            ocean.set_moving(false);
        }
    }

    fn close_requested(&mut self, _: Window) -> bool {
        // Near the clock, what is being written stays as it is.
        let stays = self.put_away();
        if !stays && self.writing() {
            self.wait(Wait::Close);
            if let Some(waker) = &self.waker {
                waker.wake();
            }
            return false;
        }
        if stays && let Some(waker) = &self.waker {
            waker.wake();
        }
        !stays
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        crate::update::settled();
        self.look_for_updates(ui);
        crate::skeleton::moving(self.switches().animations);
        crate::skeleton::awaited(self.place.is_some());
        ui.set_text_antialias(TextAntialias::Grayscale);
        self.open_desk(ui);
        self.hear(ui);
        self.watch(ui);
        let (now, (width, height)) = (ui.zoom(), ui.window_size());
        ui.set_zoom(look::zoom((width * now, height * now), now));
        self.room = ui.window_size().1;
        if std::mem::take(&mut self.moved) {
            ui.clear_focus();
        }
        let switches = self.switches();
        self.send();
        ui.set_theme(look::theme(switches.animations));
        let ocean = self.ocean.get_or_insert_with(|| Ocean::new(&self.photograph, ui.waker()));
        ocean.set_moving(switches.moving_sea(self.touched.elapsed()));
        if matches!(self.screen, Screen::Marathon) {
            self.marathon.go_on();
        }
        let marathon = matches!(self.screen, Screen::Marathon) && self.marathon.run().is_some();
        if !marathon && !matches!(self.screen, Screen::Study(..)) {
            ocean.set_card(None);
        }
        let sea = ocean.revision() << 8;

        // The light of a result moves in steps fine enough for the eye.
        let sea = sea | self.light().map_or(0, |(_, strength)| (strength * 127.0) as u64 + 1);
        ui.column().absolute().inset(0).children(|ui| {
            let sea = ui.custom_area(SEA, Sizing::FILL, Sizing::FILL).revision(sea);
            sea.opaque().pointer_events_none();
        });
        let (page, edge) = self.page();
        self.declare(ui, marathon);
        self.send();
        self.blur.show(ui, page, edge);
    }

    fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect) {
        let (light, room, animations) = (self.light(), self.room, self.switches().animations);
        let Some(ocean) = &mut self.ocean else { return };
        match (&mut self.screen, tag) {
            (_, SEA) => {
                ocean.paint(frame, rect, light);
                self.blur.behind(frame);
            }
            (_, tag) if blur::GLASS.contains(&tag) => self.blur.paint(tag, frame),
            (_, crate::newer::WATER) => crate::newer::paint(frame, rect),
            (Screen::Deck(deck), _) => deck.paint(tag, frame, rect),
            (Screen::Study(study, _), _) => study.paint(tag, frame, rect, ocean, animations),
            (Screen::Marathon, _) => self.marathon.paint(tag, frame, rect, ocean),
            (Screen::Chat, _) => self.chat.paint(tag, frame, rect, room),
            (Screen::Reader, _) => {
                if let Some(reader) = &mut self.reader {
                    reader.paint(tag, frame, rect, room);
                }
            }
            (Screen::Home | Screen::Courses | Screen::Corrections | Screen::Settings, _) => {}
        }
    }
}

impl Drop for QuickNote {
    /// A marathon under way is kept as it is when the window closes, before the server stops.
    fn drop(&mut self) {
        self.tray = None;
        self.marathon.stop();
        self.leave_written();
        self.corrections.flush();
        self.send();
    }
}
