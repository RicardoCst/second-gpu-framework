use std::{path::PathBuf, sync::Arc, time::Duration};

use serde::{Serialize, de::DeserializeOwned};

use crate::{
    Context, Event, Game, Info, Result, Settings, When, Window, egui,
    gpu::{self, Gpu},
    supervisor::Link,
    system, tray, window,
};

/// Something the user can ask for from the tray menu, with a key, or with a button in the window.
#[derive(Clone, Copy, Debug)]
pub struct Action {
    pub id: &'static str,
    pub label: &'static str,
    pub key: &'static str,
    pub in_menu: bool,
    /// Opens the window instead of going to the work.
    pub opens: bool,
}

impl Action {
    pub const fn new(id: &'static str, label: &'static str) -> Self {
        Self { id, label, key: "", in_menu: true, opens: false }
    }

    /// Opens the window with a key. The menu already has an item for it.
    pub const fn open(key: &'static str) -> Self {
        Self { id: "open", label: "Open the window", key, in_menu: false, opens: true }
    }

    /// The key it has until the user picks another, like `Alt+F10`.
    pub const fn key(self, key: &'static str) -> Self {
        Self { key, ..self }
    }

    /// Leaves it out of the tray menu.
    pub const fn hidden(self) -> Self {
        Self { in_menu: false, ..self }
    }
}

pub trait App: Sized + 'static {
    /// Use [`crate::info!`].
    const INFO: Info;
    const WHEN: When;
    const ACTIONS: &'static [Action] = &[];
    /// Width and height of the window when it opens.
    const SIZE: [f32; 2] = [460.0, 640.0];
    const MIN_SIZE: [f32; 2] = [400.0, 320.0];

    /// Whether the user can say what counts as a game. Turn it on with [`When::Always`] to use [`Work::open_game`].
    const WATCH_GAMES: bool = !matches!(Self::WHEN, When::Always);
    /// Hides the card, keys and games until the app sets [`Window::settings_open`], for a window that is mostly
    /// something else. The app then draws the button for it in [`App::window`], which stays in place above the part
    /// that scrolls.
    const HIDE_SETTINGS: bool = false;
    /// Leaves the whole window to [`App::window`], without margins, scrolling or a status line. The app then has to show
    /// the status and errors, and to place [`Window::card_picker`], [`Window::key_button`] and
    /// [`Window::program_picker`] itself.
    const WHOLE_WINDOW: bool = false;
    /// For an app that is mostly its window, together with [`App::HIDE_SETTINGS`]. [`App::window`] is a bar at the top,
    /// [`App::results`] gets everything below it, without margins or scrolling, and at the bottom is a bar with
    /// [`App::footer`] and the status. The title bar gets the colour of the window.
    const FILLS_WINDOW: bool = false;
    /// Opens the window on every start, except when Windows starts the app. For apps that are mostly a window.
    const OPENS_WINDOW: bool = false;

    /// The app's own settings. Put `#[serde(default)]` on it, so that old files stay readable.
    type Settings: Serialize + DeserializeOwned + Default + Clone + PartialEq + Send;
    /// What the work shows in the window, see [`Work::publish`]. Use `()` for nothing.
    type View: Serialize + DeserializeOwned + Default;

    /// Does the work, on its own thread in the tray process. It starts when [`App::WHEN`] allows it and again after
    /// the settings change. Return soon after [`Work::stopped`] turns true. Returning `Ok` before that means there is
    /// nothing left to do until the user asks for an action. After an error it is tried again a bit later.
    fn work(work: &Work<Self>) -> Result<()>;

    /// Draws the app's buttons and most used settings, at the top of the window. The graphics card, keys, games and status are already there.
    fn window(ui: &mut egui::Ui, window: &mut Window<Self>);

    /// Whether the work has to start again after this change. If not, it gets [`Event::Settings`] and can read them
    /// with [`Work::latest_settings`]. Another graphics card always starts it again.
    fn restarts(_old: &Self::Settings, _new: &Self::Settings) -> bool {
        true
    }

    /// Settings to start with when there is no settings file yet, such as those of a version from before the framework.
    fn first_settings() -> Option<Settings<Self::Settings>> {
        None
    }

    /// Called in the tray before an action goes to the work. True means it is done. For things that need no work, like
    /// opening a folder. They must be quick, because the tray waits for them.
    fn quick(_settings: &Self::Settings, _action: &str) -> bool {
        false
    }

    /// Draws more of the app's own settings. They are hidden together with the framework's, see
    /// [`App::HIDE_SETTINGS`].
    fn settings(_ui: &mut egui::Ui, _window: &mut Window<Self>) {}

    /// Draws the left part of the bar at the bottom, see [`App::FILLS_WINDOW`].
    fn footer(_ui: &mut egui::Ui, _window: &mut Window<Self>) {}

    /// Called once, before the window is drawn for the first time. For fonts and colours.
    fn style(_context: &egui::Context) {}

    /// Draws what the work found, below all settings. Use it for anything that can get long.
    fn results(_ui: &mut egui::Ui, _window: &mut Window<Self>) {}
}

/// What the work has to work with.
pub struct Work<A: App> {
    pub settings: A::Settings,
    /// The open game, for [`When::InGame`].
    pub game: Option<Game>,
    pub(crate) gpu: String,
    pub(crate) link: Arc<Link>,
}

impl<A: App> Work<A> {
    /// The graphics card that the user chose.
    pub fn gpu(&self) -> Result<Gpu> {
        self.gpu_where(|_| true)
    }

    /// Like [`Work::gpu`], but the automatic choice only takes cards that pass the test.
    pub fn gpu_where(&self, able: impl Fn(&Gpu) -> bool) -> Result<Gpu> {
        let mut cards = gpu::list()?;
        cards.retain(|g| g.name == self.gpu || able(g));
        let gpu = gpu::choose(cards, &self.gpu).ok_or("no graphics card that can do this was found")?;
        log::<A>(&format!("using {}", gpu.name));
        self.link.set_gpu(&gpu.name);
        Ok(gpu)
    }

    /// Whether to return now. Check it at least every second or so.
    pub fn stopped(&self) -> bool {
        self.link.stopped()
    }

    /// Waits for an action or for the end. Use this instead of sleeping.
    pub fn wait(&self, time: Duration) -> Event {
        self.link.wait(time)
    }

    /// Asks for an action again, to go on later with what a game interrupted.
    pub fn again(&self, action: &str) {
        self.link.act(action);
    }

    /// The settings as they are now. They differ from `settings` after [`Event::Settings`].
    pub fn latest_settings(&self) -> A::Settings {
        serde_json::from_value(self.link.settings()).unwrap_or_else(|_| self.settings.clone())
    }

    /// The game that is open right now, checked twice a second. Needs [`App::WATCH_GAMES`].
    pub fn open_game(&self) -> Option<Game> {
        self.link.game()
    }

    /// Shows a warning next to the clock, and logs it. For things the user must know now.
    pub fn warn(&self, text: &str) {
        log::<A>(text);
        self.link.warn(text);
    }

    /// One line for the tray and the window.
    pub fn status(&self, text: impl Into<String>) {
        self.link.status(text.into(), false);
    }

    /// Like [`Work::status`], for something that is wrong while the rest of the work goes on. Shown in red.
    pub fn problem(&self, text: impl Into<String>) {
        self.link.status(text.into(), true);
    }

    /// Sends data to the window, which shows it right away.
    pub fn publish(&self, view: &A::View) {
        self.link.publish(serde_json::to_value(view).unwrap_or_default());
    }

    pub fn log(&self, text: &str) {
        log::<A>(text);
    }

    /// Where the app can keep its own files. They are removed with the app if the user agrees.
    pub fn data_folder(&self) -> Result<PathBuf> {
        let folder = system::data_folder(A::INFO.name).join("data");
        std::fs::create_dir_all(&folder).context("making the data folder")?;
        Ok(folder)
    }
}

fn log<A: App>(text: &str) {
    system::log(A::INFO.name, text);
}

/// Runs the app. This is all that `main` has to do.
pub fn run<A: App>() {
    std::panic::set_hook(Box::new(|info| log::<A>(&format!("crashed: {info}"))));
    let window = std::env::args().any(|a| a == "--window");
    if let Err(e) = if window { window::run::<A>() } else { tray::run::<A>() } {
        log::<A>(&format!("error: {e}"));
        std::process::exit(1);
    }
}
