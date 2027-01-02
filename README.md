# Second GPU framework

For small Windows tray apps in Rust that put a graphics card of your choice to work, like ClipTool and SemanticSearch. It is built from the parts those two have in common.

You write what the app does. The framework brings:

- a picker for the graphics card; "Automatic" prefers the one without a monitor
- noticing games by their window and path only, so nothing touches the game; Steam games are found by themselves, others can be added
- a tray icon, a window, hotkeys and a settings file, with only one copy running at a time
- starting, pausing and stopping the work, and trying again after a failure
- running your own code on the card (`compute`), or AI models (`ai`)
- a setup file with an uninstaller

## Start an app

```
cargo kit new MyApp        makes apps/my-app, a working app to change
cargo run -p my-app        runs it (on Windows)
cargo kit pack my-app      makes dist/MyApp-Setup-0.1.0.zip
cargo kit pack <folder>    the same for an app kept elsewhere, in its own dist/
```

Its name, description, icon colour and, if you want one, own `icon` are in its `Cargo.toml`. Files in `apps/my-app/files/` are installed next to the program.

## What you write

`apps/my-app/src/main.rs` implements `App`:

| Part | What it is |
| --- | --- |
| `WHEN` | `InGame` (a recorder), `OutOfGame` (heavy jobs) or `Always` |
| `ACTIONS` | What the user can ask for from the tray menu, with a key or with a button |
| `Settings` | Your own settings. They are saved for you, and a change restarts the work |
| `View` | What the work sends to the window with `work.publish` |
| `work` | The job, on its own thread. Use `work.wait` instead of sleeping, and return once `work.stopped()` is true |
| `window` | Your settings and buttons. `widgets` has rows, choices and folder lists |
| `results` | Optional: what the work found, below the settings |

Optional parts, for apps that need more:

| Part | What it does |
| --- | --- |
| `work.gpu_where` | "Automatic" only takes cards that pass a test, like having a video encoder |
| `work.warn`, `work.problem` | A warning next to the clock; a red status line while the work goes on |
| `window.send` and `Event::Message` | Sends text from the window to the work. `work.publish` brings the answer, usually well within 0.2 s |
| `window.keep` | Your own things that stay while the window is open, like typed text |
| `restarts` and `Event::Settings` | Settings that the work takes over without starting again; read them with `work.latest_settings` |
| `WATCH_GAMES` and `work.open_game` | For `Always`: work on during games, but know that one is open |
| `quick` | Actions that the tray does itself, like opening a folder |
| `Action::open` | A key that opens the window |
| `HIDE_SETTINGS`, `settings`, `window.settings_open` | `window` stays in place at the top, and all settings hide behind a button that you draw |
| `WHOLE_WINDOW` | `window` draws everything itself, and places the card picker, keys and games where it wants |
| `FILLS_WINDOW`, `footer`, `style` | For an app that is mostly its window: no margins, a bar at the bottom, own fonts and colours |
| `OPENS_WINDOW` | Starting the app opens its window, except when Windows starts it |

## Moving an older app onto it

- Keep the app's name, so that the installer updates the old version. An app that does get another name lists the earlier ones in `old_names`. The installer then closes and removes the old app and keeps its choices (starting with Windows, the shortcut on the desktop). Its settings and data stay where they were: the app takes them over, the settings in `first_settings` and the data when it starts.
- `first_settings` returns the old settings. It is asked only when there is no `settings.toml` yet.
- Under `[package.metadata.app]`: `old_windows` lists the window classes of older versions, which the app and the installer close; `old_settings` and `data` list files and folders that go when the user also deletes the settings. `build/src/lib.rs` shows how to write them.
- The installer puts `name`.exe in place, whatever the package is called. The program file must have the package's name, so don't set another name under `[[bin]]`.

If `work` returns an error it runs again after 5 seconds, then 10, up to a minute. Return `Ok` when there is nothing left to do.

`apps/duplicate-finder` is a complete example: it fingerprints files on the card and lists the ones you have twice. It never deletes anything.

## Running things on the card

- `compute::Compute` runs HLSL compute shaders through Direct3D 11. It works on any card and needs no extra files. Keep each run far below two seconds, or Windows resets the card.
- `ai::open` opens ONNX models through DirectML. Turn on the `ai` feature of `second-gpu`, and put `onnxruntime.dll` (Microsoft.ML.OnnxRuntime.DirectML 1.24.4) and `DirectML.dll` (Microsoft.AI.DirectML 1.15.4) in the app's `files` folder.
- Video recording is not part of this. ClipTool has it, in `src/win`.

## Where apps keep things

Settings: `%APPDATA%\<App>\settings.toml`. Log and data: `%LOCALAPPDATA%\<App>`.

## Building

On Windows: Rust, and [NSIS](https://nsis.sourceforge.io) for setup files. Without NSIS, `pack` makes a plain zip.
On Linux: also the `x86_64-pc-windows-gnu` target, mingw-w64 and `nsis`; add `--target x86_64-pc-windows-gnu` to cargo commands, except `cargo kit`.

Tests: `cargo test --workspace`, or on Linux `cargo test -p second-gpu -p second-gpu-build -p kit`, because the example app is for Windows only. In Wine, the shader test needs Microsoft's own `d3dcompiler_47.dll`.

## Apps built on it

[ClipTool](https://github.com/RicardoCst/ClipTool), and SemanticSearch, which is not public. An app in its own repository names the exact commit it was made for, so that later changes here can't break it:

```toml
second-gpu = { git = "https://github.com/RicardoCst/second-gpu-framework", rev = "c11f6feb2db579e84dbfeec2bb72351965239cfd" }
```

## Licence

[MIT](LICENSE). The libraries it uses come from crates.io and keep their own licences.
