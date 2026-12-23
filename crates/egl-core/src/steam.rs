//! Finding Steam, its libraries, the games in them and its user folders.

use crate::catalog::SteamApp;
use crate::vdf;
use std::path::{Path, PathBuf};

/// Where a game was found.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct GameInstall {
    pub appid: u32,
    /// The Steam library that holds it (its steamapps folder's parent).
    pub library: PathBuf,
    /// The game's own folder.
    pub dir: PathBuf,
    pub exe: PathBuf,
    /// Found from a folder the player picked, not from Steam.
    pub manual: bool,
    /// Linux, a copy Steam did not install: the player's own non-Steam entry for its exe. Steam
    /// runs the game as that id, and `library` is the one holding the id's Proton prefix.
    pub shortcut: Option<u32>,
}

impl GameInstall {
    /// The id Steam runs this copy as: the app, or the player's non-Steam entry for it.
    pub fn steam_id(&self) -> u32 {
        self.shortcut.unwrap_or(self.appid)
    }

    /// Whether Steam installed this copy: its manifest names this folder.
    fn steam_installed(&self) -> bool {
        !self.library.as_os_str().is_empty()
            && steam_installdir(&self.library, self.appid)
                .is_some_and(|d| same_folder(&self.library.join("steamapps").join("common").join(d), &self.dir))
    }

    /// This copy as Steam can run it on Linux: one Steam did not install has no app to start, so
    /// it goes through the player's non-Steam entry for its exe, when there is one.
    pub fn through_shortcut(mut self, roots: &[PathBuf]) -> GameInstall {
        // Play and setup go through the first Steam, so only its entries count.
        let Some(root) = roots.first().filter(|_| !self.steam_installed()) else { return self };
        let libs = libraries(root);
        let home = |id: u32| libs.iter().find(|l| l.join(format!("steamapps/compatdata/{id}")).is_dir());
        let ids = crate::shortcuts::ids_for_exe(root, &self.exe);
        // An entry that ran already (it has a prefix) before one that did not.
        if let Some(&id) = ids.iter().find(|id| home(**id).is_some()).or(ids.first()) {
            self.library = home(id).unwrap_or(root).clone();
            self.shortcut = Some(id);
        }
        self
    }
}

/// Steam folders that exist on this PC, best first.
pub fn steam_roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        use winreg::{enums::HKEY_CURRENT_USER, enums::HKEY_LOCAL_MACHINE, RegKey};
        if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Valve\Steam") {
            if let Ok(p) = k.get_value::<String, _>("SteamPath") {
                out.push(PathBuf::from(p.replace('/', "\\")));
            }
        }
        if let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\WOW6432Node\Valve\Steam") {
            if let Ok(p) = k.get_value::<String, _>("InstallPath") {
                out.push(PathBuf::from(p));
            }
        }
        out.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
    }
    #[cfg(not(windows))]
    if let Some(home) = dirs::home_dir() {
        out.push(home.join(".local/share/Steam"));
        out.push(home.join(".steam/steam"));
        out.push(home.join(".steam/debian-installation"));
        out.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
        out.push(home.join("snap/steam/common/.local/share/Steam"));
    }
    dedupe(out.into_iter().filter(|p| p.join("steamapps").is_dir()).collect())
}

/// How a Steam folder was installed (Linux): the Flatpak and the Snap are started through
/// `flatpak` and `snap`; any other is the `steam` on PATH.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamKind {
    Native,
    Flatpak,
    Snap,
}

pub fn steam_kind(steam: &Path) -> SteamKind {
    let p = steam.to_string_lossy().replace('\\', "/");
    if p.contains("/.var/app/com.valvesoftware.Steam/") {
        SteamKind::Flatpak
    } else if p.contains("/snap/steam/") {
        SteamKind::Snap
    } else {
        SteamKind::Native
    }
}

/// Whether two paths are the same folder (case and slashes aside when they do not exist).
pub fn same_folder(a: &Path, b: &Path) -> bool {
    if let (Ok(a), Ok(b)) = (a.canonicalize(), b.canonicalize()) {
        return a == b;
    }
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches(['/', '\\']).to_lowercase().replace('\\', "/");
    norm(a) == norm(b)
}

fn dedupe(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for p in paths {
        if !out.iter().any(|q| same_folder(q, &p)) {
            out.push(p);
        }
    }
    out
}

/// Library folders named in the text of libraryfolders.vdf, in file order.
/// Reads the nested format and the older flat one. Bad text yields nothing.
pub fn parse_library_folders(text: &str) -> Vec<PathBuf> {
    let Ok(root) = vdf::parse_text(text) else { return Vec::new() };
    let Some(lf) = root.map("libraryfolders") else { return Vec::new() };
    lf.0.iter()
        .filter_map(|(_, v)| match v {
            vdf::Value::Map(m) => m.str("path").map(PathBuf::from),
            vdf::Value::Str(s) if s.contains(['/', '\\']) => Some(PathBuf::from(s)),
            _ => None,
        })
        .collect()
}

/// The Steam folder itself, then every library it lists that exists.
pub fn libraries(steam: &Path) -> Vec<PathBuf> {
    let mut out = vec![steam.to_path_buf()];
    if let Ok(text) = std::fs::read_to_string(steam.join("steamapps/libraryfolders.vdf")) {
        out.extend(parse_library_folders(&text).into_iter().filter(|p| p.join("steamapps").is_dir()));
    }
    dedupe(out)
}

/// The installdir of an app manifest, when it names that app (or none) and
/// is a plain folder name.
pub fn manifest_installdir(text: &str, appid: u32) -> Option<String> {
    let root = vdf::parse_text(text).ok()?;
    let state = root.map("AppState")?;
    if let Some(id) = state.str("appid") {
        if id.trim() != appid.to_string() {
            return None;
        }
    }
    let dir = state.str("installdir")?.trim();
    let plain = !dir.is_empty() && dir != "." && dir != ".." && !dir.contains(['/', '\\', ':']);
    plain.then(|| dir.to_string())
}

/// The game's exe inside dir, when it is there.
pub fn exe_in(dir: &Path, app: &SteamApp) -> Option<PathBuf> {
    let exe = dir.join(&app.exe);
    exe.is_file().then_some(exe)
}

/// The folder name Steam's manifest gives the app in this library, when Steam installed it there.
fn steam_installdir(library: &Path, appid: u32) -> Option<String> {
    let text = std::fs::read_to_string(library.join(format!("steamapps/appmanifest_{appid}.acf"))).ok()?;
    manifest_installdir(&text, appid)
}

/// Looks for the apps in every library, in the order they are listed (the catalog lists the
/// version players use most first). One Steam has a manifest for wins over one found only by its
/// folder name: both SFxT versions use the same folder and exe.
pub fn find_game(roots: &[PathBuf], apps: &[SteamApp]) -> Option<GameInstall> {
    let libs: Vec<PathBuf> = dedupe(roots.iter().flat_map(|r| libraries(r)).collect());
    let at = |app: &SteamApp, lib: &Path, folder: &str| {
        let dir = lib.join("steamapps").join("common").join(folder);
        let exe = exe_in(&dir, app)?;
        Some(GameInstall { appid: app.appid, library: lib.to_path_buf(), dir, exe, manual: false, shortcut: None })
    };
    let pairs = || apps.iter().flat_map(|app| libs.iter().map(move |lib| (app, lib)));
    pairs()
        .find_map(|(app, lib)| at(app, lib, &steam_installdir(lib, app.appid)?))
        .or_else(|| pairs().find_map(|(app, lib)| app.folders.iter().find_map(|f| at(app, lib, f))))
}

/// A folder the player picked: the game folder, or the folder that holds the
/// exe (so SFV's Binaries\Win64 also works). When several apps fit, the one Steam installed there.
pub fn from_folder(picked: &Path, apps: &[SteamApp]) -> Option<GameInstall> {
    let mut fits: Vec<GameInstall> = apps.iter().filter_map(|app| picked_app(picked, app)).collect();
    let by_steam = fits.iter().position(GameInstall::steam_installed);
    (!fits.is_empty()).then(|| fits.swap_remove(by_steam.unwrap_or(0)))
}

fn picked_app(picked: &Path, app: &SteamApp) -> Option<GameInstall> {
    let dir = picked.ancestors().take(4).find(|d| exe_in(d, app).is_some())?.to_path_buf();
    let library = dir
        .ancestors()
        .find(|a| a.file_name().is_some_and(|n| n.eq_ignore_ascii_case("steamapps")))
        .and_then(|s| s.parent())
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let exe = exe_in(&dir, app)?;
    Some(GameInstall { appid: app.appid, library, dir, exe, manual: true, shortcut: None })
}

/// userdata/<id> folders of accounts that logged in here (0 is a placeholder).
pub fn users(steam: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(steam.join("userdata"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            !name.is_empty() && name != "0" && name.bytes().all(|b| b.is_ascii_digit()) && p.join("config").is_dir()
        })
        .collect();
    out.sort();
    out
}

/// The game's Proton prefix (Linux): <library>/steamapps/compatdata/<steam id>/pfx.
pub fn proton_prefix(game: &GameInstall) -> PathBuf {
    game.library.join(format!("steamapps/compatdata/{}/pfx", game.steam_id()))
}

/// The exe names of the running processes, lower case (Windows). One snapshot takes a few
/// milliseconds; tasklist took seconds on a busy PC, and the window waited for it.
#[cfg(windows)]
pub fn process_names() -> Vec<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut names = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return names };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let end = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                names.push(String::from_utf16_lossy(&e.szExeFile[..end]).trim().to_lowercase());
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    names
}

/// Whether Steam is running. Steam rewrites shortcuts.vdf and localconfig.vdf
/// from memory when it exits, so they are only edited while it is closed.
pub fn steam_running() -> bool {
    #[cfg(windows)]
    {
        process_names().iter().any(|n| n == "steam.exe")
    }
    #[cfg(not(windows))]
    {
        // Not pgrep: it also lists zombies, and a `steam -shutdown` that exited stays one until
        // its parent waits for it.
        std::fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| {
            e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
                && std::fs::read_to_string(e.path().join("stat")).is_ok_and(|s| live_process_name(&s) == Some("steam"))
        })
    }
}

/// The command name in the text of /proc/<pid>/stat, when the process is alive (not a zombie
/// or dead). The name is in parentheses and may itself hold spaces and parentheses.
#[cfg(any(not(windows), test))]
fn live_process_name(stat: &str) -> Option<&str> {
    let (head, rest) = stat.rsplit_once(')')?;
    let (_, name) = head.split_once('(')?;
    let state = rest.split_whitespace().next()?;
    (!matches!(state, "Z" | "X" | "x")).then_some(name)
}

/// Which of these exe file names (case ignored) are running now: one look at
/// the process list. On Linux a Proton game shows its Windows exe name in the
/// command line, so that is matched too.
pub fn running(names: &[String]) -> Vec<String> {
    let names: Vec<String> = names.iter().filter(|n| !n.is_empty()).map(|n| n.to_lowercase()).collect();
    if names.is_empty() {
        return Vec::new();
    }
    #[cfg(windows)]
    let list = process_names().join("\n");
    #[cfg(not(windows))]
    let list = std::process::Command::new("ps")
        .args(["-eo", "args="])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase())
        .unwrap_or_default();
    running_in(&list, &names)
}

/// The names found in a process listing as whole file names: after a quote,
/// a path separator or the line start, and before a quote, a space or the
/// line end.
fn running_in(list: &str, names: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for n in names {
        let hit = list.lines().any(|l| {
            l.match_indices(n.as_str()).any(|(i, _)| {
                let before = l[..i].chars().last();
                let after = l[i + n.len()..].chars().next();
                matches!(before, None | Some('"' | '\\' | '/' | ' ')) && matches!(after, None | Some('"' | ' '))
            })
        });
        if hit && !out.contains(n) {
            out.push(n.clone());
        }
    }
    out
}

/// The command that runs this Steam: its steam.exe (Windows); on Linux `steam` from PATH, or
/// through `flatpak` / `snap` for those installs.
pub fn steam_command(steam: &Path) -> std::process::Command {
    use std::process::Command;
    if cfg!(windows) {
        return Command::new(steam.join("steam.exe"));
    }
    match steam_kind(steam) {
        SteamKind::Native => Command::new("steam"),
        SteamKind::Flatpak => {
            let mut c = Command::new("flatpak");
            c.args(["run", "com.valvesoftware.Steam"]);
            c
        }
        SteamKind::Snap => {
            let mut c = Command::new("snap");
            c.args(["run", "steam"]);
            c
        }
    }
}

/// Starts the command without waiting for it. On Linux a thread waits for it, so it does not
/// stay behind as a zombie once it exits: a zombie named steam looks like a running Steam.
pub fn spawn_reaped(cmd: &mut std::process::Command) -> std::io::Result<u32> {
    #[allow(unused_mut)]
    let mut child = cmd.spawn()?;
    let pid = child.id();
    #[cfg(not(windows))]
    std::thread::spawn(move || child.wait());
    Ok(pid)
}

/// Asks this Steam to close, without waiting.
pub fn ask_shutdown(steam: &Path) {
    let _ = spawn_reaped(steam_command(steam).arg("-shutdown"));
}

/// Asks Steam to close and waits up to `wait` for it to go.
pub fn shutdown_steam(steam: &Path, wait: std::time::Duration) -> bool {
    ask_shutdown(steam);
    let end = std::time::Instant::now() + wait;
    while std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if !steam_running() {
            return true;
        }
    }
    false
}

pub fn start_steam(steam: &Path) {
    let _ = spawn_reaped(&mut steam_command(steam));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vdf::Bin;

    fn app(appid: u32, exe: &str, folder: &str) -> SteamApp {
        SteamApp { appid, exe: exe.into(), folders: vec![folder.into()], label: None }
    }

    #[test]
    fn zombies_are_not_running() {
        assert_eq!(live_process_name("1234 (steam) S 1 1234 1234 0 -1"), Some("steam"));
        assert_eq!(live_process_name("1234 (steam) Z 999 1234 1234 0 -1"), None);
        assert_eq!(live_process_name("77 (a (b) c) R 1 2 3"), Some("a (b) c"));
        assert_eq!(live_process_name("garbage"), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_finished_child_is_reaped() {
        let pid = spawn_reaped(&mut std::process::Command::new("true")).unwrap();
        let stat = format!("/proc/{pid}/stat");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::fs::read_to_string(&stat).is_ok() {
            assert!(std::time::Instant::now() < end, "{}", std::fs::read_to_string(&stat).unwrap_or_default());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn snap_and_flatpak_steam_are_known_by_their_folder() {
        let kind = |p: &str| steam_kind(Path::new(p));
        assert_eq!(kind("/home/p/snap/steam/common/.local/share/Steam"), SteamKind::Snap);
        assert_eq!(kind("/home/p/.var/app/com.valvesoftware.Steam/.local/share/Steam"), SteamKind::Flatpak);
        assert_eq!(kind("/home/p/.local/share/Steam"), SteamKind::Native);
        assert_eq!(kind("/home/p/.steam/debian-installation"), SteamKind::Native);
    }

    #[test]
    fn library_folders_both_formats() {
        let nested =
            "\"libraryfolders\" { \"0\" { \"path\" \"/a\" } \"1\" { \"path\" \"/b\" } \"contentstatsid\" \"9\" }";
        assert_eq!(parse_library_folders(nested), vec![PathBuf::from("/a"), PathBuf::from("/b")]);
        let flat = "\"LibraryFolders\" { \"TimeNextStatsReport\" \"1\" \"1\" \"D:\\\\Lib\" }";
        assert_eq!(parse_library_folders(flat), vec![PathBuf::from(r"D:\Lib")]);
        assert!(parse_library_folders("garbage {").is_empty());
    }

    #[test]
    fn manifest_installdir_checks_app_and_name() {
        let m = |id: &str, dir: &str| format!("\"AppState\" {{ \"appid\" \"{id}\" \"installdir\" \"{dir}\" }}");
        assert_eq!(manifest_installdir(&m("45760", "SSF4"), 45760).as_deref(), Some("SSF4"));
        assert_eq!(manifest_installdir(&m("1", "SSF4"), 45760), None);
        assert_eq!(manifest_installdir(&m("45760", "..\\x"), 45760), None);
    }

    #[test]
    fn finds_game_by_manifest_then_default_folder_and_prefers_first_app() {
        let t = tempfile::tempdir().unwrap();
        let steam = t.path().join("Steam");
        let lib = t.path().join("Lib");
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        std::fs::write(
            steam.join("steamapps/libraryfolders.vdf"),
            format!(
                "\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" }} \"1\" {{ \"path\" \"{}\" }} }}",
                steam.display().to_string().replace('\\', "\\\\"),
                lib.display().to_string().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        // The Steam re-release in the Steam folder, by its default folder name.
        std::fs::create_dir_all(steam.join("steamapps/common/SFxT")).unwrap();
        std::fs::write(steam.join("steamapps/common/SFxT/SFTK.exe"), b"").unwrap();
        // The GFWL version in the second library, under a manifest-named folder.
        std::fs::create_dir_all(lib.join("steamapps/common/Renamed")).unwrap();
        std::fs::write(lib.join("steamapps/common/Renamed/SFTK.exe"), b"").unwrap();
        std::fs::write(
            lib.join("steamapps/appmanifest_55550.acf"),
            "\"AppState\" { \"appid\" \"55550\" \"installdir\" \"Renamed\" }",
        )
        .unwrap();

        let apps = [app(55550, "SFTK.exe", "Street Fighter X Tekken"), app(209120, "SFTK.exe", "SFxT")];
        let g = find_game(std::slice::from_ref(&steam), &apps).unwrap();
        assert_eq!(g.appid, 55550);
        assert_eq!(g.dir, lib.join("steamapps/common/Renamed"));
        assert!(same_folder(&g.library, &lib));

        let only_steam = [app(209120, "SFTK.exe", "SFxT")];
        assert_eq!(find_game(&[steam], &only_steam).unwrap().appid, 209120);
    }

    #[test]
    fn apps_sharing_a_folder_are_told_apart_by_steams_manifest() {
        let t = tempfile::tempdir().unwrap();
        let steam = t.path().join("Steam");
        let name = "Street Fighter X Tekken";
        let dir = steam.join("steamapps/common").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SFTK.exe"), b"").unwrap();
        let apps = [app(55550, "SFTK.exe", name), app(209120, "SFTK.exe", name)];
        let ids = || {
            let found = find_game(std::slice::from_ref(&steam), &apps).unwrap();
            (found.appid, from_folder(&dir, &apps).unwrap().appid)
        };
        let manifest = |id: u32| {
            let text = format!("\"AppState\" {{ \"appid\" \"{id}\" \"installdir\" \"{name}\" }}");
            std::fs::write(steam.join(format!("steamapps/appmanifest_{id}.acf")), text).unwrap();
        };
        // No manifest: the first app listed.
        assert_eq!(ids(), (55550, 55550));
        manifest(209120);
        assert_eq!(ids(), (209120, 209120));
        // Both installed: the first app listed again.
        manifest(55550);
        assert_eq!(ids(), (55550, 55550));
    }

    #[test]
    fn a_copy_steam_did_not_install_goes_through_the_players_entry() {
        let t = tempfile::tempdir().unwrap();
        let steam = t.path().join("Steam");
        let dir = t.path().join("Games/SFxT Complete");
        let cfg = steam.join("userdata/7/config");
        for d in [&dir, &cfg, &steam.join("steamapps/compatdata")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(dir.join("SFTK.exe"), b"").unwrap();
        let apps = [app(55550, "SFTK.exe", "SFxT")];
        let located = || from_folder(&dir, &apps).unwrap().through_shortcut(std::slice::from_ref(&steam));
        assert_eq!(located().shortcut, None);

        // Two entries for the exe and one for something else, as Steam stores them.
        let entry = |id: u32, exe: String| {
            let s = |v: &str| Bin::Str(v.into());
            Bin::Map(vec![("appid".into(), Bin::Int(id as i32)), ("Exe".into(), s(&exe)), ("AppName".into(), s("x"))])
        };
        let own = format!("\"{}\"", dir.join("SFTK.exe").display());
        let (first, ran) = (0x9000_0001, 0x9000_0002);
        let list = vec![
            ("0".into(), entry(0x9000_0003, "\"/usr/bin/other\"".into())),
            ("1".into(), entry(first, own.clone())),
            ("2".into(), entry(ran, own)),
        ];
        let file = Bin::Map(vec![("shortcuts".into(), Bin::Map(list))]);
        std::fs::write(cfg.join("shortcuts.vdf"), crate::vdf::write_binary(&file)).unwrap();
        assert_eq!(located().shortcut, Some(first));
        // The one that ran has a Proton folder, so it wins.
        std::fs::create_dir_all(steam.join(format!("steamapps/compatdata/{ran}/pfx"))).unwrap();
        let g = located();
        assert_eq!((g.appid, g.steam_id()), (55550, ran));
        assert_eq!(proton_prefix(&g), steam.join(format!("steamapps/compatdata/{ran}/pfx")));

        // Its launch options: set, seen, taken out; the other entries stay as they were.
        if steam_running() {
            return; // the dev box's own Steam: the edit refuses, as it should
        }
        let w = Path::new("/data/steam-wrapper.sh");
        assert!(!crate::launch::launch_option_ready(&steam, ran, w));
        assert_eq!(crate::launch::set_launch_option(&steam, ran, w, true).unwrap(), 1);
        assert!(crate::launch::launch_option_ready(&steam, ran, w));
        assert!(!crate::launch::launch_option_ready(&steam, first, w));
        assert_eq!(crate::shortcuts::launch_options(&steam, ran), ["\"/data/steam-wrapper.sh\" %command%"]);
        crate::launch::set_launch_option(&steam, ran, w, false).unwrap();
        assert_eq!(crate::shortcuts::launch_options(&steam, ran), [""]);
    }

    #[test]
    fn picked_folder_walks_up_to_the_game_folder() {
        let t = tempfile::tempdir().unwrap();
        let game = t.path().join("steamapps/common/StreetFighterV");
        std::fs::create_dir_all(game.join("StreetFighterV/Binaries/Win64")).unwrap();
        std::fs::write(game.join("StreetFighterV/Binaries/Win64/StreetFighterV.exe"), b"").unwrap();
        let apps = [app(310950, "StreetFighterV/Binaries/Win64/StreetFighterV.exe", "StreetFighterV")];
        let g = from_folder(&game.join("StreetFighterV/Binaries/Win64"), &apps).unwrap();
        assert_eq!(g.dir, game);
        assert_eq!(g.library, t.path());
        assert!(g.manual);
        assert!(from_folder(t.path(), &apps).is_none());
    }
    #[test]
    fn running_matches_whole_exe_names() {
        let names = vec!["ssfiv.exe".to_string(), "sftk.exe".to_string()];
        let win = "\"steam.exe\",\"123\"\n\"SSFIV.exe\",\"456\"".to_lowercase();
        assert_eq!(running_in(&win, &names), vec!["ssfiv.exe"]);
        let linux = "/home/d/.steam/proton/files/bin/wine64 z:\\games\\sfxt\\sftk.exe -ember\nbash".to_lowercase();
        assert_eq!(running_in(&linux, &names), vec!["sftk.exe"]);
        assert!(running_in("\"notssfiv.exe\",\"1\"\nssfiv.exe.bak", &names).is_empty());
    }
}
