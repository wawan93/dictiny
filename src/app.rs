//! The menu bar button: click to dictate, right-click for the menu.

use std::cell::{Cell, OnceCell, RefCell};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSColor, NSControlStateValueOff,
    NSControlStateValueOn, NSEventMask, NSEventModifierFlags, NSEventType, NSImage, NSImageSymbolConfiguration, NSMenu, NSMenuItem,
    NSPasteboard, NSPasteboardTypeString, NSStatusBar, NSStatusItem, NSVariableStatusItemLength, NSWorkspace,
    NSWorkspaceDidWakeNotification,
};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use objc2_foundation::{NSArray, NSNotification, NSString, NSURL, NSUserDefaults, ns_string};
use objc2_input_method_kit::IMKServer;

use crate::engine::Language;
use crate::hotkey::{self, Hotkey, Key, Registration};
use crate::worker::{self, Command, Reply};
use crate::{input_method, keyboard};

/// A hotkey held longer than this is push-to-talk: releasing it ends the dictation. A shorter press toggles.
const HOLD: Duration = Duration::from_millis(400);
/// A dictation somebody forgot about ends by itself.
const LONGEST: Duration = Duration::from_secs(10 * 60);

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

struct Ivars {
    worker: Sender<Command>,
    status_item: OnceCell<Retained<NSStatusItem>>,
    state: Cell<State>,
    /// Counts dictations, to tell the current one from an earlier one.
    session: Cell<u64>,
    /// When the hotkey went down, if that press began the dictation and is still held.
    pressed: Cell<Option<Instant>>,
    /// Connects the app to text fields.
    server: OnceCell<Option<Retained<IMKServer>>>,
    /// macOS lets the app type.
    can_type: Cell<bool>,
    hotkey: RefCell<Option<Registration>>,
    /// Esc, taken from the other apps only while recording.
    escape: RefCell<Option<Registration>>,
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
            } else if self.ivars().can_type.get() {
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
            if chosen_hotkey() == Hotkey::Dictation {
                keyboard::take_microphone_key();
            }
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _: Option<&AnyObject>) {
            input_method::deselect();
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }
    }
);

impl App {
    fn new(mtm: MainThreadMarker) -> Retained<App> {
        let this = App::alloc(mtm).set_ivars(Ivars {
            worker: worker::spawn(|reply| on_main(move |app| app.replied(reply))),
            status_item: OnceCell::new(),
            state: Cell::new(State::Idle),
            session: Cell::new(0),
            pressed: Cell::new(None),
            server: OnceCell::new(),
            can_type: Cell::new(false),
            hotkey: RefCell::new(None),
            escape: RefCell::new(None),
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

        hotkey::listen(|key| on_main(move |app| app.key(key)));
        self.use_hotkey(chosen_hotkey());
        self.ivars().server.set(input_method::serve()).ok();
        self.enable_typing();
        request_microphone();
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        unsafe { center.addObserver_selector_name_object(self, sel!(didWake:), Some(NSWorkspaceDidWakeNotification), None) };
    }

    fn enable_typing(&self) {
        if input_method::select() {
            self.typing_enabled();
        } else if input_method::enable() {
            self.wait_until_enabled(120);
        } else {
            self.set_problem(Some("Приложение должно лежать в ~/Library/Input Methods".into()));
        }
    }

    /// macOS enables an input method a moment later, or once the user agrees.
    fn wait_until_enabled(&self, seconds: u32) {
        later(Duration::from_secs(1), move |app| {
            if input_method::select_in_new_process() {
                app.typing_enabled();
            } else if seconds > 0 {
                app.wait_until_enabled(seconds - 1);
            }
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
            Key::Escape => self.cancel(),
        }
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
        self.send(Command::Start);

        let session = self.ivars().session.get() + 1;
        self.ivars().session.set(session);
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

    fn replied(&self, reply: Reply) {
        match reply {
            Reply::Listening => {
                if self.ivars().state.get() == State::Starting {
                    self.set_state(State::Listening);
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
        if !input_method::insert(&format!("{text} ")) {
            copy(&text);
            self.set_problem(Some("Нет поля для ввода, текст в буфере обмена".into()));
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
            *escape = None;
        } else if escape.is_none() {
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
        let (symbol, tooltip) = match ivars.state.get() {
            State::Idle if problem.is_some() => ("mic.badge.xmark", problem.as_deref().unwrap_or_default()),
            State::Idle if !ivars.can_type.get() => ("mic.badge.xmark", "Жду, пока macOS разрешит метод ввода TGWispr. Нажмите, чтобы спросить ещё раз"),
            State::Idle => ("mic", hint.as_str()),
            State::Starting => ("mic", "Включаю микрофон…"),
            State::Listening => ("mic.fill", "Слушаю. Esc отменяет"),
            State::Transcribing => ("ellipsis", "Распознаю…"),
        };
        let tooltip = NSString::from_str(tooltip);
        let mut image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), Some(&tooltip));
        if ivars.state.get() == State::Listening {
            // Red has to be in the image itself: the menu bar draws a contentTintColor as black.
            let red = NSImageSymbolConfiguration::configurationWithPaletteColors(&NSArray::from_retained_slice(&[NSColor::systemRedColor()]));
            image = image.and_then(|image| image.imageWithSymbolConfiguration(&red));
            if let Some(image) = &image {
                image.setTemplate(false);
            }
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

pub fn run() {
    let mtm = MainThreadMarker::new().expect("not on the main thread");
    let application = NSApplication::sharedApplication(mtm);
    application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let app = App::new(mtm);
    application.setDelegate(Some(ProtocolObject::from_ref(&*app)));
    APP.with(|cell| cell.set(app).ok());
    application.run();
}
