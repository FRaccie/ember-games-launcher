// TvC Ember Setup: installs TvC Ember for this Windows user, builds the game from the player's own disc with the Ember
// Games Launcher's disc setup (egl-core), keeps it and itself up to date, and starts it. The window is a page (ui/);
// the same work runs without it from the command line (--cli, for tests and scripts), and --uninstall is the entry
// Apps & Features starts.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// The setup is for Windows; elsewhere only its stubs build (for the workspace), and the Windows-only parts go unused.
#![cfg_attr(not(windows), allow(dead_code))]

mod core;
mod portable;
mod vc;
mod win;

use crate::core::{State, VERSION};
use egl_core::install::{self, Installed};
use egl_core::{disc, feed};
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager};

/// Where this run works: the install it belongs to (None before installing) and its folders.
struct Ctx {
    dir: Option<PathBuf>,
    /// The kept release lists and downloads: the install, or a temporary folder before it exists.
    data: PathBuf,
    http: reqwest::Client,
    feed: feed::Feed,
    busy: Mutex<bool>,
    running: Mutex<Option<Arc<disc::Running>>>,
}

impl Ctx {
    fn new(dir: Option<PathBuf>) -> Ctx {
        let data = dir.clone().unwrap_or_else(|| std::env::temp_dir().join("TvC Ember Setup"));
        let _ = std::fs::create_dir_all(&data);
        Ctx {
            feed: feed::Feed::new(data.join("release-lists")),
            data,
            dir,
            http: install::client(),
            busy: Mutex::new(false),
            running: Mutex::new(None),
        }
    }
    fn dir(&self) -> Result<&Path, String> {
        self.dir.as_deref().ok_or_else(|| "TvC Ember is not installed yet.".to_string())
    }
    fn log(&self, line: &str) {
        let Some(d) = &self.dir else { return };
        let t = install::now();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join("setup.log")) {
            let _ = writeln!(f, "[{t}] {line}");
        }
    }
}

struct Busy<'a>(&'a Ctx);
impl<'a> Busy<'a> {
    fn take(c: &'a Ctx) -> Result<Busy<'a>, String> {
        let mut b = c.busy.lock().unwrap();
        if *b {
            return Err("Setup is already working on something; wait for it to finish.".into());
        }
        *b = true;
        Ok(Busy(c))
    }
}
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        *self.0.busy.lock().unwrap() = false;
    }
}

type Res<T> = Result<T, String>;

// ------------------------------------------------------------------ what the page shows

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Overview {
    version: String,
    exe: PathBuf,
    /// The install this window works on (None: not installed yet, the page offers to install).
    dir: Option<PathBuf>,
    /// An install the registry names, when this program is not it (a downloaded setup started again).
    registered: Option<PathBuf>,
    default_dir: PathBuf,
    sandbox: bool,
    game: Option<GameView>,
    /// Game data in the folder (set up before, or kept by an uninstall), by disc ID.
    kept_data: Option<String>,
    vc: vc::Present,
    tip_seen: bool,
    formats: &'static str,
    extensions: Vec<&'static str>,
    steps: Vec<&'static str>,
    /// This install's release can make a portable copy (its package has the maker).
    portable_ready: bool,
    /// Where a portable copy goes unless the player chooses another folder.
    portable_out: PathBuf,
    portable_note: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GameView {
    tag: String,
    installed_at: u64,
    built: bool,
    disc: Option<String>,
    game_dir: PathBuf,
}

fn game_view(rec: &Installed) -> GameView {
    let g = core::game();
    GameView {
        tag: rec.tag.clone(),
        installed_at: rec.installed_at,
        built: rec.dir.join(&g.module.launcher).is_file(),
        disc: rec.build.as_ref().map(|b| b.disc.clone()),
        game_dir: rec.game_dir.clone(),
    }
}

fn overview_of(c: &Ctx) -> Overview {
    let st = c.dir.as_deref().map(State::load).unwrap_or_default();
    let reg = core::registered().filter(|r| Some(r) != c.dir.as_ref());
    Overview {
        version: VERSION.into(),
        exe: core::exe(),
        dir: c.dir.clone(),
        registered: reg,
        default_dir: core::places().default_dir,
        sandbox: core::places().sandbox.is_some(),
        game: st.game.as_ref().map(game_view),
        kept_data: c.dir.as_deref().and_then(core::kept_data),
        vc: vc::present(),
        tip_seen: st.tip_seen,
        formats: disc::IMAGE_FORMATS,
        extensions: disc::IMAGE_EXTENSIONS.to_vec(),
        steps: disc::STEPS.to_vec(),
        portable_ready: c.dir.as_deref().and_then(portable::maker).is_some(),
        portable_out: core::places().desktop,
        portable_note: portable::NOT_SHARE,
    }
}

// ------------------------------------------------------------------ the work, shared by the window and --cli

/// Sets the game up (or updates it): egl-core's disc setup into the install folder, with this program's Visual C++
/// runtime step (Microsoft's download, the build tools' copy when it fails).
async fn game_setup(
    c: &Ctx,
    from: disc::From,
    tag: Option<String>,
    on: Arc<dyn Fn(disc::Progress) + Send + Sync>,
) -> Res<Installed> {
    let _busy = Busy::take(c)?;
    let dir = c.dir()?.to_path_buf();
    let g = core::game();
    let ch = core::channel(&g);
    let mut st = State::load(&dir);
    let running = Arc::new(disc::Running::default());
    *c.running.lock().unwrap() = Some(running.clone());
    c.log(&format!("setup from {from:?}, release {}", tag.as_deref().unwrap_or("newest")));
    let (http, work) = (c.http.clone(), dir.join("downloads"));
    let on_vc = on.clone();
    let hook = move |tools: &Path| -> Result<(), String> {
        let say = |t: &str, d: &str| {
            on_vc(disc::Progress { step: 3, text: t.into(), detail: d.into(), fraction: -1.0, ..Default::default() })
        };
        let r = tokio::runtime::Handle::current().block_on(vc::ensure(&http, &work, Some(tools), false, &say))?;
        say(&r, "");
        Ok(())
    };
    let emit = |p: disc::Progress| on(p);
    let setup = disc::Setup {
        http: &c.http,
        feed: &c.feed,
        data: &dir,
        game: &g,
        channel: ch.id.clone(),
        tag,
        previous: st.game.clone(),
        from,
        running: &running,
        dir: Some(dir.clone()),
        vc_runtime: Some(&hook),
    };
    let result = disc::setup(setup, &emit).await;
    *c.running.lock().unwrap() = None;
    match result {
        Ok(rec) => {
            c.log(&format!("set up {} (built from {:?})", rec.tag, rec.build));
            st.game = Some(rec.clone());
            st.save(&dir)?;
            let _ = core::write_registry(&dir, &core::display_version(&st));
            Ok(rec)
        }
        Err(e) => {
            c.log(&format!("setup failed: {e}"));
            Err(e.to_string())
        }
    }
}

fn play(c: &Ctx) -> Res<u32> {
    let dir = c.dir()?;
    let mut st = State::load(dir);
    let rec = st.game.clone().ok_or("Set the game up from your disc first.")?;
    let pid = disc::start(&core::game(), &rec.dir)?;
    c.log(&format!("started the game, pid {pid}"));
    if !st.tip_seen {
        st.tip_seen = true;
        st.save(dir)?;
    }
    Ok(pid)
}

/// The game's tvc.ini and exe in this install (the game must be set up).
fn game_files(c: &Ctx) -> Res<(PathBuf, PathBuf)> {
    let rec = State::load(c.dir()?).game.ok_or("Set the game up from your disc first.")?;
    let exe = rec.dir.join(&core::game().module.launcher);
    Ok((egl_core::tvcini::ini_for(&exe), exe))
}

fn graphics(c: &Ctx) -> Res<egl_core::tvcini::Graphics> {
    egl_core::tvcini::read(&game_files(c)?.0)
}

/// A graphics preset in tvc.ini: only its three keys change, and only with the game closed (it reads the file when it
/// starts).
fn set_graphics(c: &Ctx, preset: &str) -> Res<egl_core::tvcini::Graphics> {
    let (ini, exe) = game_files(c)?;
    if egl_core::tvcini::exe_running(&exe) {
        return Err("Close the game first: the graphics preset applies when it starts.".into());
    }
    let g = egl_core::tvcini::apply(&ini, preset)?;
    c.log(&format!("graphics preset {preset}: {:?}", g.values));
    Ok(g)
}

/// A line for the page: a title and its detail.
type SayLine = Arc<dyn Fn(&str, &str) + Send + Sync>;

async fn vc_repair(c: &Ctx, on: SayLine) -> Res<String> {
    let _busy = Busy::take(c)?;
    let tools = c.dir.as_deref().and_then(core::cached_tools);
    let say = move |t: &str, d: &str| on(t, d);
    let r = vc::ensure(&c.http, &c.data.join("downloads"), tools.as_deref(), true, &say).await;
    c.log(&format!("Visual C++ runtime repair: {r:?}"));
    r
}

/// The small portable copy of this install's game (the package's Make-PortableCopy.ps1) into `out`.
fn make_portable_copy(
    c: &Ctx,
    out: &Path,
    save: bool,
    force: bool,
    on: &mut dyn FnMut(portable::Line),
) -> Res<portable::Made> {
    let _busy = Busy::take(c)?;
    let dir = c.dir()?;
    let rec = State::load(dir).game.ok_or("Set the game up from your disc first.")?;
    c.log(&format!("portable copy into {} (save {save})", out.display()));
    let r = portable::make_copy(dir, &rec.game_dir, out, save, force, on);
    c.log(&format!("portable copy: {r:?}"));
    r
}

/// The full movies back into a small portable copy, a disc image read with this install's DolphinTool.
fn restore_portable_movies(c: &Ctx, copy: &Path, from: &Path, on: &mut dyn FnMut(portable::Line)) -> Res<String> {
    let _busy = Busy::take(c)?;
    let tool = c.dir.as_deref().and_then(core::cached_tools).map(|t| t.join("dolphin").join("DolphinTool.exe"));
    c.log(&format!("restore movies of {} from {}", copy.display(), from.display()));
    let r = portable::restore_movies(copy, from, tool.as_deref(), on);
    c.log(&format!("restore movies: {r:?}"));
    r
}

/// Starts `exe` with `args`, detached, and returns at once.
fn spawn(exe: &Path, args: &[&str]) -> Res<()> {
    std::process::Command::new(exe)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Cannot start {}: {e}", exe.display()))
}

// ------------------------------------------------------------------ the window's commands

#[tauri::command]
fn overview(c: tauri::State<Ctx>) -> Overview {
    overview_of(&c)
}

#[tauri::command]
fn install_app(c: tauri::State<Ctx>, folder: String, desktop: bool) -> Res<PathBuf> {
    let _busy = Busy::take(&c)?;
    core::install_app(Path::new(folder.trim()), desktop)
}

/// Starts the installed copy and closes this one.
#[tauri::command]
fn open_install(app: tauri::AppHandle, exe: String) -> Res<()> {
    spawn(Path::new(&exe), &[])?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn disc_check(c: tauri::State<'_, Ctx>, path: String) -> disc::DiscCheck {
    let d = core::game().disc.expect("TvC is a disc game");
    let tool = c.dir.as_deref().and_then(core::cached_tools).map(|t| t.join("dolphin").join("DolphinTool.exe"));
    disc::check_with_tool(&d, Path::new(&path), tool.as_deref())
}

#[tauri::command]
fn find_installs() -> Vec<disc::DiscCheck> {
    disc::find_installs(&core::game().disc.expect("TvC is a disc game"))
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    #[serde(flatten)]
    p: disc::Progress,
}

fn window_progress(app: &tauri::AppHandle) -> Arc<dyn Fn(disc::Progress) + Send + Sync> {
    let app = app.clone();
    Arc::new(move |p| {
        let _ = app.emit("progress", ProgressEvent { p });
    })
}

#[tauri::command]
async fn setup_game(
    app: tauri::AppHandle,
    c: tauri::State<'_, Ctx>,
    from: String,
    path: Option<String>,
) -> Res<GameView> {
    let path = || path.clone().map(PathBuf::from).ok_or("Pick your disc first.");
    let from = match from.as_str() {
        "disc" => disc::From::Disc(path()?),
        "install" => disc::From::Install(path()?),
        "kept" => disc::From::Kept,
        _ => return Err("unknown source".into()),
    };
    let rec = game_setup(&c, from, None, window_progress(&app)).await?;
    Ok(game_view(&rec))
}

/// The newest release: only the mod's files when the source and tools are the same, else a new build.
#[tauri::command]
async fn update_game(app: tauri::AppHandle, c: tauri::State<'_, Ctx>, tag: String) -> Res<GameView> {
    let rec = game_setup(&c, disc::From::Kept, Some(tag), window_progress(&app)).await?;
    Ok(game_view(&rec))
}

#[tauri::command]
fn cancel(c: tauri::State<Ctx>) -> Res<()> {
    c.running.lock().unwrap().clone().ok_or("Nothing is being built.")?.cancel();
    Ok(())
}

#[tauri::command]
async fn check_updates(c: tauri::State<'_, Ctx>, again: bool) -> Res<core::Updates> {
    let st = c.dir.as_deref().map(State::load).unwrap_or_default();
    core::updates(&c.http, &c.feed, &st, again).await
}

#[derive(Clone, Serialize)]
struct Bytes {
    done: u64,
    total: u64,
}

#[tauri::command]
async fn self_update(app: tauri::AppHandle, c: tauri::State<'_, Ctx>) -> Res<()> {
    let _busy = Busy::take(&c)?;
    let st = c.dir.as_deref().map(State::load).unwrap_or_default();
    let u = core::updates(&c.http, &c.feed, &st, false).await?;
    let rel = u.setup.ok_or("This setup is the newest.")?;
    let a = app.clone();
    let exe = core::self_update(&c.http, &rel, move |done, total| {
        let _ = a.emit("self-update", Bytes { done, total });
        true
    })
    .await?;
    c.log(&format!("setup updated to {} ({}), restarting", rel.tag, rel.asset));
    spawn(&exe, &["--updated-from", VERSION])?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn play_game(c: tauri::State<Ctx>) -> Res<u32> {
    play(&c)
}

#[tauri::command]
async fn repair_vc(app: tauri::AppHandle, c: tauri::State<'_, Ctx>) -> Res<String> {
    let a = app.clone();
    vc_repair(
        &c,
        Arc::new(move |t: &str, d: &str| {
            let _ = a.emit("vc", (t.to_string(), d.to_string()));
        }),
    )
    .await
}

#[tauri::command]
fn open_path(c: tauri::State<Ctx>, what: String) -> Res<()> {
    let dir = c.dir()?;
    let p = match what.as_str() {
        "folder" => dir.to_path_buf(),
        "game" => dir.join("TvC_Stars"),
        "log" => dir.join("install.log"),
        "setup-log" => dir.join("setup.log"),
        _ => return Err("unknown place".into()),
    };
    if !p.exists() {
        return Err(format!("{} is not there yet.", p.display()));
    }
    let arg = if p.is_file() { format!("/select,{}", p.display()) } else { p.display().to_string() };
    std::process::Command::new("explorer.exe").arg(arg).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
async fn make_portable(
    app: tauri::AppHandle,
    c: tauri::State<'_, Ctx>,
    out: String,
    save: bool,
    force: bool,
) -> Res<portable::Made> {
    let mut on = move |l: portable::Line| {
        let _ = app.emit("portable", l);
    };
    tokio::task::block_in_place(|| make_portable_copy(&c, Path::new(out.trim()), save, force, &mut on))
}

#[tauri::command]
async fn restore_movies(app: tauri::AppHandle, c: tauri::State<'_, Ctx>, copy: String, from: String) -> Res<String> {
    let mut on = move |l: portable::Line| {
        let _ = app.emit("portable", l);
    };
    tokio::task::block_in_place(|| restore_portable_movies(&c, Path::new(copy.trim()), Path::new(from.trim()), &mut on))
}

/// Shows a portable copy (its zip, or its folder) in Explorer.
#[tauri::command]
fn show_portable(path: String) -> Res<()> {
    let p = PathBuf::from(path.trim());
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let ok = p.is_file() && name.starts_with("TvC_Ember_Portable_") && name.ends_with(".zip")
        || p.is_dir() && portable::find_copy(&p).is_some();
    if !ok {
        return Err(format!("{} is not a portable copy.", p.display()));
    }
    let arg = if p.is_file() { format!("/select,{}", p.display()) } else { p.display().to_string() };
    std::process::Command::new("explorer.exe").arg(arg).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn game_graphics(c: tauri::State<Ctx>) -> Res<egl_core::tvcini::Graphics> {
    graphics(&c)
}

#[tauri::command]
fn set_game_graphics(c: tauri::State<Ctx>, preset: String) -> Res<egl_core::tvcini::Graphics> {
    set_graphics(&c, &preset)
}

#[tauri::command]
fn open_url(url: String) -> Res<()> {
    if !url.starts_with("https://github.com/") {
        return Err("only GitHub pages".into());
    }
    std::process::Command::new("explorer.exe").arg(url).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Hands over to the uninstaller (its own questions) and closes the window.
#[tauri::command]
fn uninstall(app: tauri::AppHandle, c: tauri::State<Ctx>) -> Res<()> {
    if *c.busy.lock().unwrap() {
        return Err("Wait for the setup to finish first.".into());
    }
    spawn(&core::exe(), &["--uninstall"])?;
    app.exit(0);
    Ok(())
}

// ------------------------------------------------------------------ uninstall (Apps & Features starts this)

fn uninstall_main(args: &[String]) -> i32 {
    let quiet = args.iter().any(|a| a == "--quiet");
    let title = "Uninstall TvC Ember";
    let Some(dir) = core::here().or_else(core::registered) else {
        if !quiet {
            win::ask(title, "TvC Ember is not installed for this Windows user.", 0, false);
        }
        return 1;
    };
    let keep = if args.iter().any(|a| a == "--keep-data") {
        true
    } else if args.iter().any(|a| a == "--delete-data") {
        false
    } else if quiet {
        true
    } else {
        let q =
            format!("Remove TvC Ember from {}?\n\nThe shortcuts and the Apps & Features entry go too.", dir.display());
        if !matches!(win::ask(title, &q, 1, true), win::Answer::Yes) {
            return 2;
        }
        let q = format!(
            "Also delete your game data and save?\n\nYes: delete everything in {}.\nNo: keep your save, the game data \
             from your disc and your settings (in TvC_Stars\\game, tvc.ini and TvC_Stars\\TvCEmber), so setting TvC Ember \
             up again in this folder needs no disc.",
            dir.display()
        );
        match win::ask(title, &q, 2, true) {
            win::Answer::Yes => false,
            win::Answer::No => true,
            win::Answer::Cancel => return 2,
        }
    };
    // The exe cannot remove itself: a copy in the temporary folder does the work once this one has exited.
    let tmp = std::env::temp_dir().join(format!("TvC Ember Uninstall {}.exe", std::process::id()));
    if let Err(e) = std::fs::copy(core::exe(), &tmp) {
        if !quiet {
            win::ask(title, &format!("Cannot start the uninstall: {e}"), 0, true);
        }
        return 1;
    }
    let pid = std::process::id().to_string();
    let dirs = dir.display().to_string();
    let mut a = vec!["--uninstall-run", &dirs, if keep { "keep" } else { "delete" }, &pid];
    if quiet {
        a.push("--quiet");
    }
    match spawn(&tmp, &a) {
        Ok(()) => 0,
        Err(e) => {
            if !quiet {
                win::ask(title, &e, 0, true);
            }
            1
        }
    }
}

fn uninstall_run(args: &[String]) -> i32 {
    let (Some(dir), Some(mode), Some(pid)) = (args.get(2), args.get(3), args.get(4)) else { return 2 };
    let quiet = args.iter().any(|a| a == "--quiet");
    let (dir, keep) = (PathBuf::from(dir), mode == "keep");
    win::wait_pid(pid.parse().unwrap_or(0), 30_000);
    let mut r = Err(String::new());
    // The window's WebView may hold its folder a moment longer.
    for _ in 0..20 {
        r = core::uninstall(&dir, keep);
        if r.is_ok()
            || !dir.exists()
            || !core::is_install(&dir) && r.as_ref().is_err_and(|e| e.contains("not a TvC Ember install"))
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let text = match (&r, keep) {
        (Ok(()), true) => format!(
            "TvC Ember was removed.\n\nYour save, game data and settings are kept in {}.",
            dir.join("TvC_Stars").display()
        ),
        (Ok(()), false) => "TvC Ember was removed.".to_string(),
        (Err(e), _) => format!("TvC Ember was not fully removed: {e}"),
    };
    if let Some(d) = core::places().sandbox {
        let _ = std::fs::write(d.join("uninstall-result.txt"), &text);
    }
    if !quiet {
        win::ask("Uninstall TvC Ember", &text, 0, r.is_err());
    }
    // This temporary copy goes once it has exited.
    #[cfg(windows)]
    {
        let me = core::exe().display().to_string();
        let mut cmd = std::process::Command::new("cmd.exe");
        use std::os::windows::process::CommandExt;
        // As cmd reads it: Rust's own quoting of one argument would hide the quotes cmd needs around the path.
        cmd.raw_arg(format!("/d /c ping -n 3 127.0.0.1 >nul & del /f /q \"{me}\"")).creation_flags(0x0800_0000);
        let _ = cmd.spawn();
    }
    i32::from(r.is_err())
}

// ------------------------------------------------------------------ --cli: the same work without the window

fn say(line: &str) {
    let mut o = std::io::stdout();
    let _ = writeln!(o, "{line}");
    let _ = o.flush();
}

fn cli_progress() -> Arc<dyn Fn(disc::Progress) + Send + Sync> {
    let last = Mutex::new(String::new());
    Arc::new(move |p: disc::Progress| {
        let time = match (p.elapsed, p.eta) {
            (Some(e), Some(l)) => format!(" ({}, {:.0}%, {e:.0} s, about {l:.0} s left)", p.phase, p.fraction * 100.0),
            (Some(e), None) => format!(" ({}, {:.0}%, {e:.0} s, estimating)", p.phase, p.fraction * 100.0),
            _ => String::new(),
        };
        // The times change twice a second: a line when the step, the detail or the phase changes, or every 15 s.
        let key = format!("[{}] {} {} {}", p.step, p.text, p.detail, p.phase);
        let tick = p.elapsed.map(|e| (e / 15.0) as i64).unwrap_or(0);
        let line = format!("{key}|{tick}");
        let mut l = last.lock().unwrap();
        if *l != line {
            say(format!("[{}] {} {}{time}", p.step, p.text, p.detail).trim_end());
            *l = line;
        }
    })
}

fn cli_main(args: &[String]) -> i32 {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("runtime");
    let pos = |i: usize| args.get(i).cloned().unwrap_or_default();
    let dir = args
        .iter()
        .position(|a| a == "--dir")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .or_else(core::here)
        .or_else(core::registered);
    let c = Ctx::new(dir);
    let r: Res<String> = rt.block_on(async {
        match pos(2).as_str() {
            "version" => Ok(VERSION.to_string()),
            "overview" => Ok(serde_json::to_string_pretty(&overview_of(&c)).unwrap()),
            "install-app" => {
                let exe = core::install_app(Path::new(&pos(3)), !args.iter().any(|a| a == "--no-desktop"))?;
                Ok(format!("installed {}", exe.display()))
            }
            "disc" => {
                let d = core::game().disc.expect("disc game");
                let tool = c.dir.as_deref().and_then(core::cached_tools).map(|t| t.join("dolphin").join("DolphinTool.exe"));
                Ok(serde_json::to_string_pretty(&disc::check_with_tool(&d, Path::new(&pos(3)), tool.as_deref())).unwrap())
            }
            "setup" => {
                let from = match pos(3).as_str() {
                    "disc" => disc::From::Disc(PathBuf::from(pos(4))),
                    "install" => disc::From::Install(PathBuf::from(pos(4))),
                    _ => disc::From::Kept,
                };
                let t = std::time::Instant::now();
                let rec = game_setup(&c, from, None, cli_progress()).await?;
                Ok(format!("set up {} in {} s, built from {:?}", rec.tag, t.elapsed().as_secs(), rec.build))
            }
            "check" => {
                let st = c.dir.as_deref().map(State::load).unwrap_or_default();
                let u = core::updates(&c.http, &c.feed, &st, true).await?;
                let tag = |r: &Option<egl_core::releases::Release>| r.as_ref().map(|r| r.tag.clone());
                Ok(format!(
                    "installed {:?}, latest {:?}, game update {:?}, setup update {:?} (this setup {VERSION})",
                    st.game.map(|g| g.tag),
                    tag(&u.latest),
                    tag(&u.game),
                    tag(&u.setup)
                ))
            }
            "update" => {
                let st = c.dir.as_deref().map(State::load).unwrap_or_default();
                let u = core::updates(&c.http, &c.feed, &st, true).await?;
                let Some(rel) = u.game else { return Ok("no game update".into()) };
                let t = std::time::Instant::now();
                let rec = game_setup(&c, disc::From::Kept, Some(rel.tag.clone()), cli_progress()).await?;
                Ok(format!("updated to {} in {} s", rec.tag, t.elapsed().as_secs()))
            }
            "self-update" => {
                let st = c.dir.as_deref().map(State::load).unwrap_or_default();
                let u = core::updates(&c.http, &c.feed, &st, true).await?;
                let rel = u.setup.ok_or("this setup is the newest")?;
                let exe = core::self_update(&c.http, &rel, |_, _| true).await?;
                c.log(&format!("setup updated to {} ({}), restarting", rel.tag, rel.asset));
                spawn(&exe, &["--updated-from", VERSION, "--cli", "version"])?;
                Ok(format!("swapped in {} from {}, restarted it", exe.display(), rel.tag))
            }
            "play" => play(&c).map(|pid| format!("pid {pid}")),
            "graphics" => {
                let g = if pos(3).is_empty() { graphics(&c)? } else { set_graphics(&c, &pos(3))? };
                Ok(format!(
                    "{} (scale {}, msaa {}, aniso {}; renderer {}; tvc.ini {})",
                    g.preset.unwrap_or("custom"),
                    g.values.scale,
                    g.values.msaa,
                    g.values.aniso,
                    g.renderer,
                    if g.exists { "present" } else { "not written yet" }
                ))
            }
            "vc-status" => Ok(format!("{:?}", vc::present())),
            "vc-check" => {
                let f = c.data.join("downloads").join("vc_redist.x64.check.exe");
                vc::download(&c.http, &f).await?;
                let r = vc::check_file(&f).map(|v| format!("downloaded and checked: Microsoft-signed, version {v}"));
                let _ = std::fs::remove_file(&f);
                r
            }
            "vc-file" => vc::check_file(Path::new(&pos(3))).map(|v| format!("Microsoft-signed, version {v}")),
            "vc-repair" => vc_repair(&c, Arc::new(|t: &str, d: &str| say(&format!("{t} {d}")))).await,
            "portable" => {
                let save = match pos(4).as_str() {
                    "yes" => true,
                    "no" => false,
                    _ => return Err("usage: --cli portable <out folder> yes|no [--force]".into()),
                };
                let force = args.iter().any(|a| a == "--force");
                let m = tokio::task::block_in_place(|| {
                    make_portable_copy(&c, Path::new(&pos(3)), save, force, &mut |l| say(&format!("{l:?}")))
                })?;
                Ok(format!("made {} ({} bytes, {} warnings)", m.zip.display(), m.bytes, m.warnings.len()))
            }
            "restore-movies" => tokio::task::block_in_place(|| {
                restore_portable_movies(&c, Path::new(&pos(3)), Path::new(&pos(4)), &mut |l| say(&format!("{l:?}")))
            }),
            _ => Err("usage: --cli version|overview|install-app <folder> [--no-desktop]|disc <path>|setup disc|install|kept [path]|check|update|self-update|play|graphics [quality|balanced|performance]|vc-status|vc-check|vc-file <exe>|vc-repair|portable <out> yes|no [--force]|restore-movies <copy> <from> [--dir <install>]".into()),
        }
    });
    match r {
        Ok(s) => {
            say(&s);
            0
        }
        Err(e) => {
            say(&format!("error: {e}"));
            1
        }
    }
}

// ------------------------------------------------------------------ start

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--updated-from") {
        if let Some(d) = core::here() {
            let from = args.get(i + 1).cloned().unwrap_or_default();
            Ctx::new(Some(d)).log(&format!("started after a self-update from {from} to {VERSION}"));
        }
    }
    core::clean_old();
    match args.get(1).map(String::as_str) {
        Some("--uninstall") => std::process::exit(uninstall_main(&args)),
        Some("--uninstall-run") => std::process::exit(uninstall_run(&args)),
        _ => {}
    }
    if let Some(i) = args.iter().position(|a| a == "--cli") {
        let mut a = args.clone();
        a.drain(1..i);
        std::process::exit(cli_main(&a));
    }
    let dir = core::here();
    let webview = dir.clone().unwrap_or_else(|| std::env::temp_dir().join("TvC Ember Setup")).join("webview");
    let ctx = Ctx::new(dir);
    let built = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(ctx)
        .setup(move |app| {
            let w = tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::App("index.html".into()))
                .title("TvC Ember")
                // 640 high with the title bar fits a 1080p screen at 150 % scaling (about 690 px left above the
                // taskbar); smaller windows scroll the page.
                .inner_size(960.0, 640.0)
                .min_inner_size(760.0, 480.0)
                .center()
                .data_directory(webview.clone())
                .build();
            if let Err(e) = w {
                win::ask(
                    "TvC Ember",
                    &format!(
                        "The window cannot open: {e}\n\nTvC Ember Setup needs the Microsoft Edge WebView2 Runtime (part of \
                         Windows 11 and of current Windows 10). Install it from \
                         https://developer.microsoft.com/microsoft-edge/webview2/ and start the setup again."
                    ),
                    0,
                    true,
                );
                std::process::exit(1);
            }
            if let Some(m) = app.get_webview_window("main") {
                let _ = m.set_focus();
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            overview,
            install_app,
            open_install,
            disc_check,
            find_installs,
            setup_game,
            update_game,
            cancel,
            check_updates,
            self_update,
            play_game,
            repair_vc,
            open_path,
            make_portable,
            restore_movies,
            show_portable,
            open_url,
            game_graphics,
            set_game_graphics,
            uninstall
        ])
        .build(tauri::generate_context!());
    match built {
        Ok(app) => app.run(|_, _| {}),
        Err(e) => {
            win::ask("TvC Ember", &format!("TvC Ember Setup cannot start: {e}"), 0, true);
            std::process::exit(1);
        }
    }
}
