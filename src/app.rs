//! The menu bar button: click to dictate, right-click for the menu.

use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::{CString, c_void};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use dispatch2::{_dispatch_source_type_signal, DispatchObject, DispatchQueue, DispatchSource, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSControlStateValueOff,
    NSControlStateValueOn, NSEventMask, NSEventModifierFlags, NSEventType, NSImage, NSMenu, NSMenuItem,
    NSPasteboard, NSPasteboardTypeString, NSStatusBar, NSStatusItem, NSVariableStatusItemLength, NSWorkspace,
    NSWorkspaceDidWakeNotification,
};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use objc2_foundation::{NSData, NSNotification, NSString, NSURL, NSUserDefaults, ns_string};

use crate::engine::{Language, resources};
use crate::hotkey::{self, Hotkey, Key, Registration};
use crate::worker::{self, Command, NO_SESSION, Reply};
use crate::{input_method, keyboard, login_item};

/// A hotkey held longer than this is push-to-talk: releasing it ends the dictation. A shorter press toggles.
const HOLD: Duration = Duration::from_millis(400);
/// 🌐 held for this long begins a dictation. A shorter press is left to macOS.
const GLOBE_HOLD: Duration = Duration::from_millis(250);
/// How often 🌐 is checked while it is held.
const GLOBE_CHECK: Duration = Duration::from_millis(25);
/// A dictation somebody forgot about ends by itself.
const LONGEST: Duration = Duration::from_secs(10 * 60);

/// A new keyboard is several devices, and they appear one after another.
const KEYBOARD_SETTLES: Duration = Duration::from_secs(1);

/// How many times, once a second, to check whether macOS has enabled the input method.
const ENABLING_CHECKS: u32 = 120;

// The bird from the app icon. Its beak is open while it listens.
const IDLE_ICON: &[u8] = include_bytes!("../resources/menubar/idle.svg");
const LISTENING_ICON: &[u8] = include_bytes!("../resources/menubar/listening.svg");
const TRANSCRIBING_ICON: &[u8] = include_bytes!("../resources/menubar/transcribing.svg");
const PROBLEM_ICON: &[u8] = include_bytes!("../resources/menubar/problem.svg");

const LANGUAGE_SETTING: &str = "language";
const HOTKEY_SETTING: &str = "hotkey";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// The microphone is being switched on.
    Starting,
    Listening,
    Transcribing,
}

/// 🌐 being held.
#[derive(Clone, Copy)]
struct GlobeHold {
    since: Instant,
    /// The dictation it has begun.
    session: Option<u64>,
}

struct Ivars {
    worker: Sender<Command>,
    status_item: OnceCell<Retained<NSStatusItem>>,
    state: Cell<State>,
    /// Counts dictations, to tell the current one from an earlier one.
    session: Cell<u64>,
    /// When the hotkey went down, if that press began the dictation and is still held.
    pressed: Cell<Option<Instant>>,
    /// 🌐 is held, and `watch_globe` is waiting for its release.
    globe_watched: Cell<bool>,
    /// A keyboard has just been connected and will get the mapping of 🎤 soon.
    new_keyboard: Cell<bool>,
    /// macOS lets the app type.
    can_type: Cell<bool>,
    /// How many more times to check whether it does; 0 if nothing is checking.
    checks_left: Cell<u32>,
    hotkey: RefCell<Option<Registration>>,
    /// Esc, taken from the other apps only while recording.
    escape: RefCell<Vec<Registration>>,
    problem: RefCell<Option<String>>,
    last_text: RefCell<String>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and App does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct App;

    unsafe impl NSObjectProtocol for App {}

    unsafe impl NSApplicationDelegate for App {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _: &NSNotification) {
            self.launch();
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _: &NSNotification) {
            keyboard::give_microphone_key_back();
            input_method::deselect();
            input_method::stop();
        }
    }

    impl App {
        #[unsafe(method(buttonClicked:))]
        fn button_clicked(&self, _: Option<&AnyObject>) {
            let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
            let wants_menu = event.is_some_and(|e| {
                e.r#type() == NSEventType::RightMouseUp || e.modifierFlags().contains(NSEventModifierFlags::Control)
            });
            if wants_menu {
                self.show_menu();
            } else if self.ivars().can_type.get() || self.is_recording() {
                self.toggle();
            } else {
                self.enable_typing();
            }
        }

        #[unsafe(method(chooseLanguage:))]
        fn choose_language(&self, item: &NSMenuItem) {
            let language = Language::ALL[item.tag() as usize];
            save(LANGUAGE_SETTING, language.code());
        }

        #[unsafe(method(chooseHotkey:))]
        fn choose_hotkey(&self, item: &NSMenuItem) {
            let hotkey = Hotkey::ALL[item.tag() as usize];
            save(HOTKEY_SETTING, hotkey.code());
            self.use_hotkey(hotkey);
        }

        #[unsafe(method(copyLast:))]
        fn copy_last(&self, _: Option<&AnyObject>) {
            copy(&self.ivars().last_text.borrow());
        }

        #[unsafe(method(openMicrophone:))]
        fn open_microphone(&self, _: Option<&AnyObject>) {
            let url = ns_string!("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone");
            if let Some(url) = NSURL::URLWithString(url) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }

        /// Keyboards forget the mapping of 🎤 when they reconnect.
        #[unsafe(method(didWake:))]
        fn did_wake(&self, _: &NSNotification) {
            retake_microphone_key();
        }

        #[unsafe(method(toggleLoginItem:))]
        fn toggle_login_item(&self, _: Option<&AnyObject>) {
            if let Err(e) = login_item::toggle() {
                self.set_problem(Some(format!("Запуск при входе не переключился: {e}")));
            }
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _: Option<&AnyObject>) {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }
    }
);

impl App {
    fn new(mtm: MainThreadMarker) -> Retained<App> {
        let this = App::alloc(mtm).set_ivars(Ivars {
            worker: worker::spawn(|session, reply| on_main(move |app| app.replied(session, reply))),
            status_item: OnceCell::new(),
            state: Cell::new(State::Idle),
            session: Cell::new(NO_SESSION),
            pressed: Cell::new(None),
            globe_watched: Cell::new(false),
            new_keyboard: Cell::new(false),
            can_type: Cell::new(false),
            checks_left: Cell::new(0),
            hotkey: RefCell::new(None),
            escape: RefCell::new(Vec::new()),
            problem: RefCell::new(None),
            last_text: RefCell::new(String::new()),
        });
        unsafe { msg_send![super(this), init] }
    }

    fn launch(&self) {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(self.mtm()) {
            unsafe {
                button.setTarget(Some(self));
                button.setAction(Some(sel!(buttonClicked:)));
            }
            button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
        }
        self.ivars().status_item.set(item).ok();
        self.refresh();

        // First of all, because version 0.1.0 may still be running and holding the keys.
        let installed = input_method::install();
        hotkey::listen(|key| on_main(move |app| app.key(key)));
        keyboard::watch(|| with_app(App::keyboard_connected));
        self.use_hotkey(chosen_hotkey());
        self.keyboard_connected(); // one may have appeared just before the app started
        match installed {
            Ok(()) => self.enable_typing(),
            Err(e) => self.set_problem(Some(format!("Метод ввода не установился: {e}"))),
        }
        request_microphone();
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        unsafe { center.addObserver_selector_name_object(self, sel!(didWake:), Some(NSWorkspaceDidWakeNotification), None) };
    }

    fn enable_typing(&self) {
        if input_method::select() {
            self.typing_enabled();
        } else if input_method::enable() {
            // Another click only prolongs the waiting.
            if self.ivars().checks_left.replace(ENABLING_CHECKS) == 0 {
                self.wait_until_enabled();
            }
        } else {
            self.set_problem(Some("macOS не включает метод ввода Dictiny".into()));
        }
    }

    /// macOS enables an input method a moment later, or once the user agrees.
    fn wait_until_enabled(&self) {
        later(Duration::from_secs(1), move |_| {
            // Not here: the interface would wait for the new process.
            thread::spawn(move || {
                let selected = input_method::select_in_new_process();
                on_main(move |app| {
                    let left = if selected { 0 } else { app.ivars().checks_left.get().saturating_sub(1) };
                    app.ivars().checks_left.set(left);
                    if selected {
                        app.typing_enabled();
                    } else if left > 0 {
                        app.wait_until_enabled();
                    }
                });
            });
        });
    }

    fn typing_enabled(&self) {
        self.ivars().can_type.set(true);
        self.refresh();
    }

    fn use_hotkey(&self, hotkey: Hotkey) {
        if hotkey == Hotkey::Dictation {
            keyboard::take_microphone_key();
        } else {
            keyboard::give_microphone_key_back();
        }
        let ivars = self.ivars();
        ivars.hotkey.replace(None); // the old one goes first: it may be the same key
        ivars.hotkey.replace(hotkey::register(hotkey));
        let failed = ivars.hotkey.borrow().is_none();
        self.set_problem(failed.then(|| format!("Клавиша {} занята", hotkey.title())));
    }

    fn keyboard_connected(&self) {
        if !self.ivars().new_keyboard.replace(true) {
            later(KEYBOARD_SETTLES, |app| {
                app.ivars().new_keyboard.set(false);
                retake_microphone_key();
            });
        }
    }

    // Dictation

    fn key(&self, key: Key) {
        let ivars = self.ivars();
        match key {
            Key::Down => {
                let was_idle = ivars.state.get() == State::Idle;
                self.toggle();
                ivars.pressed.set(was_idle.then(Instant::now));
            }
            Key::Up => {
                if ivars.pressed.take().is_some_and(|since| since.elapsed() >= HOLD) {
                    self.finish();
                }
            }
            Key::GlobeDown => self.globe_down(),
            Key::Escape => self.cancel(),
        }
    }

    fn globe_down(&self) {
        if !self.ivars().globe_watched.replace(true) {
            self.watch_globe(GlobeHold { since: Instant::now(), session: None });
        }
    }

    /// Checks 🌐 until it is released. An event about that wouldn't be enough: it doesn't come while our menu is open.
    fn watch_globe(&self, hold: GlobeHold) {
        later(GLOBE_CHECK, move |app| match app.globe_still_held(hold) {
            Some(hold) => app.watch_globe(hold),
            None => app.ivars().globe_watched.set(false),
        });
    }

    /// Nothing if there is no reason to watch 🌐 any longer.
    fn globe_still_held(&self, mut hold: GlobeHold) -> Option<GlobeHold> {
        let ivars = self.ivars();
        // Esc and a click on the icon may have ended our dictation, and a click may have begun another.
        let ours = hold.session == Some(ivars.session.get());
        if !hotkey::globe_is_down() {
            if ours {
                self.finish();
            }
            return None;
        }
        // With another key it is a shortcut, such as fn ↓.
        if hotkey::another_key_is_down() || (hold.session.is_none() && hotkey::modifier_is_down()) {
            if ours {
                self.cancel();
            }
            return None;
        }
        // The previous dictation may still be being recognized; then this one waits for it.
        if hold.session.is_none() && hold.since.elapsed() >= GLOBE_HOLD && ivars.state.get() == State::Idle {
            self.start();
            if !self.is_recording() {
                return None;
            }
            hold.session = Some(ivars.session.get());
        }
        Some(hold)
    }

    fn toggle(&self) {
        match self.ivars().state.get() {
            State::Idle => self.start(),
            State::Starting | State::Listening => self.finish(),
            State::Transcribing => {}
        }
    }

    fn start(&self) {
        match microphone_access() {
            AVAuthorizationStatus::Authorized => {}
            AVAuthorizationStatus::NotDetermined => return request_microphone(),
            _ => return self.set_problem(Some("Нет доступа к микрофону".into())),
        }
        self.set_problem(None);
        self.set_state(State::Starting);
        let session = self.ivars().session.get() + 1;
        self.ivars().session.set(session);
        self.send(Command::Start(session));

        later(worker::SWITCHING_ON, move |app| {
            if app.ivars().session.get() == session && app.ivars().state.get() == State::Starting {
                app.send(Command::Restart(session));
            }
        });
        later(LONGEST, move |app| {
            if app.ivars().session.get() == session {
                app.finish();
            }
        });
    }

    fn finish(&self) {
        if self.is_recording() {
            self.set_state(State::Transcribing);
            self.send(Command::Finish(chosen_language()));
        }
    }

    fn cancel(&self) {
        if self.is_recording() {
            self.set_state(State::Idle);
            self.send(Command::Cancel);
        }
    }

    fn replied(&self, session: u64, reply: Reply) {
        // A cancelled dictation may still reply when the next one has begun.
        if session != self.ivars().session.get() {
            return;
        }
        match reply {
            Reply::Listening => {
                if self.ivars().state.get() == State::Starting {
                    self.set_state(State::Listening);
                }
            }
            Reply::MicrophoneLost => {
                if self.is_recording() {
                    self.finish();
                    self.set_problem(Some("Микрофон отключился".into()));
                }
            }
            Reply::Text(text) => {
                self.set_state(State::Idle);
                if !text.is_empty() {
                    self.insert(text);
                }
            }
            Reply::Failed(problem) => {
                self.set_state(State::Idle);
                self.set_problem(Some(problem));
            }
        }
    }

    fn insert(&self, text: String) {
        // The space keeps the next dictation from sticking to this one.
        let problem = match input_method::insert(&format!("{text} ")) {
            Ok(true) => None,
            Ok(false) => Some("Нет поля для ввода, текст в буфере обмена"),
            Err(e) => {
                eprintln!("the input method doesn't answer: {e}");
                input_method::select(); // starts it again for the next time
                Some("Метод ввода не ответил, текст в буфере обмена")
            }
        };
        if let Some(problem) = problem {
            copy(&text);
            self.set_problem(Some(problem.into()));
        }
        self.ivars().last_text.replace(text);
    }

    fn is_recording(&self) -> bool {
        matches!(self.ivars().state.get(), State::Starting | State::Listening)
    }

    fn send(&self, command: Command) {
        if self.ivars().worker.send(command).is_err() {
            self.set_state(State::Idle);
            self.set_problem(Some("Распознавание остановилось, перезапустите приложение".into()));
        }
    }

    // Interface

    fn set_state(&self, state: State) {
        self.ivars().state.set(state);
        let mut escape = self.ivars().escape.borrow_mut();
        if !self.is_recording() {
            escape.clear();
        } else if escape.is_empty() {
            // Not while the old registration is alive: the second one would fail.
            *escape = hotkey::register_escape();
        }
        drop(escape);
        self.refresh();
    }

    fn set_problem(&self, problem: Option<String>) {
        self.ivars().problem.replace(problem);
        self.refresh();
    }

    fn refresh(&self) {
        let ivars = self.ivars();
        let Some(button) = ivars.status_item.get().and_then(|item| item.button(self.mtm())) else { return };
        let hint = format!("Диктовка: {}", chosen_hotkey().title());
        let problem = ivars.problem.borrow();
        let (icon, tooltip) = match ivars.state.get() {
            State::Idle if problem.is_some() => (PROBLEM_ICON, problem.as_deref().unwrap_or_default()),
            State::Idle if !ivars.can_type.get() => (PROBLEM_ICON, "Жду, пока macOS разрешит метод ввода Dictiny. Нажмите, чтобы спросить ещё раз"),
            State::Idle => (IDLE_ICON, hint.as_str()),
            State::Starting => (IDLE_ICON, "Включаю микрофон…"),
            State::Listening => (LISTENING_ICON, "Слушаю. Esc отменяет"),
            State::Transcribing => (TRANSCRIBING_ICON, "Распознаю…"),
        };
        let tooltip = NSString::from_str(tooltip);
        let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(icon));
        if let Some(image) = &image {
            // The menu bar paints a template black or white. The listening icon keeps its own red.
            image.setTemplate(ivars.state.get() != State::Listening);
            image.setAccessibilityDescription(Some(&tooltip));
        }
        button.setImage(image.as_deref());
        button.setToolTip(Some(&tooltip));
        button.setAppearsDisabled(ivars.state.get() == State::Starting);
    }

    fn show_menu(&self) {
        let Some(item) = self.ivars().status_item.get() else { return };
        // With a menu attached, any click would open it; so it's there only while it is open.
        item.setMenu(Some(&self.menu()));
        if let Some(button) = item.button(self.mtm()) {
            unsafe { button.performClick(None) };
        }
        item.setMenu(None);
    }

    fn menu(&self) -> Retained<NSMenu> {
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);

        if let Some(problem) = &*self.ivars().problem.borrow() {
            self.add(&menu, problem, None);
        }
        if !matches!(microphone_access(), AVAuthorizationStatus::Authorized | AVAuthorizationStatus::NotDetermined) {
            self.add(&menu, "Разрешить микрофон…", Some(sel!(openMicrophone:)));
        }
        if !self.ivars().last_text.borrow().is_empty() {
            self.add(&menu, "Скопировать последний текст", Some(sel!(copyLast:)));
        }
        if menu.numberOfItems() > 0 {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }

        menu.addItem(&NSMenuItem::sectionHeaderWithTitle(ns_string!("Язык"), mtm));
        for (tag, language) in Language::ALL.into_iter().enumerate() {
            let item = self.add(&menu, language.title(), Some(sel!(chooseLanguage:)));
            item.setTag(tag as isize);
            check(&item, language == chosen_language());
        }
        menu.addItem(&NSMenuItem::sectionHeaderWithTitle(ns_string!("Клавиша"), mtm));
        for (tag, hotkey) in Hotkey::ALL.into_iter().enumerate() {
            let item = self.add(&menu, hotkey.title(), Some(sel!(chooseHotkey:)));
            item.setTag(tag as isize);
            check(&item, hotkey == chosen_hotkey());
        }

        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let item = self.add(&menu, "Запускать при входе", Some(sel!(toggleLoginItem:)));
        check(&item, login_item::is_on());
        self.add(&menu, "Выйти", Some(sel!(quit:)));
        menu
    }

    /// Without an action the item is a grey line of text.
    fn add(&self, menu: &NSMenu, title: &str, action: Option<Sel>) -> Retained<NSMenuItem> {
        let item = unsafe { menu.addItemWithTitle_action_keyEquivalent(&NSString::from_str(title), action, ns_string!("")) };
        unsafe { item.setTarget(Some(self)) };
        item
    }
}

fn check(item: &NSMenuItem, on: bool) {
    item.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
}

// Settings

fn save(setting: &str, code: &str) {
    let (key, value) = (NSString::from_str(setting), NSString::from_str(code));
    unsafe { NSUserDefaults::standardUserDefaults().setObject_forKey(Some(&value), &key) };
}

fn saved(setting: &str) -> Option<String> {
    Some(NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str(setting))?.to_string())
}

fn chosen_language() -> Language {
    saved(LANGUAGE_SETTING).and_then(|code| Language::from_code(&code)).unwrap_or(Language::Auto)
}

fn chosen_hotkey() -> Hotkey {
    saved(HOTKEY_SETTING).and_then(|code| Hotkey::from_code(&code)).unwrap_or(Hotkey::Dictation)
}

/// Keyboards that have reconnected don't have the mapping.
fn retake_microphone_key() {
    if chosen_hotkey() == Hotkey::Dictation {
        keyboard::take_microphone_key();
    }
}

fn copy(text: &str) {
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    pasteboard.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
}

// The microphone permission

fn microphone_access() -> AVAuthorizationStatus {
    match unsafe { AVMediaTypeAudio } {
        Some(audio) => unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) },
        None => AVAuthorizationStatus::Denied,
    }
}

fn request_microphone() {
    if let Some(audio) = unsafe { AVMediaTypeAudio } {
        let answered = block2::RcBlock::new(|_granted: Bool| {});
        unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &answered) };
    }
}

// Running

thread_local! {
    /// The app, on the main thread; nothing on the others.
    static APP: OnceCell<Retained<App>> = const { OnceCell::new() };
}

fn with_app(work: impl FnOnce(&App)) {
    APP.with(|app| app.get().map(|app| work(app)));
}

fn on_main(work: impl FnOnce(&App) + Send + 'static) {
    DispatchQueue::main().exec_async(move || with_app(work));
}

fn later(delay: Duration, work: impl FnOnce(&App) + Send + 'static) {
    if let Ok(when) = DispatchTime::try_from(delay) {
        let _ = DispatchQueue::main().after(when, move || with_app(work));
    }
}

/// The app is started from the disk image, or macOS runs a temporary copy of it, as it does until a downloaded app is
/// moved. It would be gone after a restart, so starting at login wouldn't work.
fn is_on_read_only_disk() -> bool {
    let Ok(app) = CString::new(resources().as_os_str().as_bytes()) else { return false };
    let mut disk = MaybeUninit::<libc::statfs>::uninit();
    unsafe { libc::statfs(app.as_ptr(), disk.as_mut_ptr()) == 0 && disk.assume_init().f_flags & libc::MNT_RDONLY as u32 != 0 }
}

/// Quits properly on SIGTERM, which `scripts/install.sh` and newer versions send: 🎤 has to be given back.
fn quit_when_terminated() {
    extern "C" fn ignore(_: libc::c_int) {}
    extern "C" fn terminate(_: *mut c_void) {
        if let Some(mtm) = MainThreadMarker::new() {
            NSApplication::sharedApplication(mtm).terminate(None);
        }
    }
    unsafe {
        // Or it would kill the app at once. Not SIG_IGN: the processes the app starts would inherit it.
        libc::signal(libc::SIGTERM, ignore as extern "C" fn(libc::c_int) as libc::sighandler_t);
        let signal = (&raw const _dispatch_source_type_signal).cast_mut();
        let source = DispatchSource::new(signal, libc::SIGTERM as usize, 0, Some(DispatchQueue::main()));
        source.set_event_handler_f(terminate);
        source.activate();
        std::mem::forget(source); // it works for as long as the app does
    }
}

pub fn run() {
    let mtm = MainThreadMarker::new().expect("not on the main thread");
    let application = NSApplication::sharedApplication(mtm);
    application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    if is_on_read_only_disk() {
        let alert = NSAlert::new(mtm);
        alert.setMessageText(ns_string!("Перенесите Dictiny в «Программы»"));
        alert.setInformativeText(ns_string!("Потом откройте его оттуда."));
        application.activate();
        alert.runModal();
        return;
    }
    // Settings made in version 0.1.0.
    NSUserDefaults::standardUserDefaults().addSuiteNamed(&NSString::from_str(input_method::IDENTIFIER));
    let app = App::new(mtm);
    application.setDelegate(Some(ProtocolObject::from_ref(&*app)));
    APP.with(|cell| cell.set(app).ok());
    quit_when_terminated();
    application.run();
}
