//! Games built from the player's own disc (the catalog's `discGames`; TvC Ember is the first).
//!
//! There is no store copy to find. The player picks their disc (an ISO, RVZ or WBFS image, or the
//! extracted data partition) or an install of the plain game made by its own installer, and the
//! game is built on their PC:
//!
//! 1. the disc's ID is read from its header (or `sys/boot.bin`) and must be one the mod plays;
//! 2. the mod's release package is downloaded: its installer (TvC Stars' installer with a command
//!    line), the source to compile and the mod's own files. The toolchain is a separate asset of the
//!    release, kept by its checksum, so a release that does not change it does not download it again;
//! 3. the installer reads the disc, translates the game's code to C and compiles it
//!    (`--prepare <disc> <folder>`), printing its progress as `@` lines (`parse_line`);
//! 4. the mod's own files are copied over the built game folder.
//!
//! Nothing of the game is ever downloaded: the built exe is made from the player's disc, on their
//! PC. An update builds again only when the source, the toolchain or the build options changed;
//! otherwise it only copies the mod's new files.

use crate::catalog::{Disc, Game};
use crate::feed::Feed;
use crate::install::{self, InstallError, Installed};
use crate::releases::{self, Release};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// ------------------------------------------------------------------ the disc

/// What the player picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// A disc image (ISO, RVZ, WBFS).
    Image,
    /// An extracted data partition (sys/ and files/).
    Folder,
    /// An install of the plain game, made by its own installer.
    Install,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// A disc the mod plays.
    Ok,
    /// The game, but a disc the mod does not play (another region).
    OtherDisc,
    /// A Wii disc of another game.
    NotGame,
    /// Not a Wii disc image or an extracted disc.
    NotDisc,
    /// A disc image of a kind the mod does not take (NKit, a split WBFS).
    Unsupported,
    /// The file or folder cannot be read.
    Unreadable,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscCheck {
    pub path: PathBuf,
    pub kind: Kind,
    pub id: Option<String>,
    pub verdict: Verdict,
    /// What to tell the player.
    pub text: String,
    /// The data partition (sys/, files/) of a folder or an install.
    pub data: Option<PathBuf>,
    /// An install that has a save (its nand folder).
    pub save: bool,
    /// The size of an image, in bytes.
    pub size: u64,
}

/// The disc formats the player can pick, for messages and the file picker.
pub const IMAGE_FORMATS: &str = "ISO, RVZ, WIA, WBFS, GCZ or CISO";
pub const IMAGE_EXTENSIONS: [&str; 6] = ["iso", "rvz", "wia", "wbfs", "gcz", "ciso"];

const WII_MAGIC: [u8; 4] = [0x5D, 0x1C, 0x9E, 0xA3];

/// Where the disc's own header is in an image: plain ISO at 0, RVZ/WIA a copy at 0x58, WBFS at 0x200, CISO its first
/// block at 0x8000 (when the block map says it is stored). `raw`: the disc's own bytes (ISO, CISO), where an NKit image
/// leaves its mark.
fn header_at(head: &[u8]) -> Option<(usize, bool)> {
    if head.starts_with(b"RVZ\x01") || head.starts_with(b"WIA\x01") {
        Some((0x58, false))
    } else if head.starts_with(b"WBFS") {
        Some((0x200, false))
    } else if head.starts_with(b"CISO") {
        (head.get(8) == Some(&1)).then_some((0x8000, true))
    } else {
        Some((0, true))
    }
}

/// The ID of a Wii disc image read from its first bytes (0x8400 cover every kind): ISO, RVZ/WIA, WBFS or CISO, checked
/// by the Wii magic word. None: not one of those (a GCZ needs `gcz_header`).
pub fn image_id(head: &[u8]) -> Option<String> {
    let (o, _) = header_at(head)?;
    disc_header_id(head.get(o..)?)
}

/// The ID in a disc header (the disc's first bytes), checked by the Wii magic word.
fn disc_header_id(h: &[u8]) -> Option<String> {
    let h = h.get(..0x20)?;
    if h[0x18..0x1C] != WII_MAGIC {
        return None;
    }
    let id = &h[..6];
    id.iter().all(|b| b.is_ascii_alphanumeric()).then(|| String::from_utf8_lossy(id).into_owned())
}

/// An NKit image marks its disc header with "NKIT" at 0x200 (NKit leaves parts of the disc out).
fn nkit_header(h: &[u8]) -> bool {
    h.get(0x200..0x204) == Some(b"NKIT")
}

/// The disc header inside a GCZ image (Dolphin's compressed format): its first block, inflated when it is compressed.
pub fn gcz_header(f: &mut (impl Read + std::io::Seek)) -> Option<Vec<u8>> {
    use std::io::SeekFrom;
    let mut h = [0u8; 32];
    f.seek(SeekFrom::Start(0)).ok()?;
    f.read_exact(&mut h).ok()?;
    if h[..4] != [0x01, 0xC0, 0x0B, 0xB1] {
        return None;
    }
    let u64_at = |b: &[u8], o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let compressed = u64_at(&h, 8);
    let block = u32::from_le_bytes(h[24..28].try_into().unwrap()) as u64;
    let blocks = u32::from_le_bytes(h[28..32].try_into().unwrap()) as u64;
    if blocks == 0 || !(0x400..=1 << 24).contains(&block) {
        return None;
    }
    let mut ptrs = [0u8; 16];
    let n = if blocks > 1 { 16 } else { 8 };
    f.read_exact(&mut ptrs[..n]).ok()?;
    const RAW: u64 = 1 << 63;
    let first = u64_at(&ptrs, 0);
    let start = first & !RAW;
    let end = if blocks > 1 { u64_at(&ptrs, 8) & !RAW } else { compressed };
    let len = end.checked_sub(start).filter(|l| *l > 0 && *l <= block + 1024)?;
    let data = 32 + blocks * 12;
    f.seek(SeekFrom::Start(data + start)).ok()?;
    let mut b = vec![0u8; len as usize];
    f.read_exact(&mut b).ok()?;
    if first & RAW != 0 {
        return Some(b);
    }
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(&b[..]).take(0x400).read_to_end(&mut out).ok()?;
    Some(out)
}

/// A split WBFS image (name.wbfs with name.wbf1, name.wbf2, ...), or one of its parts.
fn split_wbfs(path: &Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let part = ext.len() == 4 && ext.starts_with("wbf") && ext.as_bytes()[3].is_ascii_digit();
    part || (ext == "wbfs" && path.with_extension("wbf1").is_file())
}

/// The game ID DolphinTool reads from any image Dolphin reads (`DolphinTool header -j`), for formats read here
/// neither by header nor by GCZ block. None: it cannot read the file.
pub fn tool_id(dolphin_tool: &Path, image: &Path) -> Option<String> {
    let mut cmd = std::process::Command::new(dolphin_tool);
    cmd.args(["header", "-j", "-i"]).arg(image).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok().filter(|o| o.status.success())?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let id = v.get("game_id")?.as_str()?;
    (id.len() == 6 && id.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| id.to_string())
}

/// The data partition in an extracted disc: the folder itself or its DATA folder (Dolphin's
/// "Extract Entire Partition" and DolphinTool make either).
pub fn data_of(folder: &Path) -> Option<PathBuf> {
    [folder.to_path_buf(), folder.join("DATA")].into_iter().find(|d| d.join("sys/main.dol").is_file())
}

/// The ID in a data partition's sys/boot.bin.
pub fn data_id(data: &Path) -> Option<String> {
    let mut b = [0u8; 6];
    std::fs::File::open(data.join("sys/boot.bin")).ok()?.read_exact(&mut b).ok()?;
    b.iter().all(|c| c.is_ascii_alphanumeric()).then(|| String::from_utf8_lossy(&b).into_owned())
}

/// The data folder of a built game folder (`<game>/game/DATA`, or an older `juego/DATA`), with the
/// name of the folder that holds it (and the save beside it).
pub fn game_data(game_dir: &Path, data_dirs: &[String]) -> Option<(String, PathBuf)> {
    data_dirs.iter().map(|d| (d.clone(), game_dir.join(d).join("DATA"))).find(|(_, p)| p.join("sys/main.dol").is_file())
}

/// An install of the plain game: the folder the player picked may be its install folder (which
/// holds the game folder), the game folder itself, or its data folder's parent (game/, juego/).
fn install_data(disc: &Disc, picked: &Path) -> Option<(PathBuf, PathBuf)> {
    let dirs = &disc.build.data_dirs;
    let mut candidates = vec![picked.to_path_buf()];
    if !disc.installs.game.is_empty() {
        candidates.insert(0, picked.join(&disc.installs.game));
    }
    for game_dir in candidates {
        if let Some((_, data)) = game_data(&game_dir, dirs) {
            return Some((game_dir, data));
        }
    }
    None
}

fn verdict(disc: &Disc, id: &str) -> (Verdict, String) {
    if disc.ids.iter().any(|x| x == id) {
        return (Verdict::Ok, format!("Tatsunoko vs. Capcom disc {id}: the one this mod plays."));
    }
    if let Some(text) = disc.other.get(id) {
        return (Verdict::OtherDisc, text.clone());
    }
    let same_game = disc.ids.iter().any(|x| x.get(..3) == id.get(..3));
    if same_game {
        (
            Verdict::OtherDisc,
            format!("This version of the game ({id}) is not one this mod plays. It needs: {}.", disc.label),
        )
    } else {
        (Verdict::NotGame, format!("This disc is {id}, another game. It needs: {}.", disc.label))
    }
}

/// Reads what the player picked: a disc image, an extracted disc or an install of the plain game.
/// Only reads; nothing is written.
pub fn check(disc: &Disc, path: &Path) -> DiscCheck {
    let mut c = DiscCheck {
        path: path.to_path_buf(),
        kind: Kind::Image,
        id: None,
        verdict: Verdict::Unreadable,
        text: "The file cannot be read.".into(),
        data: None,
        save: false,
        size: 0,
    };
    if path.is_dir() {
        c.kind = Kind::Folder;
        let found = match install_data(disc, path) {
            Some((game_dir, data)) => {
                c.kind = Kind::Install;
                c.save = game_data(&game_dir, &disc.build.data_dirs)
                    .is_some_and(|(d, _)| game_dir.join(d).join("nand").is_dir());
                Some(data)
            }
            None => data_of(path),
        };
        let Some(data) = found else {
            c.verdict = Verdict::NotDisc;
            c.text = "No disc in this folder: pick the extracted data partition (the folder with sys and files) or a TvC Stars install.".into();
            return c;
        };
        let Some(id) = data_id(&data) else { return c };
        (c.verdict, c.text) = verdict(disc, &id);
        (c.id, c.data) = (Some(id), Some(data));
        return c;
    }
    if split_wbfs(path) {
        c.verdict = Verdict::Unsupported;
        c.text = "This is a split WBFS image (.wbfs with .wbf1 parts). Join the parts or convert the disc to RVZ with Dolphin, then pick that file.".into();
        return c;
    }
    let Ok(mut f) = std::fs::File::open(path) else { return c };
    let mut head = vec![0u8; 0x8400];
    let n = read_full(&mut f, &mut head);
    head.truncate(n);
    c.size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let named_nkit = path.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains(".nkit."));
    // The disc header: in the image's first bytes, or the first block of a GCZ.
    let (header, raw) = match header_at(&head) {
        Some((o, raw)) if head.get(o..).and_then(disc_header_id).is_some() => (head[o..].to_vec(), raw),
        _ => match gcz_header(&mut f) {
            Some(h) => (h, true),
            None => (Vec::new(), false),
        },
    };
    match disc_header_id(&header) {
        Some(_) if named_nkit || (raw && nkit_header(&header)) => {
            c.verdict = Verdict::Unsupported;
            c.text = "NKit images are not supported: they can be missing parts of the disc. Dump the disc again as RVZ or ISO (Dolphin).".into();
        }
        Some(id) => {
            (c.verdict, c.text) = verdict(disc, &id);
            c.id = Some(id);
        }
        None => {
            c.verdict = Verdict::NotDisc;
            c.text = format!("This is not a Wii disc image ({IMAGE_FORMATS}).");
        }
    }
    c
}

/// `check`, and for an image read neither by header nor by GCZ block, DolphinTool's look at it when it is at hand
/// (the build tools of an earlier setup). Only reads.
pub fn check_with_tool(disc: &Disc, path: &Path, dolphin_tool: Option<&Path>) -> DiscCheck {
    let mut c = check(disc, path);
    if c.kind != Kind::Image || c.verdict != Verdict::NotDisc {
        return c;
    }
    let Some(tool) = dolphin_tool.filter(|t| t.is_file()) else { return c };
    match tool_id(tool, path) {
        Some(id) => {
            (c.verdict, c.text) = verdict(disc, &id);
            c.id = Some(id);
        }
        None => {
            c.text = format!(
                "DolphinTool cannot read this file as a disc image: it is damaged, encrypted in a way Dolphin does not know, or not a Wii disc ({IMAGE_FORMATS})."
            )
        }
    }
    c
}

fn read_full(f: &mut impl Read, buf: &mut [u8]) -> usize {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    n
}

/// Installs of the plain game the player already has (its installer's registry entry, its usual
/// folders), with their disc: the data (and a first save) can come from there.
pub fn find_installs(disc: &Disc) -> Vec<DiscCheck> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    if let Some((key, value)) = &disc.installs.registry {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(key) {
            if let Ok(dir) = k.get_value::<String, _>(value) {
                dirs.push(PathBuf::from(dir.trim().trim_matches('"')));
            }
        }
    }
    if let Some(home) = dirs::home_dir() {
        dirs.extend(disc.installs.folders.iter().filter_map(|f| f.strip_prefix("{home}/")).map(|r| home.join(r)));
    }
    let mut out: Vec<DiscCheck> = Vec::new();
    for d in dirs {
        if out.iter().any(|c| crate::steam::same_folder(&c.path, &d)) || install_data(disc, &d).is_none() {
            continue;
        }
        out.push(check(disc, &d));
    }
    out
}

// ------------------------------------------------------------------ the installer's progress lines

/// One line of the installer's command line mode (TvC Stars' docs/FORK.md, "Installer command line").
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// `@tvcs <protocol> <installer version>`
    Hello { protocol: u32, version: String },
    /// `@disc <ID|-> <state> <text>`
    Disc { id: Option<String>, state: String, text: String },
    /// `@step <id> <text>`
    Step { id: String, text: String },
    /// `@progress <0..1|-1>`
    Progress(f32),
    /// `@detail <text>`
    Detail(String),
    /// `@log <file>`
    Log(PathBuf),
    /// `@done <game folder>`
    Done(PathBuf),
    /// `@phase <id> <phase fraction 0..1> <elapsed s> <eta s|-1>`: the build's current phase (installers from the
    /// build progress on; `@progress` is then the weighted overall fraction). An ETA of -1: still estimating.
    Phase { id: String, fraction: f32, elapsed: f32, eta: Option<f32> },
    /// `@times <phase> <s> (<share>%), ... total <s> s`: what each phase took, at the end.
    Times(String),
    /// `@error <code> <text>`
    Error { code: String, text: String },
}

pub fn parse_line(line: &str) -> Option<Line> {
    let line = line.trim_end_matches(['\r', '\n']);
    let rest = line.strip_prefix('@')?;
    let (kind, rest) = rest.split_once(' ').unwrap_or((rest, ""));
    let two = |s: &str| {
        let (a, b) = s.split_once(' ').unwrap_or((s, ""));
        (a.to_string(), b.to_string())
    };
    Some(match kind {
        "tvcs" => {
            let (p, v) = two(rest);
            Line::Hello { protocol: p.parse().ok()?, version: v }
        }
        "disc" => {
            let (id, rest) = two(rest);
            let (state, text) = two(&rest);
            Line::Disc { id: (id != "-").then_some(id), state, text }
        }
        "step" => {
            let (id, text) = two(rest);
            Line::Step { id, text }
        }
        "progress" => Line::Progress(rest.trim().parse().ok()?),
        "detail" => Line::Detail(rest.to_string()),
        "log" => Line::Log(PathBuf::from(rest)),
        "done" => Line::Done(PathBuf::from(rest)),
        "phase" => {
            let mut w = rest.split_whitespace();
            let id = w.next()?.to_string();
            let fraction = w.next()?.parse().ok()?;
            let elapsed = w.next()?.parse().ok()?;
            let eta: f32 = w.next()?.parse().ok()?;
            Line::Phase { id, fraction, elapsed, eta: (eta >= 0.0).then_some(eta) }
        }
        "times" => Line::Times(rest.trim().to_string()),
        "error" => {
            let (code, text) = two(rest);
            Line::Error { code, text }
        }
        _ => return None,
    })
}

#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Install(#[from] InstallError),
    #[error("{text}")]
    Installer { code: String, text: String },
    #[error("the build stopped without saying why (exit code {0}); see install.log in the mod folder")]
    Silent(i32),
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Other(String),
}

/// The running installer, so the build can be cancelled from another thread.
#[derive(Default)]
pub struct Running(Mutex<Option<std::process::Child>>, std::sync::atomic::AtomicBool);

impl Running {
    /// Stops the build: the installer and everything it started (its job object ends them).
    pub fn cancel(&self) {
        self.1.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(c) = self.0.lock().unwrap().as_mut() {
            let _ = c.kill();
        }
    }
    fn cancelled(&self) -> bool {
        self.1.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// `--prepare`: what to build where.
#[derive(Debug, Clone)]
pub struct Prepare {
    pub installer: PathBuf,
    /// A disc image, an extracted data partition, or None for the data already in `dir`.
    pub disc: Option<PathBuf>,
    pub dir: PathBuf,
    pub tools: PathBuf,
    pub source: PathBuf,
    pub cmake: Vec<String>,
    pub disc_ids: Vec<String>,
}

impl Prepare {
    pub fn args(&self) -> Vec<std::ffi::OsString> {
        let mut a: Vec<std::ffi::OsString> = vec!["--prepare".into()];
        a.push(self.disc.as_ref().map(|d| d.as_os_str().to_owned()).unwrap_or_else(|| "-".into()));
        a.push(self.dir.as_os_str().to_owned());
        a.extend([
            "--tools".into(),
            self.tools.as_os_str().to_owned(),
            "--source".into(),
            self.source.as_os_str().to_owned(),
        ]);
        for c in &self.cmake {
            a.extend(["--cmake".into(), c.into()]);
        }
        if !self.disc_ids.is_empty() {
            a.extend(["--disc-ids".into(), self.disc_ids.join(",").into()]);
        }
        // The build ends with the launcher: the installer watches this process.
        a.extend(["--parent".into(), std::process::id().to_string().into()]);
        a
    }
}

/// Runs the installer and hands every line to `on`. The game folder when it worked.
pub fn run_prepare(p: &Prepare, running: &Running, on: impl FnMut(&Line)) -> Result<PathBuf, BuildError> {
    run_installer(&p.installer, p.args(), running, on)
}

/// `--vcruntime --tools <dir>`: the Microsoft Visual C++ runtime the build tools and the mod's overlay need. The
/// package's installer checks it and, when it is missing or too old, installs the redistributable the build tools
/// carry (Windows asks for permission). An installer without `--vcruntime` (an older package) answers `usage`: then
/// there is nothing to do here, its own build reports a missing runtime.
#[derive(Debug, Clone)]
pub struct VcRuntime {
    pub installer: PathBuf,
    pub tools: PathBuf,
}

impl VcRuntime {
    pub fn args(&self) -> Vec<std::ffi::OsString> {
        vec!["--vcruntime".into(), "--tools".into(), self.tools.as_os_str().to_owned()]
    }
}

pub fn run_vcruntime(v: &VcRuntime, running: &Running, on: impl FnMut(&Line)) -> Result<(), BuildError> {
    match run_installer(&v.installer, v.args(), running, on) {
        Ok(_) => Ok(()),
        Err(BuildError::Installer { code, .. }) if code == "usage" => Ok(()),
        Err(e) => Err(e),
    }
}

fn run_installer(
    installer: &Path,
    args: Vec<std::ffi::OsString>,
    running: &Running,
    mut on: impl FnMut(&Line),
) -> Result<PathBuf, BuildError> {
    let mut cmd = std::process::Command::new(installer);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    if running.cancelled() {
        return Err(BuildError::Cancelled);
    }
    let mut child = cmd.spawn()?;
    let out = child.stdout.take().expect("piped");
    {
        // A cancel between the check above and here found no child to kill: end it now.
        let mut held = running.0.lock().unwrap();
        *held = Some(child);
        if running.cancelled() {
            if let Some(c) = held.as_mut() {
                let _ = c.kill();
            }
        }
    }
    let (mut done, mut error, mut hello) = (None, None, false);
    for line in std::io::BufReader::new(out).lines() {
        let Ok(line) = line else { break };
        let Some(l) = parse_line(&line) else { continue };
        match &l {
            Line::Hello { protocol, .. } => hello = *protocol == 1,
            Line::Done(d) => done = Some(d.clone()),
            Line::Error { code, text } => error = Some((code.clone(), text.clone())),
            _ => {}
        }
        on(&l);
    }
    let status = running.0.lock().unwrap().take().map(|mut c| c.wait()).transpose()?;
    if running.cancelled() {
        return Err(BuildError::Cancelled);
    }
    if !hello {
        return Err(BuildError::Other(
            "the package's installer has no command line mode this launcher knows (protocol 1)".into(),
        ));
    }
    match (status.map(|s| s.code().unwrap_or(-1)), done, error) {
        (Some(0), Some(d), _) => Ok(d),
        (_, _, Some((code, text))) => Err(BuildError::Installer { code, text }),
        (code, _, _) => Err(BuildError::Silent(code.unwrap_or(-1))),
    }
}

// ------------------------------------------------------------------ what a build was made from

/// What a built game folder was made from. The same values again: no new build is needed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Built {
    /// The disc the data is (STKP08).
    pub disc: String,
    /// Hash of the source tree that was compiled.
    pub source: String,
    /// sha256 of the toolchain asset.
    pub tools: String,
    /// The build options.
    #[serde(default)]
    pub cmake: Vec<String>,
}

/// The package's own build settings (`build.json` beside the source, optional).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageBuild {
    /// -DNAME=value options every build of the release uses (netplay peers need identical builds).
    #[serde(default)]
    pub cmake: Vec<String>,
}

impl PackageBuild {
    pub fn load(package: &Path) -> Result<PackageBuild, BuildError> {
        let Ok(text) = std::fs::read_to_string(package.join("build.json")) else { return Ok(PackageBuild::default()) };
        let b: PackageBuild = serde_json::from_str(&text).map_err(|e| BuildError::Other(format!("build.json: {e}")))?;
        let ok = Regex::new(r"^-D[A-Za-z0-9_]+(:[A-Z]+)?=[^\x22\r\n]*$").unwrap();
        if let Some(bad) = b.cmake.iter().find(|c| !ok.is_match(c)) {
            return Err(BuildError::Other(format!("build.json: '{bad}' is not -DNAME=value")));
        }
        Ok(b)
    }
}

/// A hash of every file under `dir` (relative path and content), in path order.
pub fn tree_hash(dir: &Path) -> std::io::Result<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            if e.file_type()?.is_dir() {
                walk(base, &e.path(), out)?;
            } else {
                out.push(e.path().strip_prefix(base).unwrap().to_path_buf());
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(dir, dir, &mut files)?;
    let key = |p: &PathBuf| p.to_string_lossy().replace('\\', "/");
    files.sort_by_key(key);
    let mut h = Sha256::new();
    for f in &files {
        h.update(key(f).as_bytes());
        h.update([0]);
        h.update(install::sha256_file(&dir.join(f))?.as_bytes());
    }
    Ok(hex::encode(h.finalize()))
}

/// Whether the game folder must be built again for `now`.
pub fn needs_build(before: Option<&Built>, now: &Built, game_dir: &Path, exe: &str) -> bool {
    before != Some(now) || !game_dir.join(exe).is_file()
}

/// Copies the mod's own files over the built game folder. Returns how many were written. Under
/// [`PLAYER_FILES`] (the player's settings and profile) a file is only put where there is none yet:
/// a default the package ships never replaces what the player set.
pub fn apply_overlay(from: &Path, to: &Path) -> std::io::Result<usize> {
    overlay(from, to, false)
}

fn overlay(from: &Path, to: &Path, players: bool) -> std::io::Result<usize> {
    let mut n = 0;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        let players = players || PLAYER_FILES.iter().any(|p| e.file_name() == *p);
        if e.file_type()?.is_dir() {
            std::fs::create_dir_all(&target)?;
            n += overlay(&e.path(), &target, players)?;
        } else if !(players && target.exists()) {
            std::fs::copy(e.path(), &target)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Copies the save of an install of the plain game into the new game folder, when it has none yet.
/// The original is only read.
pub fn copy_first_save(disc: &Disc, install: &Path, game_dir: &Path) -> std::io::Result<bool> {
    let Some((from_game, _)) = install_data(disc, install) else { return Ok(false) };
    let Some((src_dir, _)) = game_data(&from_game, &disc.build.data_dirs) else { return Ok(false) };
    let Some((dst_dir, _)) = game_data(game_dir, &disc.build.data_dirs) else { return Ok(false) };
    let (src, dst) = (from_game.join(src_dir), game_dir.join(dst_dir));
    if dst.join("nand").exists() || !src.join("nand").is_dir() {
        return Ok(false);
    }
    for name in ["nand", "nand_online"] {
        if src.join(name).is_dir() && !dst.join(name).exists() {
            copy_tree(&src.join(name), &dst.join(name))?;
        }
    }
    Ok(true)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        } else {
            std::fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// What of the player's lives in the game folder besides the save: the game's settings and Ember's
/// profile. Uninstall keeps them; an update must not replace them.
pub const PLAYER_FILES: [&str; 2] = ["tvc.ini", "TvCEmber"];

/// Before an uninstall: everything of the player's goes to `keep`, so removing the mod's folder
/// never loses it: the save (`nand`, `nand_online`) of every data folder, built or not (a failed
/// rebuild can leave the save without the game data), as `<data folder>/<name>`, and
/// [`PLAYER_FILES`]. Returns the folder they went to, if there was anything.
pub fn keep_save(game: &Game, dir: &Path, keep: &Path) -> std::io::Result<Option<PathBuf>> {
    let Some(disc) = &game.disc else { return Ok(None) };
    let game_dir = dir.join(&disc.build.game);
    let mut any = false;
    for d in &disc.build.data_dirs {
        for name in ["nand", "nand_online"] {
            let from = game_dir.join(d).join(name);
            if from.is_dir() {
                copy_tree(&from, &keep.join(d).join(name))?;
                any = true;
            }
        }
    }
    for name in PLAYER_FILES {
        let from = game_dir.join(name);
        if from.is_dir() {
            copy_tree(&from, &keep.join(name))?;
            any = true;
        } else if from.is_file() {
            std::fs::create_dir_all(keep)?;
            std::fs::copy(&from, keep.join(name))?;
            any = true;
        }
    }
    Ok(any.then(|| keep.to_path_buf()))
}

// ------------------------------------------------------------------ starting the game

/// How the game starts: its exe, arguments, working folder and environment.
#[derive(Debug, Clone, PartialEq)]
pub struct LaunchLine {
    pub exe: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

pub fn launch_line(game: &Game, dir: &Path) -> Result<LaunchLine, String> {
    let disc = game.disc.as_ref().ok_or("not a disc game")?;
    let game_dir = dir.join(&disc.build.game);
    let exe = dir.join(&game.module.launcher);
    if !exe.is_file() {
        return Err("the game is not built yet".into());
    }
    let (data_dir, _) =
        game_data(&game_dir, &disc.build.data_dirs).ok_or("the game's disc data is missing; set it up again")?;
    let data = format!("{data_dir}/DATA");
    let sep = |s: String| if cfg!(windows) { s.replace('/', "\\") } else { s };
    let args = disc.build.args.iter().map(|a| sep(a.replace("{data}", &data))).collect();
    let env = disc.build.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    Ok(LaunchLine { exe, args, cwd: game_dir, env })
}

/// The game's own output (it logs to stderr), kept from its last start for log bundles.
pub const GAME_LOG: &str = "tvc-ember-game.log";

/// Starts the game; returns its process id. Its output goes to GAME_LOG in the game folder, never
/// to the launcher's own (a launcher started from a console would otherwise wait on the game).
pub fn start(game: &Game, dir: &Path) -> Result<u32, String> {
    let l = launch_line(game, dir)?;
    let mut cmd = std::process::Command::new(&l.exe);
    cmd.args(&l.args).current_dir(&l.cwd).envs(l.env.iter().map(|(k, v)| (k, v)));
    cmd.stdin(std::process::Stdio::null());
    match std::fs::File::create(l.cwd.join(GAME_LOG)).and_then(|f| Ok((f.try_clone()?, f))) {
        Ok((out, err)) => cmd.stdout(out).stderr(err),
        Err(_) => cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()),
    };
    cmd.spawn().map(|c| c.id()).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ setting up and updating

/// Where the build's data comes from.
#[derive(Debug, Clone)]
pub enum From {
    /// A disc image or extracted disc the player picked.
    Disc(PathBuf),
    /// An install of the plain game: its data is copied, and its save when the mod has none yet.
    Install(PathBuf),
    /// The data already in the mod's folder (an update).
    Kept,
}

/// Steps the page lists.
pub const STEPS: [&str; 7] = [
    "Check your disc",
    "Download the mod",
    "Download the build tools",
    "Visual C++ runtime",
    "Build the game from your disc",
    "Add the mod's files",
    "Done",
];

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub step: usize,
    /// The installer's own step, while it builds.
    pub text: String,
    pub detail: String,
    /// 0..1, or -1 when it cannot be told.
    pub fraction: f32,
    /// While it builds: the installer's phase (disc, translate, compile, link, ...), its own fraction, the time since
    /// the build started and the time left (None while it is still estimated). Older installers send none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub phase: String,
    #[serde(default)]
    pub phase_fraction: f32,
    pub elapsed: Option<f32>,
    pub eta: Option<f32>,
}

/// What `setup` needs from the launcher.
pub struct Setup<'a> {
    pub http: &'a reqwest::Client,
    pub feed: &'a Feed,
    pub data: &'a Path,
    pub game: &'a Game,
    pub channel: String,
    /// A release by tag (going back), else the newest.
    pub tag: Option<String>,
    pub previous: Option<Installed>,
    pub from: From,
    /// The player asked for this build (set up, "Build again", another disc): build even when the
    /// same source, tools and disc built the folder already. An update builds only what changed.
    pub force: bool,
    pub running: &'a Running,
}

/// The mod's folder: always the launcher's own (never the plain game's install).
pub fn mod_dir(data: &Path, game: &Game) -> PathBuf {
    data.join("mods").join(&game.module.folder)
}

/// Downloads a release asset into downloads/, checked against its checksum (kept when it already matches).
async fn fetch(s: &Setup<'_>, r: &Release, mut on: impl FnMut(u64, u64)) -> Result<(PathBuf, String), BuildError> {
    let want = install::expected_sha256(s.http, r).await?;
    let file = s.data.join("downloads").join(&r.asset);
    let have = file.is_file() && install::sha256_file(&file).map(|h| h == want).unwrap_or(false);
    if !have {
        install::download(s.http, r, &want, &file, |d, t| {
            on(d, t);
            !s.running.cancelled()
        })
        .await?;
    }
    Ok((file, want))
}

/// Unpacks a zip into `dir`, replacing what was there (a package holds no player files).
fn unpack_fresh(zip: &Path, dir: &Path) -> Result<(), BuildError> {
    let staged = dir.with_extension("new");
    if staged.exists() {
        std::fs::remove_dir_all(&staged)?;
    }
    if let Err(e) = install::extract(zip, &staged) {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(e.into());
    }
    let old = dir.with_extension("old");
    if old.exists() {
        std::fs::remove_dir_all(&old)?;
    }
    if dir.exists() {
        std::fs::rename(dir, &old)?;
    }
    std::fs::rename(&staged, dir)?;
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// The toolchain of a release, unpacked once per checksum in <data>/tools: a release with the same
/// tools downloads nothing. Older ones are removed.
async fn tools_dir(
    s: &Setup<'_>,
    r: &Release,
    on: &(dyn Fn(Progress) + Send + Sync),
) -> Result<(PathBuf, String), BuildError> {
    let say = |text: &str, fraction: f32| {
        on(Progress { step: 2, text: text.into(), detail: r.asset.clone(), fraction, ..Default::default() })
    };
    let sha = install::expected_sha256(s.http, r).await?;
    let root = s.data.join("tools");
    let dir = root.join(format!("{}-{}", s.game.id, &sha[..16]));
    if dir.join(".complete").is_file() {
        say("Build tools: already here", 1.0);
    } else {
        let (zip, _) = fetch(s, r, |d, t| say(STEPS[2], d as f32 / t.max(1) as f32)).await?;
        unpack_fresh(&zip, &dir)?;
        std::fs::write(dir.join(".complete"), &sha)?;
        let _ = std::fs::remove_file(&zip);
    }
    for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with(&format!("{}-", s.game.id)) && e.path() != dir && !name.ends_with(".new") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    Ok((dir, sha))
}

/// Sets the game up from the player's disc, or updates it. `on` gets the progress. Returns the
/// record to keep. Nothing of the game is downloaded; the plain game's install and the player's disc
/// are only read.
pub async fn setup(s: Setup<'_>, on: &(dyn Fn(Progress) + Send + Sync)) -> Result<Installed, BuildError> {
    let disc = s.game.disc.as_ref().ok_or_else(|| BuildError::Other("not a disc game".into()))?;
    if !cfg!(windows) {
        return Err(BuildError::Other(format!(
            "{} is built with Windows tools; Linux is not supported yet",
            s.game.module.name
        )));
    }
    let say = |step: usize, text: &str, detail: String, fraction: f32| {
        on(Progress { step, text: text.into(), detail, fraction, ..Default::default() });
    };
    let dir = s.previous.as_ref().map(|m| m.dir.clone()).unwrap_or_else(|| mod_dir(s.data, s.game));
    let game_dir = dir.join(&disc.build.game);

    // 1. The disc, before anything is downloaded.
    say(0, STEPS[0], String::new(), -1.0);
    let (source_path, install) = match &s.from {
        From::Disc(p) => (Some(p.clone()), None),
        From::Install(p) => (None, Some(p.clone())),
        From::Kept => (None, None),
    };
    let disc_arg = match (&source_path, &install) {
        (Some(p), _) => {
            let c = check(disc, p);
            if c.verdict != Verdict::Ok {
                return Err(BuildError::Installer { code: "disc".into(), text: c.text });
            }
            Some(c.data.clone().unwrap_or_else(|| p.clone()))
        }
        (None, Some(p)) => {
            let c = check(disc, p);
            if c.verdict != Verdict::Ok || c.data.is_none() {
                return Err(BuildError::Installer { code: "disc".into(), text: c.text });
            }
            c.data
        }
        (None, None) => {
            let (_, data) = game_data(&game_dir, &disc.build.data_dirs).ok_or_else(|| {
                BuildError::Other("the disc data is gone from the mod's folder: set it up from your disc again".into())
            })?;
            let id = data_id(&data).unwrap_or_default();
            if !disc.ids.contains(&id) {
                return Err(BuildError::Installer { code: "disc".into(), text: verdict(disc, &id).1 });
            }
            None
        }
    };

    // 2. The package and the toolchain: the mod's own code only.
    let ch = s.game.module.channel(&s.channel).ok_or_else(|| BuildError::Other("unknown channel".into()))?.clone();
    let listing = s.feed.list(s.http, &ch.repo, false).await.map_err(|e| BuildError::Other(e.to_string()))?;
    let release = match &s.tag {
        None => releases::pick(&ch, &listing.releases),
        Some(t) => releases::candidates(&ch, &listing.releases).into_iter().find(|r| &r.tag == t),
    }
    .ok_or_else(|| BuildError::Other(format!("no {} release with a package yet", ch.label)))?;
    let tools_list = match &disc.build.tools_repo {
        Some(repo) => s.feed.list(s.http, repo, false).await.map_err(|e| BuildError::Other(e.to_string()))?.releases,
        None => listing.releases,
    };
    let tools_rel = tools_release(&ch, &disc.build.tools, &release.tag, &tools_list)
        .ok_or_else(|| BuildError::Other(format!("release {} has no build tools", release.tag)))?;

    say(1, STEPS[1], release.asset.clone(), 0.0);
    let (pkg_zip, _) =
        fetch(&s, &release, |d, t| say(1, STEPS[1], release.asset.clone(), d as f32 / t.max(1) as f32)).await?;
    let package = dir.join("package");
    unpack_fresh(&pkg_zip, &package)?;
    let _ = std::fs::remove_file(&pkg_zip);
    let installer = package.join(&disc.build.installer);
    let source = package.join(&disc.build.source);
    let overlay = package.join(&disc.build.overlay);
    for (what, p) in [("installer", &installer), ("source", &source), ("mod files", &overlay)] {
        if !p.exists() {
            return Err(BuildError::Other(format!("the package has no {what} ({})", p.display())));
        }
    }
    let pb = PackageBuild::load(&package)?;

    say(2, STEPS[2], tools_rel.asset.clone(), 0.0);
    let (tools, tools_sha) = tools_dir(&s, &tools_rel, on).await?;

    // 3. The Microsoft Visual C++ runtime the build tools and the mod's overlay need: checked on every setup (built
    //    or not), installed from the build tools when it is missing (Windows asks for permission).
    say(3, STEPS[3], String::new(), -1.0);
    let vc = VcRuntime { installer: installer.clone(), tools: tools.clone() };
    let mut vc_text = STEPS[3].to_string();
    tokio::task::block_in_place(|| {
        run_vcruntime(&vc, s.running, |l| match l {
            Line::Step { text: t, .. } => {
                vc_text = t.clone();
                say(3, &vc_text, String::new(), -1.0);
            }
            Line::Detail(d) => say(3, &vc_text, d.clone(), -1.0),
            _ => {}
        })
    })?;
    say(3, "Visual C++ runtime: ready", String::new(), 1.0);

    // 4. Build, unless the same source, tools and options built the folder already (for the same disc).
    let mut now = Built { disc: String::new(), source: tree_hash(&source)?, tools: tools_sha, cmake: pb.cmake.clone() };
    let before = s.previous.as_ref().and_then(|m| m.build.clone());
    let kept_disc = game_data(&game_dir, &disc.build.data_dirs).and_then(|(_, d)| data_id(&d)).unwrap_or_default();
    now.disc = kept_disc.clone();
    let exe_rel = Path::new(&s.game.module.launcher).strip_prefix(&disc.build.game).unwrap_or(Path::new("tvc.exe"));
    let new_disc = disc_arg.is_some() && before.as_ref().is_none_or(|b| b.disc != kept_disc || kept_disc.is_empty());
    if s.force || new_disc || needs_build(before.as_ref(), &now, &game_dir, &exe_rel.to_string_lossy()) {
        let p = Prepare {
            installer,
            disc: disc_arg,
            dir: dir.clone(),
            tools,
            source,
            cmake: pb.cmake,
            disc_ids: disc.ids.clone(),
        };
        let mut shown = Progress { step: 4, text: STEPS[4].to_string(), fraction: -1.0, ..Default::default() };
        let built = tokio::task::block_in_place(|| {
            run_prepare(&p, s.running, |l| {
                match l {
                    Line::Step { text: t, .. } => (shown.text, shown.detail) = (t.clone(), String::new()),
                    Line::Progress(f) => shown.fraction = *f,
                    Line::Detail(d) => shown.detail = d.clone(),
                    Line::Phase { id, fraction, elapsed, eta } => {
                        (shown.phase, shown.phase_fraction, shown.elapsed, shown.eta) =
                            (id.clone(), *fraction, Some(*elapsed), *eta)
                    }
                    _ => return,
                }
                on(shown.clone());
            })
        })?;
        if !crate::steam::same_folder(&built, &game_dir) {
            return Err(BuildError::Other(format!(
                "the installer built into {}, not {}",
                built.display(),
                game_dir.display()
            )));
        }
        now.disc = game_data(&game_dir, &disc.build.data_dirs).and_then(|(_, d)| data_id(&d)).unwrap_or_default();
    } else {
        say(4, "Already built from this source: nothing to compile", String::new(), 1.0);
    }

    // 5. The mod's own files, and a first save from the plain game's install.
    say(5, STEPS[5], String::new(), -1.0);
    apply_overlay(&overlay, &game_dir)?;
    if let Some(i) = &install {
        copy_first_save(disc, i, &game_dir)?;
    }
    say(6, STEPS[6], String::new(), 1.0);
    let launcher = dir.join(&s.game.module.launcher);
    Ok(Installed {
        channel: s.channel.clone(),
        tag: release.tag.clone(),
        launcher_crc: crate::package::crc_of(&launcher).ok(),
        dir,
        installed_at: install::now(),
        game_dir,
        appid: 0,
        steam_shortcut: s.previous.as_ref().is_some_and(|m| m.steam_shortcut),
        adopted: false,
        build: Some(now),
    })
}

/// The build tools asset (`pattern`) of the release tagged `tag` in `list`: the channel's own
/// release, or the release of the same tag in the repo the catalog names for the tools.
fn tools_release(
    ch: &crate::catalog::Channel,
    pattern: &str,
    tag: &str,
    list: &[releases::GhRelease],
) -> Option<releases::Release> {
    let re = Regex::new(pattern).ok()?;
    let r = list.iter().find(|r| r.tag_name == tag)?;
    let a = r.assets.iter().find(|a| re.is_match(&a.name))?;
    let only = crate::catalog::Channel { asset: format!("^{}$", regex::escape(&a.name)), ..ch.clone() };
    releases::candidates(&only, std::slice::from_ref(r)).into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;

    fn gh(tag: &str, assets: &[&str]) -> releases::GhRelease {
        releases::GhRelease {
            tag_name: tag.into(),
            name: None,
            draft: false,
            prerelease: true,
            published_at: Some("2026-12-01T00:00:00Z".into()),
            body: None,
            html_url: String::new(),
            assets: assets
                .iter()
                .map(|n| releases::GhAsset {
                    name: n.to_string(),
                    size: 1,
                    browser_download_url: format!("https://github.com/o/r/releases/download/{tag}/{n}"),
                    digest: None,
                })
                .collect(),
        }
    }

    #[test]
    fn finds_the_package_and_build_tools_of_a_release() {
        let g = tvc();
        let ch = &g.module.channels[0];
        let tools = &g.disc.as_ref().unwrap().build.tools;
        let tag = "v0.1.0-beta.1";
        let names = ["TvC_Ember_0.1.0-beta.1_package.zip", "TvC_Ember_0.1.0-beta.1_tools.zip", "SHA256SUMS"];
        let list = [gh("v0.1.0-beta.2", &["TvC_Ember_0.1.0-beta.2_package.zip"]), gh(tag, &names)];

        let pkg = releases::candidates(ch, &list);
        assert_eq!(pkg.len(), 2);
        let pkg = pkg.into_iter().find(|r| r.tag == tag).unwrap();
        assert_eq!(pkg.asset, names[0]);
        assert!(pkg.checksum_url.as_deref().unwrap().ends_with("/SHA256SUMS"));

        let t = tools_release(ch, tools, tag, &list).unwrap();
        assert_eq!((t.tag.as_str(), t.asset.as_str()), (tag, names[1]));
        assert!(t.checksum_url.as_deref().unwrap().ends_with("/SHA256SUMS"));
        // Only the release of the same tag counts, in whichever repo's list it is given.
        assert!(tools_release(ch, tools, "v0.1.0-beta.2", &list).is_none());
        let tools_repo = [gh(tag, &["TvC_Ember_0.1.0-beta.1_tools.zip"])];
        assert_eq!(tools_release(ch, tools, tag, &tools_repo).unwrap().asset, names[1]);
        assert!(tools_release(ch, tools, "v0.0.9", &tools_repo).is_none());
    }

    fn tvc() -> Game {
        Catalog::bundled().game("tvc").unwrap().clone()
    }

    fn iso(id: &[u8; 6], at: usize, magic: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        b[..magic.len()].copy_from_slice(magic);
        b[at..at + 6].copy_from_slice(id);
        b[at + 0x18..at + 0x1C].copy_from_slice(&[0x5D, 0x1C, 0x9E, 0xA3]);
        b
    }

    #[test]
    fn reads_the_id_of_every_image_kind() {
        assert_eq!(image_id(&iso(b"STKP08", 0, b"")).as_deref(), Some("STKP08"));
        assert_eq!(image_id(&iso(b"STKE08", 0x58, b"RVZ\x01")).as_deref(), Some("STKE08"));
        assert_eq!(image_id(&iso(b"STKJ08", 0x58, b"WIA\x01")).as_deref(), Some("STKJ08"));
        assert_eq!(image_id(&iso(b"RSBE01", 0x200, b"WBFS")).as_deref(), Some("RSBE01"));
        let mut not_wii = iso(b"STKP08", 0, b"");
        not_wii[0x18] = 0;
        assert_eq!(image_id(&not_wii), None);
        assert_eq!(image_id(b"short"), None);
    }

    fn data(dir: &Path, id: &str) {
        std::fs::create_dir_all(dir.join("sys")).unwrap();
        std::fs::write(dir.join("sys/main.dol"), "dol").unwrap();
        std::fs::write(dir.join("sys/boot.bin"), format!("{id}rest")).unwrap();
    }

    #[test]
    fn reads_ciso_gcz_and_refuses_nkit_and_split_wbfs() {
        use std::io::Write;
        let g = tvc();
        let d = g.disc.as_ref().unwrap();
        let t = tempfile::tempdir().unwrap();
        let disc_head = iso(b"STKP08", 0, b"");
        // CISO: "CISO", block size, map (block 0 stored), the first block at 0x8000.
        let mut ciso = vec![0u8; 0x8000];
        ciso[..4].copy_from_slice(b"CISO");
        ciso[4..8].copy_from_slice(&0x8000u32.to_le_bytes());
        ciso[8] = 1;
        ciso.extend_from_slice(&disc_head);
        std::fs::write(t.path().join("a.ciso"), &ciso).unwrap();
        let c = check(d, &t.path().join("a.ciso"));
        assert_eq!((c.verdict, c.id.as_deref()), (Verdict::Ok, Some("STKP08")));
        // GCZ: two blocks, the first zlib-compressed, the second stored raw.
        let block = 0x8000usize;
        let mut b0 = disc_head.clone();
        b0.resize(block, 0);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&b0).unwrap();
        let z0 = z.finish().unwrap();
        let raw1 = vec![7u8; block];
        let mut gcz = Vec::new();
        gcz.extend_from_slice(&[0x01, 0xC0, 0x0B, 0xB1]);
        gcz.extend_from_slice(&0u32.to_le_bytes());
        gcz.extend_from_slice(&((z0.len() + raw1.len()) as u64).to_le_bytes());
        gcz.extend_from_slice(&((2 * block) as u64).to_le_bytes());
        gcz.extend_from_slice(&(block as u32).to_le_bytes());
        gcz.extend_from_slice(&2u32.to_le_bytes());
        gcz.extend_from_slice(&0u64.to_le_bytes());
        gcz.extend_from_slice(&((z0.len() as u64) | (1 << 63)).to_le_bytes());
        gcz.extend_from_slice(&[0u8; 8]);
        gcz.extend_from_slice(&z0);
        gcz.extend_from_slice(&raw1);
        std::fs::write(t.path().join("a.gcz"), &gcz).unwrap();
        let c = check(d, &t.path().join("a.gcz"));
        assert_eq!((c.verdict, c.id.as_deref()), (Verdict::Ok, Some("STKP08")), "{}", c.text);
        std::fs::write(t.path().join("bad.gcz"), &gcz[..40]).unwrap();
        assert_eq!(check(d, &t.path().join("bad.gcz")).verdict, Verdict::NotDisc);
        // NKit: by its mark in the disc header, or by name.
        let mut nkit = disc_head.clone();
        nkit[0x200..0x204].copy_from_slice(b"NKIT");
        std::fs::write(t.path().join("n.iso"), &nkit).unwrap();
        let c = check(d, &t.path().join("n.iso"));
        assert_eq!(c.verdict, Verdict::Unsupported);
        assert!(c.text.contains("NKit"), "{}", c.text);
        std::fs::write(t.path().join("x.nkit.iso"), &disc_head).unwrap();
        assert_eq!(check(d, &t.path().join("x.nkit.iso")).verdict, Verdict::Unsupported);
        // A split WBFS, picked as its first file or a part.
        std::fs::write(t.path().join("s.wbfs"), iso(b"STKP08", 0x200, b"WBFS")).unwrap();
        assert_eq!(check(d, &t.path().join("s.wbfs")).verdict, Verdict::Ok);
        std::fs::write(t.path().join("s.wbf1"), b"part").unwrap();
        let c = check(d, &t.path().join("s.wbfs"));
        assert_eq!(c.verdict, Verdict::Unsupported);
        assert!(c.text.contains("Join the parts"), "{}", c.text);
        assert_eq!(check(d, &t.path().join("s.wbf1")).verdict, Verdict::Unsupported);
        // No DolphinTool at hand: the plain verdict stays.
        std::fs::write(t.path().join("j.bin"), b"junk").unwrap();
        assert_eq!(
            check_with_tool(d, &t.path().join("j.bin"), Some(&t.path().join("none.exe"))).verdict,
            Verdict::NotDisc
        );
    }

    #[test]
    fn tells_the_right_disc_from_the_wrong_ones() {
        let g = tvc();
        let d = g.disc.as_ref().unwrap();
        let t = tempfile::tempdir().unwrap();
        let img = |name: &str, bytes: Vec<u8>| {
            let p = t.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            check(d, &p)
        };
        let ok = img("pal.rvz", iso(b"STKP08", 0x58, b"RVZ\x01"));
        assert_eq!((ok.verdict, ok.kind, ok.id.as_deref()), (Verdict::Ok, Kind::Image, Some("STKP08")));
        let us = img("us.iso", iso(b"STKE08", 0, b""));
        assert_eq!(us.verdict, Verdict::OtherDisc);
        assert!(us.text.contains("North American"), "{}", us.text);
        assert_eq!(img("other.wbfs", iso(b"RSBE01", 0x200, b"WBFS")).verdict, Verdict::NotGame);
        assert_eq!(img("x.txt", b"hello".to_vec()).verdict, Verdict::NotDisc);
        assert_eq!(check(d, &t.path().join("missing.iso")).verdict, Verdict::Unreadable);

        // Extracted: the partition itself or its DATA folder.
        data(&t.path().join("ex1"), "STKP08");
        data(&t.path().join("ex2/DATA"), "STKJ08");
        let a = check(d, &t.path().join("ex1"));
        assert_eq!((a.kind, a.verdict, a.data.unwrap()), (Kind::Folder, Verdict::Ok, t.path().join("ex1")));
        let b = check(d, &t.path().join("ex2"));
        assert_eq!((b.kind, b.verdict), (Kind::Folder, Verdict::OtherDisc));
        std::fs::create_dir_all(t.path().join("empty")).unwrap();
        assert_eq!(check(d, &t.path().join("empty")).verdict, Verdict::NotDisc);
    }

    #[test]
    fn finds_plain_installs_in_both_layouts() {
        let g = tvc();
        let d = g.disc.as_ref().unwrap();
        let t = tempfile::tempdir().unwrap();
        // The new layout: <install>/TvC_Stars/game/DATA, picked as the install folder.
        data(&t.path().join("new/TvC_Stars/game/DATA"), "STKP08");
        std::fs::create_dir_all(t.path().join("new/TvC_Stars/game/nand")).unwrap();
        let n = check(d, &t.path().join("new"));
        assert_eq!((n.kind, n.verdict, n.save), (Kind::Install, Verdict::Ok, true));
        // The old (Spanish) layout, picked as the game folder itself.
        data(&t.path().join("old/TvC_Stars/juego/DATA"), "STKP08");
        let o = check(d, &t.path().join("old/TvC_Stars"));
        assert_eq!((o.kind, o.verdict, o.save), (Kind::Install, Verdict::Ok, false));
        assert_eq!(o.data.unwrap(), t.path().join("old/TvC_Stars/juego/DATA"));
    }

    #[test]
    fn first_save_is_copied_once_and_the_original_is_kept() {
        let g = tvc();
        let d = g.disc.as_ref().unwrap();
        let t = tempfile::tempdir().unwrap();
        let plain = t.path().join("plain");
        data(&plain.join("TvC_Stars/juego/DATA"), "STKP08");
        std::fs::create_dir_all(plain.join("TvC_Stars/juego/nand/title")).unwrap();
        std::fs::write(plain.join("TvC_Stars/juego/nand/title/save.bin"), "mine").unwrap();
        let ours = t.path().join("mod/TvC_Stars");
        data(&ours.join("game/DATA"), "STKP08");
        assert!(copy_first_save(d, &plain, &ours).unwrap());
        assert_eq!(std::fs::read_to_string(ours.join("game/nand/title/save.bin")).unwrap(), "mine");
        std::fs::write(ours.join("game/nand/title/save.bin"), "played since").unwrap();
        assert!(!copy_first_save(d, &plain, &ours).unwrap());
        assert_eq!(std::fs::read_to_string(ours.join("game/nand/title/save.bin")).unwrap(), "played since");
        assert_eq!(std::fs::read_to_string(plain.join("TvC_Stars/juego/nand/title/save.bin")).unwrap(), "mine");

        let keep = t.path().join("kept");
        std::fs::write(ours.join("tvc.ini"), "[pads]").unwrap();
        assert_eq!(keep_save(&g, &t.path().join("mod"), &keep).unwrap(), Some(keep.clone()));
        assert_eq!(std::fs::read_to_string(keep.join("game/nand/title/save.bin")).unwrap(), "played since");
        assert!(keep.join("tvc.ini").is_file());
    }

    #[test]
    fn uninstall_keeps_the_save_and_profile_without_game_data() {
        // A rebuild that failed after clearing DATA: no sys/main.dol, the save and profile still there.
        let g = tvc();
        let t = tempfile::tempdir().unwrap();
        let ours = t.path().join("mod/TvC_Stars");
        std::fs::create_dir_all(ours.join("game/nand/title")).unwrap();
        std::fs::write(ours.join("game/nand/title/save.bin"), "mine").unwrap();
        std::fs::create_dir_all(ours.join("juego/nand_online")).unwrap();
        std::fs::write(ours.join("juego/nand_online/x.bin"), "old").unwrap();
        std::fs::create_dir_all(ours.join("TvCEmber/replays")).unwrap();
        std::fs::write(ours.join("TvCEmber/profile.json"), "{}").unwrap();
        std::fs::write(ours.join("TvCEmber/replays/r1.rep"), "r").unwrap();
        let keep = t.path().join("kept");
        assert_eq!(keep_save(&g, &t.path().join("mod"), &keep).unwrap(), Some(keep.clone()));
        assert_eq!(std::fs::read_to_string(keep.join("game/nand/title/save.bin")).unwrap(), "mine");
        assert!(keep.join("juego/nand_online/x.bin").is_file());
        assert!(keep.join("TvCEmber/profile.json").is_file());
        assert!(keep.join("TvCEmber/replays/r1.rep").is_file());

        // Only settings: still reported, so the player is told where they went.
        let only = t.path().join("only/TvC_Stars");
        std::fs::create_dir_all(&only).unwrap();
        std::fs::write(only.join("tvc.ini"), "[pads]").unwrap();
        let keep2 = t.path().join("kept2");
        assert_eq!(keep_save(&g, &t.path().join("only"), &keep2).unwrap(), Some(keep2.clone()));
        assert_eq!(keep_save(&g, &t.path().join("none"), &t.path().join("kept3")).unwrap(), None);
    }

    #[test]
    fn installer_lines() {
        assert_eq!(parse_line("@tvcs 1 0.3.0"), Some(Line::Hello { protocol: 1, version: "0.3.0".into() }));
        assert_eq!(
            parse_line("@disc STKJ08 unsupported Version STKJ08 (Japan) is not supported"),
            Some(Line::Disc {
                id: Some("STKJ08".into()),
                state: "unsupported".into(),
                text: "Version STKJ08 (Japan) is not supported".into()
            })
        );
        assert_eq!(
            parse_line("@disc - not-wii Not a Wii disc").unwrap(),
            Line::Disc { id: None, state: "not-wii".into(), text: "Not a Wii disc".into() }
        );
        assert_eq!(
            parse_line("@step compile Compiling the PC version…\r"),
            Some(Line::Step { id: "compile".into(), text: "Compiling the PC version…".into() })
        );
        assert_eq!(parse_line("@progress 0.513"), Some(Line::Progress(0.513)));
        assert_eq!(parse_line("@progress -1"), Some(Line::Progress(-1.0)));
        assert_eq!(parse_line(r"@done C:\x\TvC_Stars"), Some(Line::Done(PathBuf::from(r"C:\x\TvC_Stars"))));
        assert_eq!(
            parse_line("@error build Compiling failed."),
            Some(Line::Error { code: "build".into(), text: "Compiling failed.".into() })
        );
        assert_eq!(
            parse_line("@phase compile 0.412 83 61"),
            Some(Line::Phase { id: "compile".into(), fraction: 0.412, elapsed: 83.0, eta: Some(61.0) })
        );
        assert_eq!(
            parse_line("@phase disc 0.100 4 -1"),
            Some(Line::Phase { id: "disc".into(), fraction: 0.1, elapsed: 4.0, eta: None })
        );
        assert_eq!(parse_line("@phase disc x 4 -1"), None);
        assert_eq!(
            parse_line("@times disc 20.1 s (14%), total 148.0 s"),
            Some(Line::Times("disc 20.1 s (14%), total 148.0 s".into()))
        );
        assert_eq!(parse_line("[12/400] clang"), None);
        assert_eq!(parse_line("@progress x"), None);
        assert_eq!(parse_line("@unknown thing"), None);
    }

    #[test]
    fn vcruntime_arguments() {
        let v = VcRuntime { installer: "i.exe".into(), tools: "T".into() };
        let a: Vec<String> = v.args().into_iter().map(|s| s.to_string_lossy().into_owned()).collect();
        assert_eq!(a, ["--vcruntime", "--tools", "T"]);
        assert_eq!(STEPS[3], "Visual C++ runtime");
        assert_eq!(STEPS.len(), 7);
    }

    #[test]
    fn prepare_arguments() {
        let p = Prepare {
            installer: "i.exe".into(),
            disc: None,
            dir: "D".into(),
            tools: "T".into(),
            source: "S".into(),
            cmake: vec!["-DTVC_LTO=thin".into()],
            disc_ids: vec!["STKP08".into()],
        };
        let a: Vec<String> = p.args().into_iter().map(|s| s.to_string_lossy().into_owned()).collect();
        assert_eq!(
            &a[..12],
            [
                "--prepare",
                "-",
                "D",
                "--tools",
                "T",
                "--source",
                "S",
                "--cmake",
                "-DTVC_LTO=thin",
                "--disc-ids",
                "STKP08",
                "--parent"
            ]
        );
        assert_eq!(a[12], std::process::id().to_string());
    }

    #[test]
    fn builds_again_only_when_something_changed() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("src/runtime")).unwrap();
        std::fs::write(t.path().join("src/CMakeLists.txt"), "a").unwrap();
        std::fs::write(t.path().join("src/runtime/x.c"), "b").unwrap();
        let h1 = tree_hash(&t.path().join("src")).unwrap();
        assert_eq!(h1, tree_hash(&t.path().join("src")).unwrap());
        std::fs::write(t.path().join("src/runtime/x.c"), "c").unwrap();
        let h2 = tree_hash(&t.path().join("src")).unwrap();
        assert_ne!(h1, h2);

        let game = t.path().join("TvC_Stars");
        std::fs::create_dir_all(&game).unwrap();
        let b = Built { disc: "STKP08".into(), source: h2.clone(), tools: "t".into(), cmake: vec![] };
        assert!(needs_build(None, &b, &game, "tvc.exe"));
        assert!(needs_build(Some(&b), &b, &game, "tvc.exe"), "no exe yet");
        std::fs::write(game.join("tvc.exe"), "").unwrap();
        assert!(!needs_build(Some(&b), &b, &game, "tvc.exe"));
        let other_tools = Built { tools: "t2".into(), ..b.clone() };
        assert!(needs_build(Some(&b), &other_tools, &game, "tvc.exe"));
        let other_opts = Built { cmake: vec!["-DTVC_LTO=thin".into()], ..b.clone() };
        assert!(needs_build(Some(&b), &other_opts, &game, "tvc.exe"));
    }

    #[test]
    fn package_build_options_are_only_defines() {
        let t = tempfile::tempdir().unwrap();
        assert!(PackageBuild::load(t.path()).unwrap().cmake.is_empty());
        std::fs::write(t.path().join("build.json"), r#"{"cmake":["-DTVC_LTO=thin","-DTVC_MARCH:STRING=x86-64-v2"]}"#)
            .unwrap();
        assert_eq!(PackageBuild::load(t.path()).unwrap().cmake.len(), 2);
        std::fs::write(t.path().join("build.json"), r#"{"cmake":["--trace"]}"#).unwrap();
        assert!(PackageBuild::load(t.path()).is_err());
        std::fs::write(t.path().join("build.json"), r#"{"cmake":["-DX=\"; calc"]}"#).unwrap();
        assert!(PackageBuild::load(t.path()).is_err());
    }

    #[test]
    fn launch_line_uses_the_data_folder_the_install_has() {
        let g = tvc();
        let t = tempfile::tempdir().unwrap();
        assert!(launch_line(&g, t.path()).is_err());
        data(&t.path().join("TvC_Stars/juego/DATA"), "STKP08");
        std::fs::write(t.path().join("TvC_Stars/tvc.exe"), "").unwrap();
        let LaunchLine { exe, args, cwd, env } = launch_line(&g, t.path()).unwrap();
        assert_eq!(exe, t.path().join("TvC_Stars/tvc.exe"));
        assert_eq!(cwd, t.path().join("TvC_Stars"));
        let want = if cfg!(windows) { r"juego\DATA\sys" } else { "juego/DATA/sys" };
        assert_eq!(args, [want]);
        assert_eq!(env, [("TVC_EMBER_NET".to_string(), "1".to_string())]);
        assert!(!env.iter().any(|(k, _)| k == "TVC_NOGPUPREF"), "a test-only switch never reaches players");
    }

    #[test]
    fn overlay_replaces_the_mods_files_only() {
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.path().join("ember"), t.path().join("game"));
        std::fs::create_dir_all(from.join("assets/brand")).unwrap();
        std::fs::write(from.join("tvc_ember.dll"), "new").unwrap();
        std::fs::write(from.join("assets/brand/a.png"), "png").unwrap();
        std::fs::create_dir_all(to.join("game/nand")).unwrap();
        std::fs::write(to.join("tvc_ember.dll"), "old").unwrap();
        std::fs::write(to.join("game/nand/save"), "save").unwrap();
        assert_eq!(apply_overlay(&from, &to).unwrap(), 2);
        assert_eq!(std::fs::read_to_string(to.join("tvc_ember.dll")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(to.join("game/nand/save")).unwrap(), "save");

        // Defaults for the player's settings and profile only fill in what is missing.
        std::fs::create_dir_all(from.join("TvCEmber")).unwrap();
        std::fs::write(from.join("tvc.ini"), "default").unwrap();
        std::fs::write(from.join("TvCEmber/profile.json"), "default").unwrap();
        std::fs::write(from.join("TvCEmber/new.json"), "default").unwrap();
        std::fs::create_dir_all(to.join("TvCEmber")).unwrap();
        std::fs::write(to.join("tvc.ini"), "mine").unwrap();
        std::fs::write(to.join("TvCEmber/profile.json"), "mine").unwrap();
        assert_eq!(apply_overlay(&from, &to).unwrap(), 3);
        assert_eq!(std::fs::read_to_string(to.join("tvc.ini")).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(to.join("TvCEmber/profile.json")).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(to.join("TvCEmber/new.json")).unwrap(), "default");
    }
}
