//! Decides when the app's work starts, stops and tries again. Knows nothing about Windows, so it can be tested.

use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, OnceLock},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use crate::{Game, Result};

/// When an app works.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum When {
    Always,
    /// Only while a game is open, like a recorder.
    InGame,
    /// Only while no game is open, like anything that keeps the card or the disk busy.
    OutOfGame,
}

/// What ended a [`crate::Work::wait`].
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Return from `work` soon.
    Stop,
    /// The user chose this action.
    Action(String),
    /// The window sent this, see `Window::send`.
    Message(String),
    /// The settings changed in a way that didn't need a restart, see [`crate::App::restarts`].
    Settings,
    /// The time is over.
    Timeout,
}

/// Shared by the tray and the thread that does the work.
#[derive(Default)]
pub struct Link {
    inside: Mutex<Inside>,
    changed: Condvar,
    /// Tells the tray that there is something to pass on now.
    wake: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

#[derive(Default)]
struct Inside {
    stop: bool,
    /// Actions and messages, in order.
    events: VecDeque<Event>,
    settings_changed: bool,
    settings: serde_json::Value,
    game: Option<Game>,
    warnings: Vec<String>,
    status: String,
    problem: bool,
    gpu: String,
    view: serde_json::Value,
}

impl Link {
    pub fn stopped(&self) -> bool {
        self.inside.lock().unwrap().stop
    }

    pub fn wait(&self, time: Duration) -> Event {
        let inside = self.inside.lock().unwrap();
        let (mut inside, _) = self.changed.wait_timeout_while(inside, time, |i| !i.stop && !i.settings_changed && i.events.is_empty()).unwrap();
        if inside.stop {
            return Event::Stop;
        }
        if std::mem::take(&mut inside.settings_changed) {
            return Event::Settings;
        }
        inside.events.pop_front().unwrap_or(Event::Timeout)
    }

    pub fn act(&self, action: &str) {
        self.add(Event::Action(action.into()));
    }

    fn add(&self, event: Event) {
        let mut inside = self.inside.lock().unwrap();
        // Pressing a button ten times means wanting it once.
        if !inside.events.contains(&event) {
            inside.events.push_back(event);
        }
        self.changed.notify_all();
    }

    /// Set once, by the tray.
    pub fn on_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.wake.set(Box::new(wake));
    }

    fn wake(&self) {
        if let Some(wake) = self.wake.get() {
            wake();
        }
    }

    /// Passes on settings that don't need a restart. `tell` is false for the ones that the work starts with.
    pub fn set_settings(&self, settings: serde_json::Value, tell: bool) {
        let mut inside = self.inside.lock().unwrap();
        (inside.settings, inside.settings_changed) = (settings, tell);
        self.changed.notify_all();
    }

    pub fn settings(&self) -> serde_json::Value {
        self.inside.lock().unwrap().settings.clone()
    }

    pub fn game(&self) -> Option<Game> {
        self.inside.lock().unwrap().game.clone()
    }

    pub fn warn(&self, text: &str) {
        self.inside.lock().unwrap().warnings.push(text.into());
        self.wake();
    }

    pub fn warnings(&self) -> Vec<String> {
        std::mem::take(&mut self.inside.lock().unwrap().warnings)
    }

    pub fn status(&self, text: String, problem: bool) {
        let mut inside = self.inside.lock().unwrap();
        (inside.status, inside.problem) = (text, problem);
    }

    /// The card that the work uses.
    pub fn set_gpu(&self, name: &str) {
        self.inside.lock().unwrap().gpu = name.into();
    }

    pub fn gpu(&self) -> String {
        self.inside.lock().unwrap().gpu.clone()
    }

    pub fn publish(&self, view: serde_json::Value) {
        self.inside.lock().unwrap().view = view;
        self.wake();
    }

    pub fn view(&self) -> serde_json::Value {
        self.inside.lock().unwrap().view.clone()
    }
}

/// Starts a thread that does the work.
pub type Start<'a> = &'a mut dyn FnMut(Arc<Link>, Option<Game>) -> JoinHandle<Result<()>>;

pub struct Supervisor {
    when: When,
    pub link: Arc<Link>,
    thread: Option<JoinHandle<Result<()>>>,
    started: Instant,
    pub game: Option<Game>,
    /// The work returned by itself and has nothing left to do.
    finished: bool,
    failures: u32,
    retry: Option<Instant>,
    error: String,
}

impl Supervisor {
    pub fn new(when: When) -> Self {
        Self {
            when,
            link: Arc::default(),
            thread: None,
            started: Instant::now(),
            game: None,
            finished: false,
            failures: 0,
            retry: None,
            error: String::new(),
        }
    }

    fn allowed(&self) -> bool {
        match self.when {
            When::Always => true,
            When::InGame => self.game.is_some(),
            When::OutOfGame => self.game.is_none(),
        }
    }

    pub fn working(&self) -> bool {
        self.thread.is_some() && !self.link.stopped()
    }

    /// The game in front, or else the last one for as long as `open` says so. Another window in front, such as on
    /// Alt+Tab, doesn't end a game.
    pub fn still(&self, front: Option<Game>, open: impl Fn(&Game) -> bool) -> Option<Game> {
        front.or_else(|| self.game.clone().filter(open))
    }

    fn stop(&self) {
        self.link.inside.lock().unwrap().stop = true;
        self.link.changed.notify_all();
    }

    /// Stops the work, and lets it start again with new settings.
    pub fn restart(&mut self) {
        self.stop();
        (self.finished, self.retry, self.failures) = (false, None, 0);
    }

    /// Passes an action on. False if the app can't work now.
    pub fn act(&mut self, action: &str) -> bool {
        self.pass(Event::Action(action.into()))
    }

    /// Passes a message from the window on. False if the app can't work now.
    pub fn message(&mut self, text: &str) -> bool {
        self.pass(Event::Message(text.into()))
    }

    fn pass(&mut self, event: Event) -> bool {
        if !self.allowed() {
            return false;
        }
        self.link.add(event);
        (self.finished, self.retry) = (false, None);
        true
    }

    /// Call this about once a second. Returns a problem that the user should hear about.
    pub fn tick(&mut self, now: Instant, game: Option<Game>, start: Start) -> Option<String> {
        if self.when == When::InGame && game.as_ref().map(|g| g.window) != self.game.as_ref().map(|g| g.window) {
            // Another game is new work.
            self.restart();
        }
        self.link.inside.lock().unwrap().game = game.clone();
        self.game = game;
        if !self.allowed() {
            self.stop();
        }
        let mut warning = None;
        if self.thread.as_ref().is_some_and(|t| t.is_finished()) {
            let result = self.thread.take().unwrap().join().unwrap_or_else(|_| Err("it crashed".into()));
            let stopped = self.link.stopped();
            match result {
                Ok(()) => {
                    self.finished = !stopped && self.link.inside.lock().unwrap().events.is_empty();
                    self.failures = 0;
                }
                Err(e) => {
                    if now.duration_since(self.started) > Duration::from_secs(60) {
                        self.failures = 0;
                    }
                    self.failures += 1;
                    self.retry = Some(now + Duration::from_secs(5 * self.failures.min(12) as u64));
                    // Say it once. A driver restart, for example, fixes itself on the next try.
                    if self.failures == 2 {
                        warning = Some(e.clone());
                    }
                    self.error = e;
                }
            }
        }
        if self.retry.is_some_and(|t| now >= t) {
            self.retry = None;
        }
        if self.thread.is_none() && self.allowed() && !self.finished && self.retry.is_none() {
            {
                let mut inside = self.link.inside.lock().unwrap();
                inside.stop = false;
                (inside.status, inside.problem) = (String::new(), false);
            }
            self.started = now;
            self.thread = Some(start(self.link.clone(), self.game.clone()));
        }
        warning
    }

    /// The error of the last try, while waiting for the next one.
    pub fn error(&self) -> Option<&str> {
        self.retry.map(|_| self.error.as_str())
    }

    /// Whether the status is about something that went wrong.
    pub fn failed(&self) -> bool {
        self.allowed() && (self.error().is_some() || self.link.inside.lock().unwrap().problem)
    }

    pub fn status(&self) -> String {
        if !self.allowed() {
            return match &self.game {
                Some(game) => format!("Paused while {} is open", game.name),
                None => "Waiting for a game".into(),
            };
        }
        if let Some(error) = self.error() {
            return format!("Trying again soon. {error}");
        }
        let status = self.link.inside.lock().unwrap().status.clone();
        match (status.is_empty(), self.finished) {
            (false, _) => status,
            (true, true) => "Done".into(),
            (true, false) => "Starting".into(),
        }
    }

    /// Stops the work for good, and gives it a few seconds to clean up.
    pub fn quit(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let end = Instant::now() + Duration::from_secs(5);
            while !thread.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, thread};

    use super::*;

    fn game(window: isize) -> Option<Game> {
        Some(Game { window, pid: 1, path: String::new(), name: format!("Game {window}") })
    }

    /// Runs a supervisor whose work reports what happens to it.
    struct Test {
        supervisor: Supervisor,
        now: Instant,
        work: fn(&Link, &mpsc::Sender<String>) -> Result<()>,
        said: (mpsc::Sender<String>, mpsc::Receiver<String>),
    }

    fn until_stopped(link: &Link, say: &mpsc::Sender<String>) -> Result<()> {
        say.send("start".into()).unwrap();
        loop {
            match link.wait(Duration::from_secs(20)) {
                Event::Stop => return Ok(()),
                Event::Action(a) => say.send(a).unwrap(),
                Event::Message(m) => say.send(format!("message {m}")).unwrap(),
                Event::Settings => say.send(format!("settings {}", link.settings())).unwrap(),
                Event::Timeout => return Err("nobody stopped it".into()),
            }
        }
    }

    impl Test {
        fn new(when: When, work: fn(&Link, &mpsc::Sender<String>) -> Result<()>) -> Self {
            Self { supervisor: Supervisor::new(when), now: Instant::now(), work, said: mpsc::channel() }
        }

        /// One tick, `seconds` after the last one, once any ending thread has ended.
        fn tick(&mut self, seconds: u64, game: Option<Game>) -> Option<String> {
            self.now += Duration::from_secs(seconds);
            let (work, say) = (self.work, self.said.0.clone());
            self.supervisor.tick(self.now, game, &mut |link, _| {
                let say = say.clone();
                thread::spawn(move || work(&link, &say))
            })
        }

        fn settle(&self) {
            let end = Instant::now() + Duration::from_secs(10);
            while self.supervisor.thread.as_ref().is_some_and(|t| !t.is_finished()) {
                assert!(Instant::now() < end, "the work did not end");
                thread::sleep(Duration::from_millis(1));
            }
        }

        fn next(&self) -> String {
            self.said.1.recv_timeout(Duration::from_secs(10)).unwrap()
        }
    }

    #[test]
    fn pauses_for_games() {
        let mut t = Test::new(When::OutOfGame, until_stopped);
        t.tick(1, None);
        assert_eq!(t.next(), "start");
        t.tick(1, game(1));
        t.settle();
        t.tick(1, game(1));
        assert!(!t.supervisor.working());
        assert_eq!(t.supervisor.status(), "Paused while Game 1 is open");
        assert!(!t.supervisor.act("scan"));
        t.tick(1, None);
        assert_eq!(t.next(), "start");
        assert!(t.supervisor.act("scan"));
        assert_eq!(t.next(), "scan");
        t.supervisor.quit();
    }

    #[test]
    fn messages_and_settings_reach_the_work_while_it_runs() {
        let mut t = Test::new(When::Always, until_stopped);
        // A running game doesn't stop it, but it can see the game.
        t.tick(1, game(7));
        assert_eq!(t.next(), "start");
        assert_eq!(t.supervisor.link.game(), game(7));
        t.supervisor.message("a cat");
        t.supervisor.message("a cat on a sofa");
        assert_eq!((t.next(), t.next()), ("message a cat".into(), "message a cat on a sofa".into()));
        t.supervisor.link.set_settings(5.into(), true);
        assert_eq!(t.next(), "settings 5");
        assert!(t.supervisor.working());
        t.supervisor.quit();
    }

    #[test]
    fn follows_games() {
        let mut t = Test::new(When::InGame, until_stopped);
        t.tick(1, None);
        assert_eq!(t.supervisor.status(), "Waiting for a game");
        t.tick(1, game(1));
        assert_eq!(t.next(), "start");
        // The new work starts in the tick that finds the old work ended, which can already be the first.
        let end = Instant::now() + Duration::from_secs(10);
        while t.said.1.try_recv().is_err() {
            assert!(Instant::now() < end, "the second game was not picked up");
            t.tick(1, game(2));
            thread::sleep(Duration::from_millis(5));
        }
        t.tick(1, None);
        t.settle();
        assert!(!t.supervisor.working());
    }

    #[test]
    fn goes_on_while_another_window_is_in_front() {
        let mut t = Test::new(When::InGame, until_stopped);
        t.tick(1, game(1));
        assert_eq!(t.next(), "start");
        for _ in 0..5 {
            let now = t.supervisor.still(None, |_| true);
            t.tick(1, now);
            assert!(t.supervisor.working());
        }
        assert!(t.said.1.try_recv().is_err(), "it started again");
        let now = t.supervisor.still(None, |_| false);
        t.tick(1, now);
        assert!(!t.supervisor.working());
        t.settle();
    }

    #[test]
    fn finished_work_starts_again_only_when_asked() {
        let mut t = Test::new(When::Always, |link, say| {
            while let Event::Action(a) = link.wait(Duration::ZERO) {
                say.send(a).unwrap();
            }
            say.send("end".into()).unwrap();
            Ok(())
        });
        t.tick(1, None);
        assert_eq!(t.next(), "end");
        t.settle();
        t.tick(1, None);
        t.tick(1, None);
        assert_eq!(t.supervisor.status(), "Done");
        assert!(t.said.1.try_recv().is_err());
        t.supervisor.act("scan");
        t.supervisor.act("scan");
        t.tick(1, None);
        assert_eq!((t.next(), t.next()), ("scan".into(), "end".into()));
        t.settle();
        t.supervisor.restart();
        t.tick(1, None);
        assert_eq!(t.next(), "end");
    }

    #[test]
    fn failures_wait_longer_and_warn_once() {
        let mut t = Test::new(When::Always, |_, say| {
            say.send("try".into()).unwrap();
            Err("no card".into())
        });
        t.tick(1, None);
        let mut warnings = 0;
        for wait in [5, 10, 15] {
            assert_eq!(t.next(), "try");
            t.settle();
            warnings += t.tick(1, None).is_some() as u32;
            assert_eq!(t.supervisor.status(), "Trying again soon. no card");
            t.tick(wait - 1, None);
            assert!(t.said.1.try_recv().is_err(), "too early");
            t.tick(1, None);
        }
        assert_eq!(warnings, 1);
    }

    #[test]
    fn a_crash_is_a_failure() {
        let mut t = Test::new(When::Always, |_, _| panic!("expected in this test"));
        t.tick(1, None);
        t.settle();
        t.tick(1, None);
        assert_eq!(t.supervisor.error(), Some("it crashed"));
    }
}
