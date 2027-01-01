//! Decides from a program's path whether it is a game, and what to call it.

/// A running game.
#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    /// The window's handle.
    pub window: isize,
    pub pid: u32,
    pub path: String,
    pub name: String,
}

/// Things that Steam installs next to games but that are not games.
const NOT_GAMES: [&str; 14] = [
    "launcher.exe",
    "gaijin_net_agent.exe",
    "bpreport.exe",
    "steam.exe",
    "steamwebhelper.exe",
    "wallpaper32.exe",
    "wallpaper64.exe",
    "ui32.exe",
    "vrserver.exe",
    "vrmonitor.exe",
    "vrcompositor.exe",
    "obs64.exe",
    "unitycrashhandler64.exe",
    "crashreportclient.exe",
];

/// Games that are also installed without Steam.
const KNOWN: [(&str, &str); 1] = [("aces.exe", "War Thunder")];

fn matches(path: &str, entry: &str) -> bool {
    let entry = entry.trim().to_lowercase().replace('/', "\\");
    !entry.is_empty() && (path == entry || path.rsplit('\\').next() == Some(&entry))
}

/// `extra` and `ignored` hold program names or full paths. The user's choices win.
pub fn name(path: &str, extra: &[String], ignored: &[String]) -> Option<String> {
    let lower = path.to_lowercase();
    let exe = lower.rsplit('\\').next()?;
    if ignored.iter().any(|e| matches(&lower, e)) {
        return None;
    }
    let wanted = extra.iter().any(|e| matches(&lower, e));
    if !wanted && NOT_GAMES.contains(&exe) {
        return None;
    }
    if let Some((_, name)) = KNOWN.iter().find(|(e, _)| *e == exe) {
        return Some(name.to_string());
    }
    // Lowercasing can change the length of some letters, so split the original by folder instead of by position.
    let parts: Vec<&str> = path.split('\\').collect();
    let steam = parts.windows(2).position(|w| {
        w[0].eq_ignore_ascii_case("steamapps") && w[1].eq_ignore_ascii_case("common")
    });
    if let Some(folder) = steam
        .and_then(|i| parts.get(i + 2))
        .filter(|_| steam.unwrap() + 3 < parts.len())
    {
        return Some(folder.to_string());
    }
    wanted.then(|| {
        parts
            .last()
            .unwrap()
            .rsplit_once('.')
            .map_or(*parts.last().unwrap(), |(n, _)| n)
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(path: &str) -> Option<String> {
        name(path, &[], &[])
    }

    #[test]
    fn steam_games() {
        let wt = r"D:\SteamLibrary\steamapps\common\War Thunder\win64\aces.exe";
        assert_eq!(plain(wt).as_deref(), Some("War Thunder"));
        assert_eq!(
            plain(r"C:\Program Files (x86)\Steam\SteamApps\Common\Hades\Hades.exe").as_deref(),
            Some("Hades")
        );
        assert_eq!(
            plain(r"D:\SteamLibrary\steamapps\common\War Thunder\launcher.exe"),
            None
        );
        assert_eq!(plain(r"D:\SteamLibrary\steamapps\common\stray.exe"), None);
        assert_eq!(plain(r"C:\Windows\explorer.exe"), None);
    }

    #[test]
    fn other_programs_and_choices() {
        assert_eq!(
            plain(r"C:\Games\WarThunder\win64\aces.exe").as_deref(),
            Some("War Thunder")
        );
        let mc = r"C:\Java\bin\javaw.exe";
        assert_eq!(
            name(mc, &["JavaW.exe".into()], &[]).as_deref(),
            Some("javaw")
        );
        assert_eq!(
            name(mc, &["c:/java/bin/javaw.exe".into()], &[]).as_deref(),
            Some("javaw")
        );
        assert_eq!(name(mc, &[" ".into()], &[]), None);
        let hades = r"C:\Steam\steamapps\common\Hades\Hades.exe";
        assert_eq!(name(hades, &[], &["hades.exe".into()]), None);
    }
}
