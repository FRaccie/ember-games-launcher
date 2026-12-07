//! The install itself: where TvC Ember lives, its record, the per-user registry entries and shortcuts, uninstalling,
//! and the release checks for the game and for this setup.
//!
//! One folder holds everything (default `%LOCALAPPDATA%\Programs\TvC Ember`, no administrator rights):
//! `TvC Ember.exe` (this program), `tvc-ember.json` (the record), and what the Ember Games Launcher's disc setup makes
//! in a mod folder (egl-core `disc::setup`): `package\`, `source\`, `tools\`, `downloads\`, `install.log` and the game,
//! `TvC_Stars\` (with the disc data and the save in `TvC_Stars\game`).
//!
//! TVC_EMBER_SETUP_SANDBOX=<folder> (tests) keeps every trace in that folder: the shortcuts, a registry key of its own
//! (`HKCU\Software\TvC Ember (sandbox)`, with the uninstall entry under it instead of Apps & Features) and the default
//! install folder.

use egl_core::catalog::{Catalog, Channel, Game};
use egl_core::install::{self, Installed};
use egl_core::releases::{self, Release};
use egl_core::{disc, feed};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const VERSION: &str = env!("TVC_EMBER_SETUP_VERSION");
pub const PRODUCT: &str = "TvC Ember";
pub const EXE_NAME: &str = "TvC Ember.exe";
pub const STATE_FILE: &str = "tvc-ember.json";
/// The setup's own release asset: the same name in every release, so a link to the latest one stays good.
pub const SETUP_ASSET: &str = r"^TvC_Ember_Setup\.exe$";
const PUBLISHER: &str = "TvC Ember";
const ABOUT: &str = "https://github.com/FRaccie/TvC-Ember";

// ------------------------------------------------------------------ places

pub struct Places {
    pub app_key: String,
    pub uninstall_key: String,
    pub desktop: PathBuf,
    pub programs: PathBuf,
    pub default_dir: PathBuf,
    pub sandbox: Option<PathBuf>,
}

pub fn places() -> Places {
    if let Some(sb) = std::env::var_os("TVC_EMBER_SETUP_SANDBOX").filter(|s| !s.is_empty()).map(PathBuf::from) {
        return Places {
            app_key: r"Software\TvC Ember (sandbox)".into(),
            uninstall_key: r"Software\TvC Ember (sandbox)\Uninstall\TvC Ember".into(),
            desktop: sb.join("Desktop"),
            programs: sb.join("Start Menu"),
            default_dir: sb.join("Programs").join(PRODUCT),
            sandbox: Some(sb),
        };
    }
    let local = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    Places {
        app_key: r"Software\TvC Ember".into(),
        uninstall_key: r"Software\Microsoft\Windows\CurrentVersion\Uninstall\TvC Ember".into(),
        desktop: dirs::desktop_dir().unwrap_or_else(|| PathBuf::from(".")),
        programs: dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join(r"Microsoft\Windows\Start Menu\Programs"),
        default_dir: local.join("Programs").join(PRODUCT),
        sandbox: None,
    }
}

pub fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from(EXE_NAME))
}

pub fn is_install(dir: &Path) -> bool {
    dir.join(STATE_FILE).is_file()
}

/// The install this program runs from, when it is the installed copy.
pub fn here() -> Option<PathBuf> {
    exe().parent().map(Path::to_path_buf).filter(|d| is_install(d))
}

/// The install the registry names.
pub fn registered() -> Option<PathBuf> {
    reg_get(&places().app_key, "InstallDir").map(PathBuf::from).filter(|d| is_install(d))
}

// ------------------------------------------------------------------ the record

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    #[serde(default)]
    pub setup_version: String,
    /// The game as egl-core's disc setup left it (release, what it was built from).
    #[serde(default)]
    pub game: Option<Installed>,
    /// The first-start tip (create the save: Up, then A) was shown after a start.
    #[serde(default)]
    pub tip_seen: bool,
    #[serde(default)]
    pub shortcuts: Vec<PathBuf>,
}

impl State {
    pub fn load(dir: &Path) -> State {
        std::fs::read_to_string(dir.join(STATE_FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        install::write_atomic(&dir.join(STATE_FILE), serde_json::to_string_pretty(self).unwrap().as_bytes())
            .map_err(|e| format!("{}: {e}", dir.join(STATE_FILE).display()))
    }
}

pub fn game() -> Game {
    Catalog::bundled().with_env_repos().game("tvc").cloned().expect("the catalog has TvC")
}

pub fn channel(g: &Game) -> Channel {
    g.module.channels.first().cloned().expect("TvC has a channel")
}

// ------------------------------------------------------------------ registry

#[cfg(windows)]
fn reg_get(key: &str, name: &str) -> Option<String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(key).ok()?.get_value::<String, _>(name).ok()
}
#[cfg(not(windows))]
fn reg_get(_: &str, _: &str) -> Option<String> {
    None
}

#[cfg(windows)]
pub fn write_registry(dir: &Path, display_version: &str) -> Result<(), String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let p = places();
    let hk = RegKey::predef(HKEY_CURRENT_USER);
    let e = |e: std::io::Error| e.to_string();
    let (k, _) = hk.create_subkey(&p.app_key).map_err(e)?;
    k.set_value("InstallDir", &dir.display().to_string()).map_err(e)?;
    k.set_value("Version", &VERSION).map_err(e)?;
    let (u, _) = hk.create_subkey(&p.uninstall_key).map_err(e)?;
    let exe = dir.join(EXE_NAME);
    u.set_value("DisplayName", &PRODUCT).map_err(e)?;
    u.set_value("DisplayVersion", &display_version).map_err(e)?;
    u.set_value("Publisher", &PUBLISHER).map_err(e)?;
    u.set_value("InstallLocation", &dir.display().to_string()).map_err(e)?;
    u.set_value("DisplayIcon", &format!("{},0", exe.display())).map_err(e)?;
    u.set_value("UninstallString", &format!("\"{}\" --uninstall", exe.display())).map_err(e)?;
    u.set_value("URLInfoAbout", &ABOUT).map_err(e)?;
    u.set_value("NoModify", &1u32).map_err(e)?;
    u.set_value("NoRepair", &1u32).map_err(e)?;
    let kb = (folder_size(dir) / 1024).min(u32::MAX as u64) as u32;
    u.set_value("EstimatedSize", &kb).map_err(e)?;
    Ok(())
}
#[cfg(not(windows))]
pub fn write_registry(_: &Path, _: &str) -> Result<(), String> {
    Err("Windows only".into())
}

#[cfg(windows)]
fn remove_registry() {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let p = places();
    let hk = RegKey::predef(HKEY_CURRENT_USER);
    let _ = hk.delete_subkey_all(&p.uninstall_key);
    let _ = hk.delete_subkey_all(&p.app_key);
}
#[cfg(not(windows))]
fn remove_registry() {}

fn folder_size(dir: &Path) -> u64 {
    let mut n = 0;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() => n += folder_size(&e.path()),
            Ok(_) => n += e.metadata().map(|m| m.len()).unwrap_or(0),
            Err(_) => {}
        }
    }
    n
}

/// What Apps & Features shows as the version: the game's release once it is set up, else the setup's.
pub fn display_version(state: &State) -> String {
    state.game.as_ref().map(|g| g.tag.trim_start_matches('v').to_string()).unwrap_or_else(|| VERSION.to_string())
}

// ------------------------------------------------------------------ installing the program

/// Copies this program into `folder` as `TvC Ember.exe`, writes the record, the registry entries and the shortcuts.
/// Returns the installed exe. A folder that holds other things is refused, unless it is a TvC Ember install (or what
/// an uninstall kept of one: its game folder).
pub fn install_app(folder: &Path, desktop: bool) -> Result<PathBuf, String> {
    if folder.as_os_str().is_empty() || !folder.is_absolute() {
        return Err("Pick a full folder path.".into());
    }
    if folder.is_file() {
        return Err(format!("{} is a file.", folder.display()));
    }
    if folder.is_dir() && !is_install(folder) {
        let other = std::fs::read_dir(folder)
            .map_err(|e| format!("{}: {e}", folder.display()))?
            .flatten()
            .any(|e| e.file_name() != "TvC_Stars");
        if other {
            return Err(format!(
                "{} is not empty. Pick an empty folder or a new one (the setup makes it).",
                folder.display()
            ));
        }
    }
    std::fs::create_dir_all(folder).map_err(|e| format!("Cannot make {}: {e}", folder.display()))?;
    let target = folder.join(EXE_NAME);
    let me = exe();
    if !same_file(&me, &target) {
        replace_exe(&me, &target)?;
    }
    let mut st = State::load(folder);
    st.setup_version = VERSION.to_string();
    let p = places();
    let mut links = vec![p.programs.join(format!("{PRODUCT}.lnk"))];
    if desktop {
        links.push(p.desktop.join(format!("{PRODUCT}.lnk")));
    }
    for l in &links {
        crate::win::shortcut(l, &target, folder, "Online rollback netplay for Tatsunoko vs. Capcom")
            .map_err(|e| format!("Shortcut {}: {e}", l.display()))?;
    }
    for old in st.shortcuts.clone() {
        if !links.contains(&old) {
            let _ = std::fs::remove_file(old);
        }
    }
    st.shortcuts = links;
    st.save(folder)?;
    write_registry(folder, &display_version(&st))?;
    Ok(target)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Puts `from` at `to`, also when `to` is running (it is moved aside to `.old` first, removed at the next start).
fn replace_exe(from: &Path, to: &Path) -> Result<(), String> {
    let staged = to.with_extension("new");
    std::fs::copy(from, &staged).map_err(|e| format!("Cannot write {}: {e}", staged.display()))?;
    swap_in(&staged, to)
}

/// Moves `staged` over `exe` (a running exe can be renamed, not overwritten).
pub fn swap_in(staged: &Path, exe: &Path) -> Result<(), String> {
    let old = exe.with_extension("old");
    let _ = std::fs::remove_file(&old);
    let moved = exe.is_file();
    if moved {
        std::fs::rename(exe, &old).map_err(|e| format!("Cannot move {} aside: {e}", exe.display()))?;
    }
    if let Err(e) = std::fs::rename(staged, exe) {
        if moved {
            let _ = std::fs::rename(&old, exe);
        }
        return Err(format!("Cannot put the new {} in place: {e}", exe.display()));
    }
    Ok(())
}

/// Removes what an update moved aside (`TvC Ember.old`), once the old process is gone.
pub fn clean_old() {
    let old = exe().with_extension("old");
    if old.exists() {
        std::thread::spawn(move || {
            for _ in 0..40 {
                if std::fs::remove_file(&old).is_ok() || !old.exists() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        });
    }
}

// ------------------------------------------------------------------ uninstalling

/// What an uninstall that keeps the game data leaves: the disc data and the save, the game's settings and Ember's.
pub const KEPT: [&str; 3] = ["TvC_Stars/game", "TvC_Stars/tvc.ini", "TvC_Stars/TvCEmber"];

/// Removes the install in `dir`: the shortcuts, the registry entries and the files. `keep`: the game data, save and
/// settings stay (`KEPT`), so setting up again in the same folder builds from them without the disc.
pub fn uninstall(dir: &Path, keep: bool) -> Result<(), String> {
    if !is_install(dir) || !dir.join(EXE_NAME).is_file() {
        return Err(format!("{} is not a TvC Ember install; nothing was removed.", dir.display()));
    }
    let st = State::load(dir);
    for l in &st.shortcuts {
        let _ = std::fs::remove_file(l);
    }
    // The record names the shortcuts; fall back to the usual places.
    let p = places();
    for l in [p.programs.join(format!("{PRODUCT}.lnk")), p.desktop.join(format!("{PRODUCT}.lnk"))] {
        if lnk_points_into(&l, dir) {
            let _ = std::fs::remove_file(l);
        }
    }
    if registered().is_some_and(|r| r == dir) {
        remove_registry();
    }
    let mut failed = Vec::new();
    remove_except(dir, dir, if keep { &KEPT } else { &[] }, &mut failed);
    if !keep {
        let _ = std::fs::remove_dir(dir);
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("Some files could not be removed (in use?): {}", failed.join(", ")))
    }
}

fn lnk_points_into(lnk: &Path, dir: &Path) -> bool {
    // A .lnk keeps its target as UTF-16 text; it is ours when the install's exe is in it.
    let Ok(b) = std::fs::read(lnk) else { return false };
    let want: Vec<u8> = dir.join(EXE_NAME).display().to_string().encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    b.windows(want.len().max(1)).any(|w| w == want.as_slice())
}

fn remove_except(root: &Path, dir: &Path, keep: &[&str], failed: &mut Vec<String>) {
    let rel = |p: &Path| p.strip_prefix(root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let r = rel(&path);
        if keep.iter().any(|k| *k == r) {
            continue;
        }
        let holds_kept = keep.iter().any(|k| k.starts_with(&format!("{r}/")));
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
        if is_dir && holds_kept {
            remove_except(root, &path, keep, failed);
            continue;
        }
        let res = if is_dir { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        if res.is_err() {
            failed.push(r);
        }
    }
}

// ------------------------------------------------------------------ versions and releases

/// Compares two versions x.y.z[-pre] the way semver does (a pre-release is older than its release; numeric parts of
/// a pre-release compare as numbers).
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let split = |v: &str| {
        let v = v.trim().trim_start_matches('v');
        let (core, pre) = v.split_once('-').unwrap_or((v, ""));
        let nums: Vec<u64> = core.split('.').map(|n| n.parse().unwrap_or(0)).collect();
        (nums, pre.to_string())
    };
    let (an, ap) = split(a);
    let (bn, bp) = split(b);
    for i in 0..an.len().max(bn.len()) {
        let o = an.get(i).unwrap_or(&0).cmp(bn.get(i).unwrap_or(&0));
        if o != Ordering::Equal {
            return o;
        }
    }
    match (ap.is_empty(), bp.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    let (ai, bi): (Vec<&str>, Vec<&str>) = (ap.split('.').collect(), bp.split('.').collect());
    for i in 0..ai.len().max(bi.len()) {
        let o = match (ai.get(i), bi.get(i)) {
            (None, Some(_)) => Ordering::Less,
            (Some(_), None) => Ordering::Greater,
            (Some(x), Some(y)) => match (x.parse::<u64>(), y.parse::<u64>()) {
                (Ok(m), Ok(n)) => m.cmp(&n),
                (Ok(_), Err(_)) => Ordering::Less,
                (Err(_), Ok(_)) => Ordering::Greater,
                _ => x.cmp(y),
            },
            (None, None) => Ordering::Equal,
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Updates {
    /// The newest release of the game, when it is not the one set up.
    pub game: Option<Release>,
    /// The newest release's setup, when it is newer than this one.
    pub setup: Option<Release>,
    /// The newest release (whether or not it is new), for the page.
    pub latest: Option<Release>,
    /// GitHub's limit was used up and a kept list answered.
    pub note: Option<String>,
}

pub async fn updates(http: &reqwest::Client, feed: &feed::Feed, state: &State, again: bool) -> Result<Updates, String> {
    let g = game();
    let ch = channel(&g);
    let listing = feed.list(http, &ch.repo, again).await.map_err(|e| e.to_string())?;
    let latest = releases::pick(&ch, &listing.releases);
    let installed = state.game.as_ref().map(|m| m.tag.clone());
    let game = latest.clone().filter(|r| {
        installed.as_deref().is_some_and(|t| t != r.tag && version_cmp(&r.tag, t) == std::cmp::Ordering::Greater)
    });
    let setup_ch = Channel { asset: SETUP_ASSET.into(), ..ch };
    let setup = releases::pick(&setup_ch, &listing.releases)
        .filter(|r| version_cmp(&r.tag, VERSION) == std::cmp::Ordering::Greater);
    Ok(Updates { game, setup, latest, note: listing.refused.map(|r| r.to_string()) })
}

/// Downloads the newer setup, checks it against the release's checksums (GitHub's digest and SHA256SUMS must agree)
/// and puts it in place of this program. The caller starts it and exits.
pub async fn self_update(
    http: &reqwest::Client,
    rel: &Release,
    on: impl FnMut(u64, u64) -> bool,
) -> Result<PathBuf, String> {
    let me = exe();
    let want =
        install::expected_sha256(http, rel).await.map_err(|e| format!("The new setup cannot be checked: {e}"))?;
    let staged = me.with_extension("new");
    install::download(http, rel, &want, &staged, on).await.map_err(|e| format!("Not updated: {e}"))?;
    let got = install::sha256_file(&staged).map_err(|e| e.to_string())?;
    if got != want {
        let _ = std::fs::remove_file(&staged);
        return Err(format!("Not updated: the download's checksum is {got}, the release says {want}"));
    }
    swap_in(&staged, &me)?;
    Ok(me)
}

/// The build tools a setup left in the install (for a repair of the Visual C++ runtime, and for DolphinTool).
pub fn cached_tools(dir: &Path) -> Option<PathBuf> {
    let g = game();
    let root = dir.join("tools");
    let mut found: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.join(".complete").is_file()
                && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&format!("{}-", g.id)))
        })
        .collect();
    found.sort();
    found.pop()
}

/// Game data the folder already has (a setup, or what an uninstall kept): a setup can build from it without the disc.
pub fn kept_data(dir: &Path) -> Option<String> {
    let g = game();
    let d = g.disc.as_ref()?;
    let (_, data) = disc::game_data(&dir.join(&d.build.game), &d.build.data_dirs)?;
    disc::data_id(&data).filter(|id| d.ids.contains(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering::*;

    #[test]
    fn versions() {
        assert_eq!(version_cmp("v0.1.0-beta.2", "0.1.0-beta.1"), Greater);
        assert_eq!(version_cmp("0.1.0-beta.10", "0.1.0-beta.9"), Greater);
        assert_eq!(version_cmp("0.1.0", "0.1.0-beta.9"), Greater);
        assert_eq!(version_cmp("0.1.0-beta.1", "v0.1.0-beta.1"), Equal);
        assert_eq!(version_cmp("0.2.0-beta.1", "0.1.9"), Greater);
        assert_eq!(version_cmp("0.1.0-beta", "0.1.0-beta.1"), Less);
    }

    #[test]
    fn uninstall_keeps_the_game_data_when_asked() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("TvC Ember");
        for f in [
            EXE_NAME,
            STATE_FILE,
            "install.log",
            "package/setup/tvcs-setup.exe",
            "TvC_Stars/tvc.exe",
            "TvC_Stars/tvc_ember.dll",
            "TvC_Stars/tvc.ini",
            "TvC_Stars/TvCEmber/ember.ini",
            "TvC_Stars/game/DATA/sys/main.dol",
            "TvC_Stars/game/nand/save.bin",
        ] {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        assert!(uninstall(&t.path().join("other"), true).is_err());
        uninstall(&d, true).unwrap();
        let mut left: Vec<String> = Vec::new();
        fn walk(root: &Path, d: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                if e.file_type().unwrap().is_dir() {
                    walk(root, &e.path(), out)
                } else {
                    out.push(e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"))
                }
            }
        }
        walk(&d, &d, &mut left);
        left.sort();
        assert_eq!(
            left,
            [
                "TvC_Stars/TvCEmber/ember.ini",
                "TvC_Stars/game/DATA/sys/main.dol",
                "TvC_Stars/game/nand/save.bin",
                "TvC_Stars/tvc.ini"
            ]
        );
        // Not an install any more: a second uninstall refuses.
        assert!(uninstall(&d, false).is_err());
    }
}
