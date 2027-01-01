//! Framework for small Windows tray apps that work on a graphics card you choose.
//!
//! An app says when it wants to work, does its work in [`App::work`] and draws its part of the window in
//! [`App::window`]. The framework does the rest: the tray icon, the settings file and window, choosing the card,
//! noticing games, hotkeys, one running copy, the log, and trying again after a failure.
//!
//! The tray and the window are two processes of the same program, so the part that runs all day stays small.

#![cfg_attr(not(windows), allow(dead_code))]

mod games;
mod hotkey;
mod picture;
mod settings;
mod supervisor;

#[cfg(windows)]
#[cfg(feature = "ai")]
pub mod ai;
#[cfg(windows)]
mod app;
#[cfg(windows)]
pub mod compute;
#[cfg(windows)]
mod detect;
#[cfg(windows)]
pub mod gpu;
#[cfg(windows)]
pub mod system;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
pub mod widgets;
#[cfg(windows)]
mod window;

pub use games::Game;
pub use settings::Settings;
pub use supervisor::{Event, When};
#[cfg(windows)]
pub use {
    app::{Action, App, Work, run},
    eframe::egui,
    window::Window,
};
pub use {bytemuck, serde};

pub type Result<T> = std::result::Result<T, String>;

/// Adds what was being done to an error.
pub trait Context<T> {
    fn context(self, what: &str) -> Result<T>;
}

impl<T, E: std::fmt::Display> Context<T> for std::result::Result<T, E> {
    fn context(self, what: &str) -> Result<T> {
        self.map_err(|e| format!("{what}: {e}"))
    }
}

/// Who the app is. Make it with [`info!`], which reads it from the app's `Cargo.toml`.
#[derive(Clone, Copy, Debug)]
pub struct Info {
    /// Also names the settings folder and the program, so changing it later loses the settings.
    pub name: &'static str,
    pub version: &'static str,
    /// Of the tray icon while working, as `rrggbb`.
    pub color: &'static str,
    /// Window classes of versions from before the framework, separated by commas. They are closed at the start.
    pub old_windows: &'static str,
    /// The window's picture, 64 by 64 pixels as RGBA.
    pub icon: &'static [u8],
}

/// The app's name, version and colour. Needs `second_gpu_build::app()` in the app's `build.rs`.
#[macro_export]
macro_rules! info {
    () => {
        $crate::Info {
            name: env!("SECOND_GPU_NAME"),
            version: env!("CARGO_PKG_VERSION"),
            color: env!("SECOND_GPU_COLOR"),
            old_windows: env!("SECOND_GPU_OLD_WINDOWS"),
            icon: include_bytes!(concat!(env!("OUT_DIR"), "/icon.rgba")),
        }
    };
}
