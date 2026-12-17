//! QuickNote near the clock: its icon, its menu, and the notifications Windows shows for it. They
//! have their own thread, since the window may be hidden or put away when the time comes.

/// What the person did near the clock, or what it is time for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Time to see whether there is something to remind.
    Check,
    /// The icon was clicked, or QuickNote was started again.
    Open,
    /// The notification was clicked.
    Reminder,
    Quit,
}

/// The last hour in which the server still gives the reminder of the day.
const LAST: i8 = 21;

/// Someone already in QuickNote needs no reminder. Over a game, a film or a locked screen it would
/// not be seen, so it waits, but not past the day: Windows then keeps it with the others.
fn timely(here: bool, seen: bool, hour: i8) -> bool {
    !here && (seen || hour >= LAST)
}

/// The longest title and text Windows shows, in its own letters.
const TITLE: usize = 63;
const TEXT: usize = 255;

/// The text, cut to this many UTF-16 letters. Of `matière : 3 cartes`, the subject is cut.
fn fit(text: &str, room: usize) -> String {
    let long = |text: &str| text.encode_utf16().count();
    if long(text) <= room {
        return text.into();
    }
    let (start, end) = match text.rfind(" : ") {
        Some(at) if long(&text[at..]) < room / 2 => text.split_at(at),
        _ => (text, ""),
    };
    let mut kept = start.to_string();
    while long(&kept) + 1 + long(end) > room {
        kept.pop();
    }
    format!("{}…{end}", kept.trim_end())
}

#[cfg(windows)]
pub use windows::{Tray, raise};

#[cfg(windows)]
mod windows {
    use std::cell::{Cell, RefCell};
    use std::path::Path;
    use std::ptr::{null, null_mut, without_provenance};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::JoinHandle;
    use std::time::Duration;

    use cpui::Waker;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_LARGE_ICON, NIIF_USER, NIM_ADD,
        NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONUSERCLICK, NIN_SELECT, NINF_KEY,
        NOTIFYICON_VERSION_4, NOTIFYICONDATAW, QUNS_ACCEPTS_NOTIFICATIONS, SHQueryUserNotificationState,
        Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
        DestroyWindow, DispatchMessageW, FindWindowW, GetForegroundWindow, GetMessageW, GetSystemMetrics,
        GetWindowThreadProcessId, HICON, IDI_APPLICATION, IMAGE_ICON, IsIconic, IsWindowVisible, KillTimer,
        LR_SHARED, LoadIconW, LoadImageW, MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
        RegisterWindowMessageW, SM_CXICON, SM_CXSMICON, SetForegroundWindow, SetTimer, TPM_BOTTOMALIGN,
        TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
        WM_NULL, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    use super::{Signal, TEXT, TITLE, fit, timely};

    /// The name of the hidden window's kind. Its title is the folder it is open on.
    const CLASS: &str = "QuickNote.Native.Tray";
    /// What the hidden window is told: look at what is wanted, something happened to the icon, and
    /// somebody started QuickNote again.
    const LOOK: u32 = WM_APP + 1;
    const ICON: u32 = WM_APP + 2;
    const AGAIN: u32 = WM_APP + 3;
    /// The timers: what there is to remind, and coming to the front.
    const CHECK: usize = 1;
    const COME: usize = 2;
    /// For about two seconds: the notification takes one to close.
    const TRIES: u32 = 30;
    const OPEN: usize = 1;
    const QUIT: usize = 2;

    /// What the window wants of the icon.
    #[derive(Default)]
    struct Wanted {
        /// The icon stays, even with nothing to say.
        stay: bool,
        say: Option<(String, String)>,
    }

    /// What the thread of the icon knows.
    struct Desk {
        wanted: Arc<Mutex<Wanted>>,
        tell: Sender<Signal>,
        waker: Waker,
        shown: bool,
        /// Said by Windows to every window when its bar starts again, without any icon.
        restarted: u32,
    }

    thread_local! {
        static DESK: RefCell<Option<Desk>> = const { RefCell::new(None) };
        /// How many times are left to see that QuickNote is in front.
        static COMING: Cell<u32> = const { Cell::new(0) };
    }

    pub struct Tray {
        /// The hidden window, which only its thread touches: others post to it.
        window: isize,
        wanted: Arc<Mutex<Wanted>>,
        signals: Receiver<Signal>,
        thread: Option<JoinHandle<()>>,
    }

    impl Tray {
        /// Nothing shows yet. `None` when Windows refuses, and QuickNote does without.
        pub fn open(folder: &Path, every: Duration, waker: Waker) -> Option<Tray> {
            let wanted = Arc::new(Mutex::new(Wanted::default()));
            let (tell, signals) = channel();
            let (ready, opened) = channel();
            let desk = Desk { wanted: wanted.clone(), tell, waker, shown: false, restarted: 0 };
            let name = named(folder);
            let thread = std::thread::Builder::new().name("rappels".into());
            let thread = thread.spawn(move || run(desk, &name, every, &ready)).ok()?;
            let window = opened.recv().ok()?;
            Some(Tray { window, wanted, signals, thread: Some(thread) })
        }

        pub fn next(&self) -> Option<Signal> {
            self.signals.try_recv().ok()
        }

        /// Keeps the icon near the clock, or only for as long as it has something to say.
        pub fn stay(&self, stay: bool) {
            let mut wanted = self.wanted.lock().unwrap_or_else(PoisonError::into_inner);
            if std::mem::replace(&mut wanted.stay, stay) != stay {
                self.post(LOOK);
            }
        }

        pub fn say(&self, title: &str, text: &str) {
            let mut wanted = self.wanted.lock().unwrap_or_else(PoisonError::into_inner);
            wanted.say = Some((fit(title, TITLE), fit(text, TEXT)));
            self.post(LOOK);
        }

        fn post(&self, message: u32) {
            // SAFETY: posting to a window that is gone only fails.
            unsafe { PostMessageW(self.window as HWND, message, 0, 0) };
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            self.post(WM_CLOSE);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// Brings back the QuickNote already open on this folder, if there is one.
    pub fn raise(folder: &Path) -> bool {
        let (class, name) = (wide(CLASS), named(folder));
        // SAFETY: both names end with a zero, and the window is only asked for its process and posted to.
        unsafe {
            let window = FindWindowW(class.as_ptr(), name.as_ptr());
            if window.is_null() {
                return false;
            }
            let mut process = 0;
            GetWindowThreadProcessId(window, &mut process);
            // It was this start the person clicked on: the other one may come to the front instead.
            AllowSetForegroundWindow(process);
            PostMessageW(window, AGAIN, 0, 0) != 0
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// The same name for a folder, whatever way it is written.
    fn named(folder: &Path) -> Vec<u16> {
        let folder = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
        wide(&folder.to_string_lossy().to_lowercase())
    }

    fn run(mut desk: Desk, name: &[u16], every: Duration, ready: &Sender<isize>) {
        let class = wide(CLASS);
        // SAFETY: the class and the window belong to this thread, which answers their messages until the
        // window is gone. Every name ends with a zero and outlives the call that reads it.
        unsafe {
            let program = GetModuleHandleW(null());
            let kind = WNDCLASSW {
                lpfnWndProc: Some(hear),
                hInstance: program,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            // Refused when this program already did it, and it is then the same.
            RegisterClassW(&kind);
            desk.restarted = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
            // Never shown, but a true window: those that are not do not hear the bar start again.
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                name.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                program,
                null(),
            );
            if window.is_null() {
                return;
            }
            DESK.set(Some(desk));
            SetTimer(window, CHECK, every.as_millis().clamp(10, i32::MAX as u128) as u32, None);
            let _ = ready.send(window as isize);
            let mut message: MSG = std::mem::zeroed();
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                DispatchMessageW(&message);
            }
        }
        DESK.set(None);
    }

    fn tell(signal: Signal) {
        DESK.with_borrow(|desk| {
            if let Some(desk) = desk {
                let _ = desk.tell.send(signal);
                desk.waker.wake();
            }
        });
    }

    /// Whether the person is in QuickNote.
    fn here() -> bool {
        let mut process = 0;
        // SAFETY: the process is written where it is told to, and a window that is gone has none.
        unsafe {
            // A window put away may still be the one in front for Windows, when nothing took its place.
            let front = GetForegroundWindow();
            GetWindowThreadProcessId(front, &mut process);
            process == std::process::id() && IsIconic(front) == 0 && IsWindowVisible(front) != 0
        }
    }

    /// Brings QuickNote to the front, and sees that it stays there: once its notification closes,
    /// Windows gives the front back to whatever had it before.
    unsafe fn come(window: HWND, signal: Signal) {
        COMING.set(TRIES);
        unsafe { SetTimer(window, COME, 60, None) };
        tell(signal);
    }

    unsafe fn insist(window: HWND) {
        let left = COMING.get();
        COMING.set(left.saturating_sub(1));
        if left == 0 {
            unsafe { KillTimer(window, COME) };
        } else if !here() {
            tell(Signal::Open);
        }
    }

    /// Whether a notification would be seen now.
    fn welcome() -> bool {
        let mut state = 0;
        // SAFETY: writes one number where it is told to.
        unsafe {
            let known = SHQueryUserNotificationState(&mut state) >= 0;
            let seen = !known || state == QUNS_ACCEPTS_NOTIFICATIONS;
            timely(here(), seen, jiff::Zoned::now().hour())
        }
    }

    /// The icon of the program, or the one of any program for the tests, which have none.
    unsafe fn icon(size: i32) -> HICON {
        unsafe {
            let own = LoadImageW(
                GetModuleHandleW(null()),
                without_provenance(1),
                IMAGE_ICON,
                size,
                size,
                LR_SHARED,
            );
            if own.is_null() { LoadIconW(null_mut(), IDI_APPLICATION) } else { own }
        }
    }

    unsafe fn about(window: HWND) -> NOTIFYICONDATAW {
        unsafe {
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            (data.hWnd, data.uID) = (window, 1);
            data
        }
    }

    fn copy(text: &str, into: &mut [u16]) {
        // The last one stays a zero.
        let room = into.len() - 1;
        for (to, from) in into[..room].iter_mut().zip(text.encode_utf16()) {
            *to = from;
        }
    }

    unsafe fn show(window: HWND) -> bool {
        unsafe {
            let mut data = about(window);
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
            data.uCallbackMessage = ICON;
            data.hIcon = icon(GetSystemMetrics(SM_CXSMICON));
            copy("QuickNote", &mut data.szTip);
            let shown = Shell_NotifyIconW(NIM_ADD, &data) != 0;
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            shown && Shell_NotifyIconW(NIM_SETVERSION, &data) != 0
        }
    }

    /// Does what the window wants of the icon.
    unsafe fn look(window: HWND) {
        DESK.with_borrow_mut(|desk| {
            let Some(desk) = desk else { return };
            let mut wanted = desk.wanted.lock().unwrap_or_else(PoisonError::into_inner);
            let say = wanted.say.take();
            unsafe {
                if !desk.shown && (wanted.stay || say.is_some()) {
                    desk.shown = show(window);
                }
                if let Some((title, text)) = say {
                    let mut data = about(window);
                    data.uFlags = NIF_INFO;
                    data.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
                    data.hBalloonIcon = icon(GetSystemMetrics(SM_CXICON));
                    copy(&title, &mut data.szInfoTitle);
                    copy(&text, &mut data.szInfo);
                    // The icon then stays: without it, Windows takes the notification back.
                    Shell_NotifyIconW(NIM_MODIFY, &data);
                } else if desk.shown && !wanted.stay {
                    Shell_NotifyIconW(NIM_DELETE, &about(window));
                    desk.shown = false;
                }
            }
        });
    }

    unsafe fn menu(window: HWND, (x, y): (i32, i32)) {
        let (open, quit) = (wide("Ouvrir QuickNote"), wide("Quitter QuickNote"));
        unsafe {
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, OPEN, open.as_ptr());
            AppendMenuW(menu, MF_STRING, QUIT, quit.as_ptr());
            // Without both of these the menu stays when the person clicks elsewhere.
            SetForegroundWindow(window);
            let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
            let chosen = TrackPopupMenu(menu, flags, x, y, 0, window, null());
            PostMessageW(window, WM_NULL, 0, 0);
            DestroyMenu(menu);
            match chosen as usize {
                OPEN => come(window, Signal::Open),
                QUIT => tell(Signal::Quit),
                _ => {}
            }
        }
    }

    unsafe extern "system" fn hear(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        // SAFETY: called by Windows on the thread of the window, with its own arguments.
        unsafe {
            match message {
                WM_TIMER if wparam == COME => insist(window),
                WM_TIMER if welcome() => tell(Signal::Check),
                WM_TIMER => {}
                LOOK => look(window),
                AGAIN => come(window, Signal::Open),
                ICON => match (lparam & 0xffff) as u32 {
                    NIN_BALLOONUSERCLICK => {
                        // Said and read: the icon goes, unless it stays anyway.
                        look(window);
                        come(window, Signal::Reminder);
                    }
                    NIN_SELECT => come(window, Signal::Open),
                    event if event == NIN_SELECT | NINF_KEY => come(window, Signal::Open),
                    WM_CONTEXTMENU => {
                        let part = |at: usize| i32::from((wparam >> at) as u16 as i16);
                        menu(window, (part(0), part(16)));
                    }
                    _ => {}
                },
                WM_CLOSE => {
                    DestroyWindow(window);
                }
                WM_DESTROY => {
                    Shell_NotifyIconW(NIM_DELETE, &about(window));
                    PostQuitMessage(0);
                }
                _ => {
                    let again = DESK.with_borrow_mut(|desk| {
                        let desk = desk.as_mut().filter(|desk| desk.restarted == message);
                        desk.is_some_and(|desk| std::mem::take(&mut desk.shown))
                    });
                    if again {
                        let shown = show(window);
                        DESK.with_borrow_mut(|desk| desk.iter_mut().for_each(|desk| desk.shown = shown));
                    }
                    return DefWindowProcW(window, message, wparam, lparam);
                }
            }
        }
        0
    }
}

/// Elsewhere, there is nothing near the clock yet.
#[cfg(not(windows))]
pub enum Tray {}

#[cfg(not(windows))]
impl Tray {
    pub fn open(_: &std::path::Path, _: std::time::Duration, _: cpui::Waker) -> Option<Tray> {
        None
    }

    pub fn next(&self) -> Option<Signal> {
        match *self {}
    }

    pub fn stay(&self, _: bool) {
        match *self {}
    }

    pub fn say(&self, _: &str, _: &str) {
        match *self {}
    }
}

#[cfg(not(windows))]
pub fn raise(_: &std::path::Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_puts_the_reminder_off_but_not_to_another_day() {
        assert!(timely(false, true, 18));
        assert!(!timely(false, false, 18) && !timely(false, false, 20));
        assert!(timely(false, false, 21));
        assert!(!timely(true, true, 18) && !timely(true, false, 21), "never to someone in QuickNote");
    }

    #[test]
    fn a_long_subject_leaves_room_for_what_there_is_to_do() {
        assert_eq!(fit("Maths : 3 cartes à revoir", TITLE), "Maths : 3 cartes à revoir");
        let long = "Histoire-géographie, géopolitique et sciences politiques : 12 cartes à revoir";
        let cut = fit(long, TITLE);
        assert!(
            cut.starts_with("Histoire-géographie, géo") && cut.ends_with("… : 12 cartes à revoir"),
            "{cut}"
        );
        assert!(cut.encode_utf16().count() <= TITLE);
        let emoji = fit(&"🌊".repeat(200), TEXT);
        assert!(emoji.ends_with("🌊…") && emoji.encode_utf16().count() <= TEXT);
    }
}
