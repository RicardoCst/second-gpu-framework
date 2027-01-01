//! The window. It runs as its own process, so that the tray never carries a user interface.

use std::{
    any::{Any, TypeId},
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    path::Path,
    rc::Rc,
    thread,
    time::Duration,
};

use eframe::egui::{self, ComboBox, RichText};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND},
        Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
        System::Threading::CreateMutexW,
        UI::WindowsAndMessaging::{FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow},
    },
    core::{HSTRING, w},
};

use crate::{
    App, Result, When, detect, gpu,
    hotkey::Hotkey,
    settings::Settings,
    system,
    tray::{self, Kind, State},
    widgets::{self, row},
};

/// What an app's part of the window can use.
pub struct Window<'a, A: App> {
    /// Changes are saved right away, and restart the work unless [`App::restarts`] says otherwise.
    pub settings: &'a mut A::Settings,
    /// What the work published last.
    pub view: &'a A::View,
    /// Whether the work is running, so not paused, finished or failed.
    pub working: bool,
    pub status: &'a str,
    /// Whether the status is about something that went wrong.
    pub failed: bool,
    /// Whether the tray is there at all. If not, offer [`Window::start`].
    pub running: bool,
    /// The card that the user chose. Empty for automatic.
    pub gpu: &'a str,
    /// Whether the card, keys and games are shown. Only matters with [`App::HIDE_SETTINGS`].
    pub settings_open: &'a mut bool,
    chosen: &'a mut String,
    used_gpu: &'a str,
    hotkeys: &'a mut BTreeMap<String, String>,
    games: &'a mut Vec<String>,
    ignored: &'a mut Vec<String>,
    tools: &'a mut Tools,
    kept: &'a mut HashMap<TypeId, Rc<dyn Any>>,
}

/// What the framework's own controls remember.
struct Tools {
    gpus: Vec<String>,
    programs: Vec<String>,
    /// The action that is waiting for its new key.
    listening: Option<&'static str>,
    error: Option<String>,
}

impl<A: App> Window<'_, A> {
    /// Asks for one of [`App::ACTIONS`]. False if the tray isn't running.
    pub fn act(&self, id: &str) -> bool {
        debug_assert!(A::ACTIONS.iter().any(|a| a.id == id), "{id} is not one of the app's actions");
        tray::send(A::INFO.name, Kind::Action, id)
    }

    /// Sends text to the work, which gets it as [`crate::Event::Message`]. False if it can't work now.
    pub fn send(&self, text: &str) -> bool {
        tray::send(A::INFO.name, Kind::Message, text)
    }

    /// Something of your own that stays as long as the window is open, like typed text or loaded pictures. There is
    /// one for each type.
    pub fn keep<T: Default + 'static>(&mut self) -> Rc<RefCell<T>> {
        let kept = self.kept.entry(TypeId::of::<T>()).or_insert_with(|| Rc::new(RefCell::new(T::default())));
        kept.clone().downcast().expect("stored by its type")
    }

    /// A button for one of [`App::ACTIONS`].
    pub fn action_button(&self, ui: &mut egui::Ui, id: &str) {
        let label = A::ACTIONS.iter().find(|a| a.id == id).map_or(id, |a| a.label);
        if ui.button(label).clicked() {
            self.act(id);
        }
    }

    /// Starts the tray, if it isn't running.
    pub fn start(&self) {
        tray::launch(A::INFO.name, None);
    }

    /// Why the settings could not be read or saved, or why a key can't be used.
    pub fn error(&self) -> Option<&str> {
        self.tools.error.as_deref()
    }

    /// The key of one of [`App::ACTIONS`]. Empty for none.
    pub fn key(&self, id: &str) -> String {
        let standard = A::ACTIONS.iter().find(|a| a.id == id).map_or("", |a| a.key);
        self.hotkeys.get(id).cloned().unwrap_or(standard.into())
    }

    /// Lets the user choose the graphics card.
    pub fn card_picker(&mut self, ui: &mut egui::Ui, width: f32) {
        let gpu = &mut *self.chosen;
        let missing = !gpu.is_empty() && !self.tools.gpus.contains(gpu);
        let shown = match (gpu.is_empty(), missing) {
            (true, _) if self.used_gpu.is_empty() => "Automatic".to_string(),
            (true, _) => format!("Automatic: {}", self.used_gpu),
            (_, true) => format!("{gpu} (not found)"),
            _ => gpu.clone(),
        };
        ComboBox::from_id_salt("gpu").width(width).truncate().selected_text(shown).show_ui(ui, |ui| {
            ui.selectable_value(gpu, String::new(), "Automatic (prefers the one without a monitor)");
            for name in &self.tools.gpus {
                ui.selectable_value(gpu, name.clone(), name);
            }
        });
    }

    /// A button with the key of an action. Click it and press another key to change it.
    pub fn key_button(&mut self, ui: &mut egui::Ui, id: &str) {
        let Some(action) = A::ACTIONS.iter().find(|a| a.id == id) else { return };
        let current = self.key(id);
        if self.tools.listening != Some(action.id) {
            let shown = if current.is_empty() { "None" } else { &current };
            if ui.button(shown).on_hover_text("Click to change").clicked() {
                self.tools.listening = Some(action.id);
            }
            return;
        }
        if ui.button("Press a key. Backspace for none.").clicked() {
            self.tools.listening = None;
        }
        let pressed = ui.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        let Some((key, modifiers)) = pressed else { return };
        let mut text = String::new();
        for (on, name) in [(modifiers.ctrl, "Ctrl+"), (modifiers.alt, "Alt+"), (modifiers.shift, "Shift+")] {
            if on {
                text += name;
            }
        }
        text += key.name();
        match key {
            egui::Key::Escape => {}
            egui::Key::Backspace => {
                self.hotkeys.insert(action.id.into(), String::new());
            }
            _ if Hotkey::parse(&text).is_some() => {
                self.hotkeys.insert(action.id.into(), text);
            }
            _ => {
                self.tools.error = Some(format!("{text} can't be used. Try a function key, or add Ctrl or Alt."));
                return;
            }
        }
        (self.tools.listening, self.tools.error) = (None, None);
    }

    /// A button to say that an open program is a game, or that it isn't.
    pub fn program_picker(&mut self, ui: &mut egui::Ui) {
        let (programs, games, ignored) = (&mut self.tools.programs, &mut *self.games, &mut *self.ignored);
        let menu = ui.menu_button("Choose", |ui| {
            ui.set_min_width(280.0);
            if programs.is_empty() {
                ui.label("No other programs are open");
            }
            for path in programs.iter() {
                row(ui, &file_name(path), |ui| {
                    let never = ui.small_button("Not a game").clicked();
                    let game = ui.small_button("Game").clicked();
                    if never || game {
                        games.retain(|p| p != path);
                        ignored.retain(|p| p != path);
                        if never { &mut *ignored } else { &mut *games }.push(path.clone());
                    }
                });
            }
        });
        if menu.response.clicked() {
            *programs = detect::open_programs();
        }
    }

    /// The programs that the user chose, with buttons to remove them.
    pub fn chosen_programs(&mut self, ui: &mut egui::Ui) {
        for (title, list) in [("Also games", &mut *self.games), ("Not games", &mut *self.ignored)] {
            if !list.is_empty() {
                widgets::hint(ui, title);
                widgets::list(ui, list, |p| file_name(p));
            }
        }
    }

    fn standard_settings(&mut self, ui: &mut egui::Ui) {
        row(ui, "Graphics card", |ui| self.card_picker(ui, 300.0));
        for action in A::ACTIONS {
            row(ui, &format!("Key for \u{201c}{}\u{201d}", action.label), |ui| self.key_button(ui, action.id));
        }
        if A::WATCH_GAMES {
            ui.separator();
            ui.strong("Games");
            widgets::hint(ui, match A::WHEN {
                When::OutOfGame => "Pauses while a game is open. Steam games are found automatically.",
                When::Always => "Steam games are found automatically.",
                When::InGame => "Works while a game is open. Steam games are found automatically.",
            });
            row(ui, "Another open program", |ui| self.program_picker(ui));
            self.chosen_programs(ui);
        }
    }
}

/// Height of the bar at the bottom, see [`App::FILLS_WINDOW`].
const FOOTER: f32 = 28.0;

struct Shell<A: App> {
    settings: Settings<A::Settings>,
    saved: Settings<A::Settings>,
    /// The chosen card, for the app to read while the user picks another.
    gpu: String,
    tools: Tools,
    /// The state file as last read.
    raw: Vec<u8>,
    state: State,
    view: A::View,
    running: bool,
    settings_open: bool,
    kept: HashMap<TypeId, Rc<dyn Any>>,
    watching: bool,
    title_color: Option<egui::Color32>,
}

fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

impl<A: App> Shell<A> {
    fn read_state(&mut self) {
        self.running = tray::is_running(A::INFO.name);
        let raw = std::fs::read(system::state_path(A::INFO.name)).unwrap_or_default();
        if raw != self.raw
            && let Ok(state) = serde_json::from_slice::<State>(&raw)
        {
            self.view = serde_json::from_value(state.view.clone()).unwrap_or_default();
            (self.raw, self.state) = (raw, state);
        }
    }

    fn part(&mut self) -> Window<'_, A> {
        self.gpu.clone_from(&self.settings.gpu);
        Window {
            settings: &mut self.settings.app,
            view: &self.view,
            working: self.running && self.state.working,
            status: &self.state.status,
            failed: self.state.failed,
            running: self.running,
            gpu: &self.gpu,
            settings_open: &mut self.settings_open,
            chosen: &mut self.settings.gpu,
            used_gpu: &self.state.gpu,
            hotkeys: &mut self.settings.hotkeys,
            games: &mut self.settings.games,
            ignored: &mut self.settings.ignored,
            tools: &mut self.tools,
            kept: &mut self.kept,
        }
    }

    /// The app's own settings and those of the framework.
    fn all_settings(&mut self, ui: &mut egui::Ui) {
        A::settings(ui, &mut self.part());
        self.part().standard_settings(ui);
    }

    fn content(&mut self, ui: &mut egui::Ui) {
        if !A::HIDE_SETTINGS {
            A::window(ui, &mut self.part());
            ui.separator();
        }
        if self.settings_open {
            self.all_settings(ui);
        }
        A::results(ui, &mut self.part());
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        if let Some(error) = &self.tools.error {
            ui.colored_label(widgets::ERROR, error);
        } else if !self.running {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} is not running.", A::INFO.name)).weak());
                if ui.small_button("Start").clicked() {
                    tray::launch(A::INFO.name, None);
                }
            });
        } else {
            // A bar has room for the first sentence. The rest shows with the mouse on it.
            let status = self.state.status.as_str();
            let text = RichText::new(if A::FILLS_WINDOW { status.split_once(". ").map_or(status, |s| s.0) } else { status });
            let text = if self.state.failed { text.color(widgets::ERROR) } else { text.weak() };
            ui.add(egui::Label::new(text).truncate()).on_hover_text(&self.state.status);
        }
    }
}

impl<A: App> Shell<A> {
    /// The window of an app with [`App::FILLS_WINDOW`].
    fn filled(&mut self, ui: &mut egui::Ui) {
        ui.painter().rect_filled(ui.max_rect(), 0.0, ui.visuals().panel_fill);
        ui.spacing_mut().item_spacing.y = 0.0;
        A::window(ui, &mut self.part());
        let rest = ui.available_rect_before_wrap();
        let (middle, bottom) = rest.split_top_bottom_at_y(rest.bottom() - FOOTER);
        let part = |rect| egui::UiBuilder::new().max_rect(rect);
        ui.scope_builder(part(middle), |ui| {
            ui.set_clip_rect(middle);
            if self.settings_open {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    egui::Frame::new().inner_margin(egui::Margin { left: 18, right: 26, top: 12, bottom: 18 }).show(ui, |ui| {
                        ui.set_max_width(ui.available_width().min(640.0));
                        ui.spacing_mut().item_spacing.y = 8.0;
                        self.all_settings(ui);
                    });
                });
            } else {
                A::results(ui, &mut self.part());
            }
        });
        ui.painter().hline(bottom.x_range(), bottom.top(), ui.visuals().widgets.noninteractive.bg_stroke);
        ui.scope_builder(part(bottom.shrink2(egui::vec2(16.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            if !self.settings_open {
                A::footer(ui, &mut self.part());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.footer(ui));
        });
    }
}

impl<A: App> eframe::App for Shell<A> {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if !std::mem::replace(&mut self.watching, true) {
            watch(A::INFO.name, ui.ctx().clone());
        }
        self.read_state();
        if A::WHOLE_WINDOW {
            A::window(ui, &mut self.part());
        } else if A::FILLS_WINDOW {
            let color = ui.visuals().panel_fill;
            if self.title_color != Some(color) {
                self.title_color = Some(color);
                color_title(frame, color, ui.visuals().dark_mode);
            }
            self.filled(ui);
        } else {
            egui::Frame::central_panel(ui.style()).inner_margin(18.0).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.spacing_mut().item_spacing.y = 8.0;
                if A::HIDE_SETTINGS {
                    A::window(ui, &mut self.part());
                }
                let space = ui.available_height() - 28.0;
                egui::ScrollArea::vertical().max_height(space).min_scrolled_height(space).auto_shrink([false, false]).show(ui, |ui| self.content(ui));
                self.footer(ui);
            });
        }
        if self.settings != self.saved {
            self.tools.error = self.settings.save(&system::settings_path(A::INFO.name)).err();
            self.saved = self.settings.clone();
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }
}

/// Gives the title bar the colour of the window. Windows 10 doesn't know the colour and ignores it.
fn color_title(frame: &eframe::Frame, color: egui::Color32, dark: bool) {
    let Ok(RawWindowHandle::Win32(window)) = frame.window_handle().map(|h| h.as_raw()) else { return };
    let window = HWND(window.hwnd.get() as _);
    let rgb = u32::from_le_bytes([color.r(), color.g(), color.b(), 0]);
    for (what, value) in [(DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32), (DWMWA_CAPTION_COLOR, rgb)] {
        let _ = unsafe { DwmSetWindowAttribute(window, what, (&raw const value).cast(), 4) };
    }
}

/// Redraws the window as soon as the work has something new, without drawing all the time.
fn watch(app: &'static str, context: egui::Context) {
    thread::spawn(move || {
        let path = system::state_path(app);
        let mut last = None;
        loop {
            let changed = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            if changed != last {
                last = changed;
                context.request_repaint();
            }
            thread::sleep(Duration::from_millis(50));
        }
    });
}

/// Takes over older settings if there is no settings file yet.
pub fn first_settings<A: App>(path: &Path) {
    if path.exists() {
        return;
    }
    if let Some(settings) = A::first_settings() {
        let text = match settings.save(path) {
            Ok(()) => "took over the settings of an older version".into(),
            Err(e) => format!("taking over older settings: {e}"),
        };
        system::log(A::INFO.name, &text);
    }
}

/// Shows the window that is already open. False if there is none.
pub fn bring_to_front(app: &str) -> bool {
    unsafe {
        // The class is the one winit gives its windows. Folders in Explorer can have the same title.
        let Ok(window) = FindWindowW(w!("Window Class"), &HSTRING::from(app)) else { return false };
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
    true
}

pub fn run<A: App>() -> Result<()> {
    let info = A::INFO;
    // Held until this process ends. A second one may start before the first has a window, as on a double click.
    let _only = unsafe { CreateMutexW(None, false, &HSTRING::from(format!("Local\\SecondGpu.{}.Window", info.name))) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        for _ in 0..30 {
            if bring_to_front(info.name) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        return Ok(());
    }
    let path = system::settings_path(info.name);
    first_settings::<A>(&path);
    let (settings, error) = match Settings::load(&path) {
        Ok(settings) => (settings, None),
        Err(e) => (Settings::default(), Some(e)),
    };
    // The file must exist, or the window would open again on every start.
    if !path.exists() {
        let _ = settings.save(&path);
    }
    let mut shell = Shell::<A> {
        saved: settings.clone(),
        settings,
        gpu: String::new(),
        tools: Tools {
            gpus: gpu::list().unwrap_or_default().into_iter().map(|g| g.name).collect(),
            programs: Vec::new(),
            listening: None,
            error,
        },
        raw: Vec::new(),
        state: State::default(),
        view: A::View::default(),
        running: false,
        settings_open: !A::HIDE_SETTINGS,
        kept: HashMap::new(),
        watching: false,
        title_color: None,
    };
    shell.read_state();
    let icon = egui::IconData { rgba: info.icon.to_vec(), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_icon(icon).with_inner_size(A::SIZE).with_min_inner_size(A::MIN_SIZE),
        ..Default::default()
    };
    eframe::run_native(info.name, options, Box::new(|made| {
        A::style(&made.egui_ctx);
        Ok(Box::new(shell))
    })).map_err(|e| e.to_string())
}
