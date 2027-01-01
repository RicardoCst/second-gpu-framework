//! The part that runs all day: a tray icon that starts and stops the work.

use std::{
    cell::RefCell,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant, SystemTime},
};

use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{DataExchange::COPYDATASTRUCT, Diagnostics::Debug::MessageBeep, LibraryLoader::GetModuleHandleW},
        UI::{
            Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey},
            Shell::{NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFY_ICON_MESSAGE, NOTIFYICONDATAW, Shell_NotifyIconW},
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::{
    Action, App, Context, Info, Result, When, Work, detect,
    hotkey::Hotkey,
    picture,
    settings::{self, Settings},
    supervisor::Supervisor,
    system, window,
};

const TRAY: u32 = WM_APP + 1;
/// The work has something to pass on.
const WAKE: u32 = WM_APP + 2;
const MENU_WINDOW: usize = 1;
const MENU_QUIT: usize = 2;
/// Actions follow from here, in their order.
const MENU_ACTIONS: usize = 100;

/// What the window shows, passed on in a file.
#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub status: String,
    pub failed: bool,
    pub working: bool,
    /// The card that was used last.
    pub gpu: String,
    pub view: serde_json::Value,
}

fn class(app: &str) -> HSTRING {
    format!("SecondGpu.{app}").into()
}

fn find(app: &str) -> Option<HWND> {
    unsafe { FindWindowW(&class(app), None) }.ok()
}

pub fn is_running(app: &str) -> bool {
    find(app).is_some()
}

#[derive(Clone, Copy)]
pub enum Kind {
    Action = 1,
    Message = 2,
}

/// Longer messages from the window are refused.
const LONGEST: usize = 1 << 20;

/// Sends an action or a message to the running tray. Used by the window.
pub fn send(app: &str, kind: Kind, text: &str) -> bool {
    let Some(window) = find(app) else { return false };
    let data = COPYDATASTRUCT { dwData: kind as usize, cbData: text.len() as u32, lpData: text.as_ptr() as _ };
    unsafe { SendMessageTimeoutW(window, WM_COPYDATA, WPARAM(0), LPARAM(&data as *const _ as isize), SMTO_ABORTIFHUNG, 2000, None) }.0 != 0
}

/// Starts the tray if it isn't running, for a window that was opened without it.
pub fn launch(app: &str, argument: Option<&str>) {
    let started = std::env::current_exe().and_then(|exe| Command::new(exe).args(argument).spawn());
    if let Err(e) = started {
        system::log(app, &format!("starting {app} {argument:?}: {e}"));
    }
}

struct Host<A: App> {
    window: HWND,
    settings: Settings<A::Settings>,
    changed: Option<SystemTime>,
    /// How often reading the settings failed in a row.
    tries: u8,
    supervisor: Supervisor,
    shown: Option<(bool, String)>,
    icons: [HICON; 2],
    state: State,
    /// The keys that are set now, by position in `App::ACTIONS`.
    keys: Vec<String>,
}

/// What the message handler needs, without the app's type.
trait Handler {
    fn tick(&mut self);
    fn act(&mut self, index: usize);
    fn message(&mut self, text: &str) -> bool;
    /// Shows warnings and passes on what the work published.
    fn pass_on(&mut self);
    fn add_icon(&self);
    fn menu(&self) -> (String, Vec<(usize, String)>);
    fn quit(&mut self);
    fn info(&self) -> Info;
    fn actions(&self) -> &'static [Action];
}

thread_local!(static HOST: RefCell<Option<Box<dyn Handler>>> = const { RefCell::new(None) });

/// None if the host is busy, which happens when Windows sends a message from within a call.
fn with<T>(run: impl FnOnce(&mut dyn Handler) -> T) -> Option<T> {
    HOST.with(|host| host.try_borrow_mut().ok()?.as_mut().map(|h| run(h.as_mut())))
}

/// A ring with a dot: grey while waiting, in the app's colour while working.
fn icon(dot: [u8; 3]) -> HICON {
    const N: u32 = 32;
    let mut pixels = picture::draw(N, [235; 3], dot);
    pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
    let mask = [0u8; (N * N / 8) as usize];
    unsafe { CreateIcon(None, N as i32, N as i32, 1, 32, mask.as_ptr(), pixels.as_ptr()) }.unwrap_or_default()
}

fn copy_text<const N: usize>(text: &str) -> [u16; N] {
    let mut out = [0; N];
    // The last one stays zero.
    out.iter_mut().take(N - 1).zip(text.encode_utf16()).for_each(|(o, c)| *o = c);
    out
}

fn json<T: Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or_default()
}

impl<A: App> Host<A> {
    fn tray(&self, action: NOTIFY_ICON_MESSAGE, warning: Option<&str>) {
        let (working, status) = self.shown.clone().unwrap_or_default();
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: self.icons[usize::from(working)],
            szTip: copy_text(&format!("{}: {status}", A::INFO.name)),
            ..Default::default()
        };
        if let Some(warning) = warning {
            data.uFlags |= NIF_INFO;
            data.dwInfoFlags = NIIF_WARNING;
            data.szInfo = copy_text(warning);
            data.szInfoTitle = copy_text(A::INFO.name);
        }
        let _ = unsafe { Shell_NotifyIconW(action, &data) };
    }

    fn warn(&self, text: &str) {
        system::log(A::INFO.name, text);
        self.tray(NIM_MODIFY, Some(text));
    }

    fn set_hotkeys(&mut self) {
        let wanted: Vec<String> = A::ACTIONS.iter().map(|a| self.settings.hotkeys.get(a.id).cloned().unwrap_or(a.key.into())).collect();
        if wanted == self.keys {
            return;
        }
        // First let go of all of them, so that two actions can swap keys.
        for i in 0..self.keys.len() {
            let _ = unsafe { UnregisterHotKey(Some(self.window), i as i32) };
        }
        for (i, text) in wanted.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
            let Some(key) = Hotkey::parse(text) else {
                self.warn(&format!("{text} can't be used as a key. Choose another in the settings."));
                continue;
            };
            let mut modifiers = MOD_NOREPEAT;
            for (on, flag) in [(key.ctrl, MOD_CONTROL), (key.alt, MOD_ALT), (key.shift, MOD_SHIFT)] {
                if on {
                    modifiers = HOT_KEY_MODIFIERS(modifiers.0 | flag.0);
                }
            }
            if unsafe { RegisterHotKey(Some(self.window), i as i32, modifiers, key.key) }.is_err() {
                self.warn(&format!("Another program already uses {text}. Choose a different key in the settings."));
            }
        }
        self.keys = wanted;
    }

    fn reload(&mut self) {
        let path = system::settings_path(A::INFO.name);
        let changed = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if changed == self.changed {
            return;
        }
        self.changed = changed;
        match Settings::load(&path) {
            Ok(new) => {
                self.tries = 0;
                let old = std::mem::replace(&mut self.settings, new);
                if old.gpu != self.settings.gpu || (old.app != self.settings.app && A::restarts(&old.app, &self.settings.app)) {
                    self.supervisor.restart();
                } else if old.app != self.settings.app {
                    self.supervisor.link.set_settings(json(&self.settings.app), true);
                }
                self.set_hotkeys();
            }
            // The window may be writing it right now, so the next ticks try again before anyone hears about it.
            Err(_) if self.tries < 6 => (self.tries, self.changed) = (self.tries + 1, None),
            Err(e) => self.warn(&e),
        }
    }

    fn save_state(&mut self) {
        let state = State {
            status: self.supervisor.status(),
            failed: self.supervisor.failed(),
            working: self.supervisor.working(),
            gpu: self.supervisor.link.gpu(),
            view: self.supervisor.link.view(),
        };
        if state != self.state {
            self.state = state;
            let text = serde_json::to_vec(&self.state).unwrap_or_default();
            if settings::write(&system::state_path(A::INFO.name), &text).is_err() {
                // The window may be reading it right now. Try again on the next tick.
                self.state = State::default();
            }
        }
    }
}

impl<A: App> Handler for Host<A> {
    /// Runs twice a second.
    fn tick(&mut self) {
        self.reload();
        let (games, ignored) = (&self.settings.games, &self.settings.ignored);
        let game = match A::WHEN {
            _ if !A::WATCH_GAMES => None,
            When::InGame => self.supervisor.still(detect::in_front(games, ignored), |g| detect::is_open(g) && !ignored.contains(&g.path)),
            When::OutOfGame | When::Always => detect::any_open(games, ignored),
        };
        let settings = &self.settings;
        let warning = self.supervisor.tick(Instant::now(), game, &mut |link, game| {
            link.set_settings(json(&settings.app), false);
            let work = Work::<A> { settings: settings.app.clone(), game, gpu: settings.gpu.clone(), link };
            thread::spawn(move || {
                let result = A::work(&work);
                if let Err(e) = &result {
                    work.log(&format!("the work failed: {e}"));
                }
                result
            })
        });
        let shown = (self.supervisor.working(), self.supervisor.status());
        if self.shown.as_ref() != Some(&shown) {
            self.shown = Some(shown);
            self.tray(NIM_MODIFY, None);
        }
        if let Some(warning) = warning {
            self.tray(NIM_MODIFY, Some(&warning));
        }
        self.pass_on();
    }

    fn pass_on(&mut self) {
        for warning in self.supervisor.link.warnings() {
            self.tray(NIM_MODIFY, Some(&warning));
        }
        self.save_state();
    }

    fn message(&mut self, text: &str) -> bool {
        let passed = self.supervisor.message(text);
        // Starts the work if it had nothing left to do.
        if passed && !self.supervisor.working() {
            self.tick();
        }
        passed
    }

    fn act(&mut self, index: usize) {
        let Some(action) = A::ACTIONS.get(index) else { return };
        if action.opens {
            show_window(A::INFO);
        } else if A::quick(&self.settings.app, action.id) {
        } else if self.supervisor.act(action.id) {
            self.tick();
        } else {
            let _ = unsafe { MessageBeep(MB_ICONHAND) };
        }
    }

    fn add_icon(&self) {
        self.tray(NIM_ADD, None);
    }

    fn menu(&self) -> (String, Vec<(usize, String)>) {
        let label = |(i, a): (usize, &Action)| match self.keys.get(i).filter(|k| !k.is_empty()) {
            Some(key) => (i, format!("{}\t{key}", a.label)),
            None => (i, a.label.to_string()),
        };
        (self.supervisor.status(), A::ACTIONS.iter().enumerate().filter(|(_, a)| a.in_menu).map(label).collect())
    }

    fn quit(&mut self) {
        self.tray(NIM_DELETE, None);
        self.supervisor.quit();
        let _ = std::fs::remove_file(system::state_path(A::INFO.name));
    }

    fn info(&self) -> Info {
        A::INFO
    }

    fn actions(&self) -> &'static [Action] {
        A::ACTIONS
    }
}

fn show_window(info: Info) {
    if !window::bring_to_front(info.name) {
        launch(info.name, Some("--window"));
    }
}

fn open_window() {
    if let Some(info) = with(|host| host.info()) {
        show_window(info);
    }
}

/// Must not run while the host is borrowed, because an open menu keeps handling messages.
fn menu(window: HWND) -> Option<usize> {
    let (status, actions) = with(|host| host.menu())?;
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let item = |flags: MENU_ITEM_FLAGS, id: usize, text: &str| {
            let _ = AppendMenuW(menu, flags, id, &HSTRING::from(text));
        };
        item(MF_STRING | MF_GRAYED, 0, &status.chars().take(80).collect::<String>().replace('&', "&&"));
        item(MF_SEPARATOR, 0, "");
        for (i, label) in actions {
            item(MF_STRING, MENU_ACTIONS + i, &label);
        }
        item(MF_STRING, MENU_WINDOW, "Open");
        item(MF_SEPARATOR, 0, "");
        item(MF_STRING, MENU_QUIT, "Quit");
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu stays open when the user clicks elsewhere.
        let _ = SetForegroundWindow(window);
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);
        Some(chosen.0 as usize)
    }
}

/// Whether a `WAKE` is on its way, so that a busy worker doesn't flood the tray with them.
static PENDING: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn handle(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    static TASKBAR: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    match message {
        WM_TIMER => {
            with(|host| host.tick());
        }
        WM_HOTKEY => {
            with(|host| host.act(wparam.0));
        }
        WAKE => {
            PENDING.store(false, Ordering::SeqCst);
            with(|host| host.pass_on());
        }
        WM_COPYDATA => {
            // Any program can send this, so only the app's own actions are accepted.
            let data = unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() };
            let Some(data) = data.filter(|d| !d.lpData.is_null() && d.cbData as usize <= LONGEST) else { return LRESULT(0) };
            let id = unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
            if data.dwData == Kind::Message as usize {
                let passed = std::str::from_utf8(id).ok().and_then(|text| with(|host| host.message(text)));
                return LRESULT(passed.unwrap_or(false) as isize);
            }
            if data.dwData != Kind::Action as usize {
                return LRESULT(0);
            }
            let known = with(|host| {
                let index = host.actions().iter().position(|a| a.id.as_bytes() == id)?;
                host.act(index);
                Some(())
            });
            return LRESULT(known.flatten().is_some() as isize);
        }
        TRAY => match lparam.0 as u32 {
            WM_LBUTTONUP => open_window(),
            WM_RBUTTONUP => match menu(window) {
                Some(MENU_WINDOW) => open_window(),
                Some(MENU_QUIT) => {
                    let _ = unsafe { DestroyWindow(window) };
                }
                Some(id) if id >= MENU_ACTIONS => {
                    with(|host| host.act(id - MENU_ACTIONS));
                }
                _ => {}
            },
            _ => {}
        },
        WM_DESTROY => {
            with(|host| host.quit());
            unsafe { PostQuitMessage(0) };
        }
        // Explorer restarted and lost the icon.
        _ if message == *TASKBAR.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }) => {
            with(|host| host.add_icon());
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// Looks for a running copy. Returns true if it is this version. Another version is closed.
fn already_running(info: Info, title: &HSTRING) -> bool {
    if unsafe { FindWindowW(&class(info.name), title) }.is_ok() {
        return true;
    }
    let old = info.old_windows.split(',').map(str::trim).filter(|c| !c.is_empty()).map(HSTRING::from);
    for class in old.chain([class(info.name)]) {
        let find = || unsafe { FindWindowW(&class, None) }.ok();
        let Some(window) = find() else { continue };
        system::log(info.name, "closing another version that is running");
        let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        for _ in 0..70 {
            if find().is_none() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    false
}

pub fn run<A: App>() -> Result<()> {
    let info = A::INFO;
    // How the installer makes Windows start it.
    let quiet = std::env::args().any(|a| a == "--quiet");
    let title = HSTRING::from(format!("{} {}", info.name, info.version));
    let path: PathBuf = system::settings_path(info.name);
    if already_running(info, &title) {
        if !quiet {
            show_window(info);
        }
        return Ok(());
    }
    let class = class(info.name);
    let window = unsafe {
        let instance = GetModuleHandleW(PCWSTR::null()).context("starting")?;
        let about = WNDCLASSW { lpfnWndProc: Some(handle), hInstance: instance.into(), lpszClassName: PCWSTR(class.as_ptr()), ..Default::default() };
        RegisterClassW(&about);
        CreateWindowExW(WINDOW_EX_STYLE(0), &class, &title, WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(instance.into()), None).context("starting")?
    };
    window::first_settings::<A>(&path);
    let first_run = !path.exists();
    let mut host = Host::<A> {
        window,
        settings: Settings::default(),
        changed: None,
        tries: 0,
        supervisor: Supervisor::new(A::WHEN),
        shown: Some((false, "Starting".into())),
        icons: [icon([170; 3]), icon(picture::color(info.color))],
        state: State::default(),
        keys: Vec::new(),
    };
    system::log(info.name, &format!("started version {}", info.version));
    let target = window.0 as isize;
    host.supervisor.link.on_wake(move || {
        if !PENDING.swap(true, Ordering::SeqCst) && unsafe { PostMessageW(Some(HWND(target as _)), WAKE, WPARAM(0), LPARAM(0)) }.is_err() {
            PENDING.store(false, Ordering::SeqCst);
        }
    });
    host.add_icon();
    host.set_hotkeys();
    host.tick();
    HOST.with(|slot| *slot.borrow_mut() = Some(Box::new(host)));
    unsafe { SetTimer(Some(window), 1, 500, None) };
    if first_run || (A::OPENS_WINDOW && !quiet) {
        show_window(info);
    }
    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}
