//! The catalog: which games Ember supports, which mod goes with each and
//! where its releases come from. A copy ships in the app; a newer one is
//! fetched from the launcher's repo when it can be reached.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA: u32 = 1;
pub const BUNDLED: &str = include_str!("../../../catalog/catalog.json");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(from = "RawCatalog", into = "RawCatalog")]
pub struct Catalog {
    pub schema: u32,
    /// Every game: the Steam games, then the games built from the player's own disc.
    pub games: Vec<Game>,
    pub reports: Reports,
    /// The servers the PC check measures the connection to.
    pub network: crate::pccheck::net::Targets,
}

/// The catalog as the file has it. Games built from the player's own disc are listed apart, in
/// `discGames`: launchers from before them refuse a game without a Steam app, so they must not
/// find one in `games`. They ignore the new list.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCatalog {
    schema: u32,
    games: Vec<Game>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    disc_games: Vec<Game>,
    #[serde(default)]
    reports: Reports,
    #[serde(default, skip_serializing_if = "crate::pccheck::net::Targets::is_empty")]
    network: crate::pccheck::net::Targets,
}

impl From<RawCatalog> for Catalog {
    fn from(r: RawCatalog) -> Catalog {
        let mut games = r.games;
        games.extend(r.disc_games);
        Catalog { schema: r.schema, games, reports: r.reports, network: r.network }
    }
}

impl From<Catalog> for RawCatalog {
    fn from(c: Catalog) -> RawCatalog {
        let (disc_games, games) = c.games.into_iter().partition(|g| g.disc.is_some());
        RawCatalog { schema: c.schema, games, disc_games, reports: c.reports, network: c.network }
    }
}

/// Where log bundles go. No url: bundles are only saved to disk.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Reports {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub id: String,
    pub name: String,
    pub short: String,
    /// Steam apps that are this game, the one most players use first. None for a game built from
    /// the player's own disc.
    #[serde(default)]
    pub steam: Vec<SteamApp>,
    /// The game has no store copy: the player brings their own disc and the game is built from it
    /// on their PC (TvC Ember). Only `discGames` in the file have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc: Option<Disc>,
    #[serde(rename = "mod")]
    pub module: Mod,
    /// Where Ember's bridge lists the game's public rooms (the Rooms tab), when it does. An entry
    /// this launcher cannot read or does not accept is left out (logged), never the whole catalog.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "rooms_or_none")]
    pub rooms: Option<Rooms>,
}

/// The public room list of a game and the link that joins one of its rooms (rooms.rs).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Rooms {
    /// The list, on the website (`rooms::SITE`).
    pub feed: String,
    /// The game's Ember opens `<scheme>://room/open?bridge=..&room=..`.
    pub link_scheme: String,
}

/// A rooms entry of another shape (a later catalog's, or a broken one) reads as none.
fn rooms_or_none<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Rooms>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| match serde_json::from_value(v) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("catalog: a rooms entry could not be read ({e}); left out");
            None
        }
    }))
}

/// A game built on the player's PC from their own disc: a static recompilation (TvC Stars) whose
/// installer reads the disc, translates the game's code to C and compiles it with the toolchain of
/// the release. Nothing of the game is downloaded: the mod's package holds the source, the
/// installer and the mod's own files, and the toolchain is a separate asset of the release.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Disc {
    /// Console of the disc ("wii"): how its header is read.
    pub platform: String,
    /// Disc IDs the mod plays ("STKP08").
    pub ids: Vec<String>,
    /// Other discs of the game, by ID, with what to tell the player about them.
    #[serde(default)]
    pub other: BTreeMap<String, String>,
    /// What the player needs, in words.
    pub label: String,
    pub build: DiscBuild,
    /// Where installs of the plain game (by its own installer) are: their disc data can be used.
    #[serde(default)]
    pub installs: DiscInstalls,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiscBuild {
    /// The installer inside the mod's package, run with --prepare (disc.rs).
    pub installer: String,
    /// The source tree inside the package that is compiled.
    pub source: String,
    /// A folder inside the package copied over the built game folder (the mod's own files).
    pub overlay: String,
    /// The toolchain: an asset of the same release (pattern), kept by its checksum between releases.
    pub tools: String,
    /// owner/name of the repo that publishes the toolchain, when not the channel's: its release with
    /// the same tag holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools_repo: Option<String>,
    /// The game folder the installer makes inside the mod folder.
    pub game: String,
    /// Folders in the game folder that hold the disc data and the save (<folder>/DATA,
    /// <folder>/nand); the first is the one new installs get.
    pub data_dirs: Vec<String>,
    /// Arguments of the game exe; {data} is the data folder, relative to the game folder.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment the game starts with (only TVC_ names).
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// Installs of the plain game the launcher can take the disc data (and a first save) from.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiscInstalls {
    /// HKCU key and value that name an install folder.
    #[serde(default)]
    pub registry: Option<(String, String)>,
    /// Usual install folders, starting with {home}/.
    #[serde(default)]
    pub folders: Vec<String>,
    /// The game folder inside an install folder.
    #[serde(default)]
    pub game: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SteamApp {
    pub appid: u32,
    /// The game exe, relative to the game folder ('/' separated).
    pub exe: String,
    /// Usual folder names under steamapps/common.
    pub folders: Vec<String>,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Mod {
    pub name: String,
    #[serde(default)]
    pub blurb: String,
    /// Folder name the mod is installed in (never the game's folder).
    pub folder: String,
    /// The mod's own launcher, relative to its folder.
    pub launcher: String,
    /// The launcher's option that names the game folder, when it has one.
    #[serde(default)]
    pub game_arg: Option<String>,
    /// When `game_arg` is passed: always (the folder found), or only for a folder the player picked
    /// in the launcher, when the mod keeps its own choice (SFxT: the game folder is the one chosen
    /// on its folder page, and `--game` would override it with a Steam copy).
    #[serde(default)]
    pub game_arg_when: GameArgWhen,
    #[serde(default)]
    pub art: Art,
    pub channels: Vec<Channel>,
    /// Where the mod writes its logs.
    #[serde(default)]
    pub logs: Vec<LogSource>,
    /// How to recognise a copy installed without the launcher.
    #[serde(default)]
    pub existing: Existing,
    /// Game data the mod lines up (SFxT): checked and patched by the launcher.
    #[serde(default)]
    pub edition: Option<Edition>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum GameArgWhen {
    #[default]
    Always,
    Picked,
}

/// The game data a mod expects, listed by a manifest inside the mod's package.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Edition {
    /// The manifest, relative to the mod's folder ('/' separated).
    pub manifest: String,
    /// What the page calls the target ("Community Fix v1.1 data").
    pub label: String,
    /// Folders inside the game folder an old drop-in install of the mod may
    /// have moved XLiveLessNess's DLC packs to.
    #[serde(default)]
    pub drop_in_folders: Vec<String>,
}

/// Where a copy of the mod installed by its own setup, by hand from the zip
/// or by a Steam Deck installer is found.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Existing {
    /// A file beside the launcher that only this mod has (several mods ship a
    /// "Launcher.exe").
    #[serde(default)]
    pub marker: Option<String>,
    /// Windows uninstall keys the mod's own setup writes (Inno "{AppId}_is1").
    #[serde(default)]
    pub uninstall_keys: Vec<String>,
    /// Folders it is usually in, starting with {localappdata} (Windows) or
    /// {prefix}, the game's Proton prefix (Linux).
    #[serde(default)]
    pub folders: Vec<String>,
    /// A link scheme whose Windows handler is the mod's launcher.
    #[serde(default)]
    pub link_scheme: Option<String>,
}

/// A folder of logs. dir starts with {appdata}, {localappdata} or {mod};
/// files are name patterns (no folders).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LogSource {
    pub dir: String,
    pub files: Vec<String>,
    /// Crash dump name patterns, kept apart from `files` so a launcher from
    /// before dumps (which would read them as text) never picks them up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dumps: Vec<String>,
}

/// Pictures inside the mod package, for its Steam entry.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Art {
    pub icon: Option<String>,
    pub wide: Option<String>,
    pub portrait: Option<String>,
    pub hero: Option<String>,
    pub logo: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: String,
    pub label: String,
    /// owner/name on GitHub.
    pub repo: String,
    /// Whether pre-releases count for this channel.
    pub prerelease: bool,
    /// Tags that belong to the channel (others, like "steamdeck", are skipped).
    pub tag: String,
    /// The package asset's name.
    pub asset: String,
}

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("catalog is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("catalog schema {0} is newer than this launcher reads ({SCHEMA}); update the launcher")]
    Schema(u32),
    #[error("catalog: {0}")]
    Invalid(String),
}

/// Names other repos for channels while testing a release host (`Catalog::override_repos`).
pub const REPO_ENV: &str = "EMBER_GAMES_REPO";

/// A plain GitHub owner/name.
fn repo_ok(repo: &str) -> bool {
    repo.split('/').count() == 2
        && repo.split('/').all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
}

fn safe_relative(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with(['/', '\\'])
        && !p.contains(':')
        && p.split(['/', '\\']).all(|s| !s.is_empty() && s != "..")
}

/// What the game's own launch line and folders may hold: no quotes, line breaks or variables.
fn plain_text(v: &str) -> bool {
    !v.contains(['"', '\n', '\r', '%', '\0'])
}

fn check_disc(d: &Disc) -> Result<(), String> {
    let id = |s: &String| s.len() == 6 && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    if d.platform != "wii" {
        return Err(format!("disc platform '{}' is not known", d.platform));
    }
    if d.ids.is_empty() || !d.ids.iter().chain(d.other.keys()).all(id) {
        return Err("bad disc ids".into());
    }
    let b = &d.build;
    let one = |f: &String| safe_relative(f) && !f.contains(['/', '\\']);
    let paths_ok = [&b.installer, &b.source, &b.overlay].iter().all(|p| safe_relative(p))
        && one(&b.game)
        && !b.data_dirs.is_empty()
        && b.data_dirs.iter().all(one)
        && (d.installs.game.is_empty() || one(&d.installs.game));
    if !paths_ok {
        return Err("unsafe disc build paths".into());
    }
    Regex::new(&b.tools).map_err(|e| format!("bad tools pattern: {e}"))?;
    if let Some(r) = b.tools_repo.as_deref().filter(|r| !repo_ok(r)) {
        return Err(format!("bad tools repo '{r}'"));
    }
    let env_name = |k: &String| {
        k.len() > 4
            && k.starts_with("TVC_")
            && k.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
    };
    if !b.args.iter().all(|a| !a.is_empty() && plain_text(a))
        || !b.env.iter().all(|(k, v)| env_name(k) && plain_text(v))
    {
        return Err("unsafe disc launch arguments or environment".into());
    }
    let folders_ok = d.installs.folders.iter().all(|f| f.strip_prefix("{home}/").is_some_and(safe_relative));
    let reg_ok = d.installs.registry.as_ref().is_none_or(|(k, v)| {
        k.starts_with("Software\\") && !k.contains("..") && plain_text(k) && !v.is_empty() && plain_text(v)
    });
    if !folders_ok || !reg_ok {
        return Err("unsafe disc install hints".into());
    }
    Ok(())
}

impl Catalog {
    pub fn parse(text: &str) -> Result<Catalog, CatalogError> {
        let mut c: Catalog = serde_json::from_str(text)?;
        // A room list off the website or a link scheme that is not Ember's only loses that game's
        // Rooms tab; the rest of the catalog still counts.
        for g in &mut c.games {
            if g.rooms
                .as_ref()
                .is_some_and(|r| !crate::rooms::feed_ok(&r.feed) || !crate::rooms::scheme_ok(&r.link_scheme))
            {
                eprintln!("catalog: {}: room list or link scheme not accepted; left out", g.id);
                g.rooms = None;
            }
        }
        if c.schema > SCHEMA {
            return Err(CatalogError::Schema(c.schema));
        }
        let bad = |m: String| Err(CatalogError::Invalid(m));
        let mut ids = std::collections::HashSet::new();
        for g in &c.games {
            if !ids.insert(&g.id) || g.id.is_empty() || !g.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return bad(format!("game id '{}' is empty, repeated or not plain", g.id));
            }
            if g.steam.is_empty() && g.disc.is_none() {
                return bad(format!("{}: no Steam app", g.id));
            }
            if let Err(m) = g.disc.as_ref().map_or(Ok(()), check_disc) {
                return bad(format!("{}: {m}", g.id));
            }
            for a in &g.steam {
                if !safe_relative(&a.exe) || a.folders.iter().any(|f| !safe_relative(f) || f.contains(['/', '\\'])) {
                    return bad(format!("{}: unsafe exe or folder", g.id));
                }
            }
            let m = &g.module;
            if !safe_relative(&m.folder) || m.folder.contains(['/', '\\']) || !safe_relative(&m.launcher) {
                return bad(format!("{}: unsafe mod folder or launcher", g.id));
            }
            let art = [&m.art.icon, &m.art.wide, &m.art.portrait, &m.art.hero, &m.art.logo];
            if art.iter().any(|a| a.as_deref().is_some_and(|a| !safe_relative(a))) {
                return bad(format!("{}: unsafe art path", g.id));
            }
            for l in &m.logs {
                let rest = ["{appdata}", "{localappdata}", "{mod}"].iter().find_map(|t| l.dir.strip_prefix(t));
                let ok = rest.is_some_and(|r| r.is_empty() || (r.starts_with('/') && safe_relative(&r[1..])))
                    && !l.files.is_empty()
                    && l.files.iter().all(|f| !f.is_empty() && !f.contains(['/', '\\']) && !f.contains(".."));
                if !ok {
                    return bad(format!("{}: unsafe log source {}", g.id, l.dir));
                }
            }
            let e = &m.existing;
            let folders_ok = e.folders.iter().all(|f| {
                let rest = ["{localappdata}", "{prefix}"].iter().find_map(|t| f.strip_prefix(t));
                rest.is_some_and(|r| r.starts_with('/') && safe_relative(&r[1..]))
            });
            let plain =
                |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.{}".contains(&b));
            if !folders_ok
                || e.marker.as_deref().is_some_and(|x| !safe_relative(x))
                || !e.uninstall_keys.iter().all(|k| plain(k))
                || e.link_scheme.as_deref().is_some_and(|x| !plain(x) || x.contains(['{', '}']))
            {
                return bad(format!("{}: unsafe existing-install hints", g.id));
            }
            if let Some(ed) = &m.edition {
                let one = |f: &String| safe_relative(f) && !f.contains(['/', '\\']);
                if !safe_relative(&ed.manifest) || !ed.drop_in_folders.iter().all(one) {
                    return bad(format!("{}: unsafe edition paths", g.id));
                }
            }
            if m.channels.is_empty() {
                return bad(format!("{}: no channel", g.id));
            }
            for ch in &m.channels {
                if !repo_ok(&ch.repo) {
                    return bad(format!("{}: bad repo '{}'", g.id, ch.repo));
                }
                for re in [&ch.tag, &ch.asset] {
                    if let Err(e) = Regex::new(re) {
                        return bad(format!("{}/{}: bad pattern: {e}", g.id, ch.id));
                    }
                }
            }
        }
        Ok(c)
    }

    pub fn bundled() -> Catalog {
        Catalog::parse(BUNDLED).expect("bundled catalog is checked by tests")
    }

    /// Points channels at other repos, to try a release host before the catalog names it:
    /// `<game>[/<channel>]=<owner>/<repo>`, several separated by `;` (EMBER_GAMES_REPO). Without a
    /// channel every channel of the game moves. Returns the entries left out, with why.
    pub fn override_repos(&mut self, spec: &str) -> Vec<String> {
        let mut skipped = Vec::new();
        for entry in spec.split(';').map(str::trim).filter(|e| !e.is_empty()) {
            let Some((target, repo)) = entry.split_once('=').map(|(t, r)| (t.trim(), r.trim())) else {
                skipped.push(format!("'{entry}': not <game>[/<channel>]=<owner>/<repo>"));
                continue;
            };
            if !repo_ok(repo) {
                skipped.push(format!("'{entry}': bad repo '{repo}'"));
                continue;
            }
            let (game, channel) = match target.split_once('/') {
                Some((g, c)) => (g, Some(c)),
                None => (target, None),
            };
            let Some(g) = self.games.iter_mut().find(|g| g.id == game) else {
                skipped.push(format!("'{entry}': no game '{game}'"));
                continue;
            };
            let mut moved = 0;
            for ch in g.module.channels.iter_mut().filter(|c| channel.is_none_or(|id| c.id == id)) {
                ch.repo = repo.to_string();
                moved += 1;
            }
            if moved == 0 {
                skipped.push(format!("'{entry}': {game} has no channel '{}'", channel.unwrap_or_default()));
            }
        }
        skipped
    }

    /// The catalog with EMBER_GAMES_REPO applied (see `override_repos`); bad entries are logged and left out.
    pub fn with_env_repos(mut self) -> Catalog {
        if let Some(spec) = std::env::var_os(REPO_ENV) {
            for m in self.override_repos(&spec.to_string_lossy()) {
                eprintln!("{REPO_ENV} {m}; left out");
            }
        }
        self
    }

    pub fn game(&self, id: &str) -> Option<&Game> {
        self.games.iter().find(|g| g.id == id)
    }
}

impl Mod {
    pub fn channel(&self, id: &str) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_catalog_is_valid_and_has_the_four_games() {
        let c = Catalog::bundled();
        let ids: Vec<_> = c.games.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, ["usf4", "sfxt", "umvc3", "sfv", "tvc"]);
        let sfxt = c.game("sfxt").unwrap();
        assert_eq!(sfxt.steam.iter().map(|a| a.appid).collect::<Vec<_>>(), [55550, 209120]);
        assert_eq!(c.game("usf4").unwrap().module.channels.len(), 2);
        assert!(c.games.iter().all(|g| !g.module.logs.is_empty()));
        let steam_games = c.games.iter().filter(|g| g.disc.is_none());
        assert!(steam_games
            .into_iter()
            .all(|g| g.module.existing.marker.is_some() && !g.module.existing.folders.is_empty()));
        let tvc = c.game("tvc").unwrap();
        let disc = tvc.disc.as_ref().unwrap();
        assert!(tvc.steam.is_empty());
        assert_eq!(disc.ids, ["STKP08"]);
        assert!(disc.other.contains_key("STKE08") && disc.other.contains_key("STKJ08"));
        assert!(tvc.module.launcher.starts_with(&format!("{}/", disc.build.game)));
        // Players never get the test switches.
        assert!(disc.build.env.keys().all(|k| k != "TVC_NOGPUPREF" && !k.starts_with("TVC_DET")));
    }

    #[test]
    fn disc_games_stay_out_of_the_list_older_launchers_read() {
        let text = serde_json::to_string(&Catalog::bundled()).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
        let ids = |k: &str| -> Vec<String> {
            raw[k].as_array().unwrap().iter().map(|g| g["id"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(ids("games"), ["usf4", "sfxt", "umvc3", "sfv"]);
        assert_eq!(ids("discGames"), ["tvc"]);
        // What a launcher from before disc games reads: every game has a Steam app.
        assert!(raw["games"].as_array().unwrap().iter().all(|g| !g["steam"].as_array().unwrap().is_empty()));
        assert_eq!(Catalog::parse(&text).unwrap(), Catalog::bundled());
        // A catalog without discGames still reads.
        let mut old = raw.clone();
        old.as_object_mut().unwrap().remove("discGames");
        assert_eq!(Catalog::parse(&old.to_string()).unwrap().games.len(), 4);
    }

    #[test]
    fn refuses_unsafe_disc_games() {
        let base = Catalog::bundled();
        let i = base.games.iter().position(|g| g.id == "tvc").unwrap();
        let bad = |f: &dyn Fn(&mut Disc)| {
            let mut c = base.clone();
            f(c.games[i].disc.as_mut().unwrap());
            Catalog::parse(&serde_json::to_string(&c).unwrap()).is_err()
        };
        assert!(bad(&|d| d.build.installer = "../x.exe".into()));
        assert!(bad(&|d| d.build.game = "a/b".into()));
        assert!(bad(&|d| d.build.data_dirs.clear()));
        assert!(bad(&|d| d.ids = vec!["stkp08".into()]));
        assert!(bad(&|d| d.platform = "ps2".into()));
        assert!(bad(&|d| d.build.tools = "(".into()));
        assert!(bad(&|d| d.build.tools_repo = Some("FRaccie/../x".into())));
        assert!(bad(&|d| d.build.tools_repo = Some("FRaccie".into())));
        assert!(!bad(&|d| d.build.tools_repo = Some("Ember-Netplay-Org/TvC-Ember-Tools".into())));
        assert!(bad(&|d| d.build.args = vec!["\"x\" & calc".into()]));
        assert!(bad(&|d| {
            d.build.env.insert("PATH".into(), "x".into());
        }));
        assert!(bad(&|d| d.installs.folders = vec!["C:/x".into()]));
        assert!(bad(&|d| d.installs.registry = Some(("..\\Run".into(), "x".into()))));
        // Without a disc block a game still needs a Steam app.
        let mut c = base.clone();
        c.games[i].disc = None;
        assert!(Catalog::parse(&serde_json::to_string(&c).unwrap()).is_err());
    }

    #[test]
    fn bundled_patterns_match_real_release_names() {
        let c = Catalog::bundled();
        let check = |game: &str, ch: &str, tag: &str, asset: &str| {
            let ch = c.game(game).unwrap().module.channel(ch).unwrap();
            assert!(Regex::new(&ch.tag).unwrap().is_match(tag), "{tag}");
            assert!(Regex::new(&ch.asset).unwrap().is_match(asset), "{asset}");
        };
        check("usf4", "stable", "v1.6.1", "sf4-ember-netplay-1.6.1.zip");
        check("usf4", "nightly", "v1.6.1-nightly20261116", "sf4-ember-netplay-1.6.1-nightly20261116.zip");
        check("sfxt", "beta", "v1.0.0-beta.16", "sfxt-ember-1.0.0-beta.16.zip");
        check(
            "umvc3",
            "nightly",
            "v1.0.0-nightly.20261118.1427.3a50ac2",
            "umvc3-ember-1.0.0-nightly.20261118.1427.3a50ac2.zip",
        );
        check("sfv", "stable", "v0.1.0", "sfv-ember-0.1.0.zip");
        check("sfv", "beta", "v0.1.0-beta.10", "sfv-ember-0.1.0-beta.10.zip");
        check("tvc", "nightly", "v0.1.0-beta.1", "TvC_Ember_0.1.0-beta.1_package.zip");
        check("tvc", "nightly", "v0.1.0", "TvC_Ember_0.1.0_package.zip");

        let tvc = c.game("tvc").unwrap();
        let tools = Regex::new(&tvc.disc.as_ref().unwrap().build.tools).unwrap();
        assert!(tools.is_match("TvC_Ember_0.1.0-beta.1_tools.zip"));
        let package = Regex::new(&tvc.module.channels[0].asset).unwrap();
        for other in ["TvC_Ember_0.1.0-beta.1_tools.zip", "SHA256SUMS", "TvC_Ember_0.1.0_package.zip.sha256"] {
            assert!(!package.is_match(other), "{other}");
        }
        assert!(!tools.is_match("TvC_Ember_0.1.0-beta.1_package.zip") && !tools.is_match("SHA256SUMS"));

        let nightly = c.game("usf4").unwrap().module.channel("nightly").unwrap();
        for not_a_build in ["steamdeck", "voice-packs"] {
            assert!(!Regex::new(&nightly.tag).unwrap().is_match(not_a_build));
        }
        let stable = c.game("usf4").unwrap().module.channel("stable").unwrap();
        assert!(!Regex::new(&stable.asset).unwrap().is_match("upgrade-sf4-ember-netplay-1.6.0-to-1.6.1.zip"));
        assert!(!Regex::new(&stable.asset).unwrap().is_match("sf4-ember-netplay-1.6.1.zip.sha256"));
    }

    #[test]
    fn repo_overrides_move_channels_and_skip_bad_entries() {
        let repos = |c: &Catalog, g: &str| -> Vec<String> {
            c.game(g).unwrap().module.channels.iter().map(|ch| ch.repo.clone()).collect()
        };
        let base = Catalog::bundled();

        let mut c = base.clone();
        assert!(c.override_repos("tvc=FRaccie/TvC-Ember-Netplay-Releases").is_empty());
        assert_eq!(repos(&c, "tvc"), ["FRaccie/TvC-Ember-Netplay-Releases"]);
        assert_eq!(repos(&c, "usf4"), repos(&base, "usf4"));

        // A channel alone, several entries, spaces and empty entries.
        let mut c = base.clone();
        assert!(c.override_repos(" usf4/nightly = o/n ; ;sfv=Ember-Netplay-Org/sfv.ember_1;").is_empty());
        let usf4 = c.game("usf4").unwrap();
        assert_eq!(usf4.module.channel("nightly").unwrap().repo, "o/n");
        assert_eq!(
            usf4.module.channel("stable").unwrap(),
            base.game("usf4").unwrap().module.channel("stable").unwrap()
        );
        assert!(repos(&c, "sfv").iter().all(|r| r == "Ember-Netplay-Org/sfv.ember_1"));

        // Every bad entry is left out and named; the good one still applies.
        let mut c = base.clone();
        let skipped = c.override_repos(
            "tvc=a/b/c;tvc=;tvc=../x y;nope=o/r;tvc/stable=o/r;tvc;=o/r;tvc=https://github.com/o/r;sfv=o/r",
        );
        assert_eq!(skipped.len(), 8, "{skipped:?}");
        assert!(skipped[3].contains("no game 'nope'") && skipped[4].contains("no channel 'stable'"), "{skipped:?}");
        assert_eq!(repos(&c, "tvc"), repos(&base, "tvc"));
        assert!(repos(&c, "sfv").iter().all(|r| r == "o/r"));

        // What comes out still passes the catalog's checks.
        assert_eq!(Catalog::parse(&serde_json::to_string(&c).unwrap()).unwrap(), c);
        let mut c = base.clone();
        assert!(c.override_repos("").is_empty());
        assert_eq!(c, base);
    }

    #[test]
    fn room_lists_are_on_the_website_with_ember_links() {
        let c = Catalog::bundled();
        let rooms = |id: &str| c.game(id).unwrap().rooms.clone().map(|r| (r.feed, r.link_scheme));
        let site = |p: &str| format!("{}{p}", crate::rooms::SITE);
        assert_eq!(rooms("usf4"), Some((site("rooms.json"), "ember".into())));
        assert_eq!(rooms("sfxt"), Some((site("rooms-sfxt.json"), "ember-sfxt".into())));
        assert_eq!(rooms("sfv"), Some((site("rooms-sfv.json"), "ember-sfv".into())));
        assert_eq!(rooms("umvc3"), None);
        assert_eq!(rooms("tvc"), None);
        // The scheme the launcher already knows USF4's setup by is the one its rooms open with.
        assert_eq!(c.game("usf4").unwrap().module.existing.link_scheme.as_deref(), Some("ember"));

        // A bad or partial rooms entry drops only that game's rooms; the catalog still reads.
        let kept = |rooms: serde_json::Value| {
            let mut v = serde_json::to_value(&c).unwrap();
            v["games"][0]["rooms"] = rooms;
            let read = Catalog::parse(&v.to_string()).expect("the catalog still reads");
            assert_eq!(read.games.len(), c.games.len());
            assert_eq!(read.games[1].rooms, c.games[1].rooms);
            read.games[0].rooms.clone()
        };
        let entry = |feed: &str, scheme: &str| serde_json::json!({ "feed": feed, "linkScheme": scheme });
        assert!(kept(entry("https://embernetplay.link/rooms.json", "ember")).is_some());
        assert_eq!(kept(entry("https://example.com/rooms.json", "ember")), None);
        assert_eq!(kept(entry("https://embernetplay.link/rooms.json", "https")), None);
        assert_eq!(kept(entry("https://embernetplay.link/rooms.json", "ember\"\" & calc")), None);
        assert_eq!(kept(serde_json::json!({ "feed": "https://embernetplay.link/rooms.json" })), None);
        assert_eq!(kept(serde_json::json!("rooms.json")), None);
        assert_eq!(kept(serde_json::json!(5)), None);
        assert_eq!(kept(serde_json::Value::Null), None);
        // A catalog without room lists (the ones before them) still reads.
        let mut old = c.clone();
        old.games.iter_mut().for_each(|g| g.rooms = None);
        let text = serde_json::to_string(&old).unwrap();
        assert!(!text.contains("\"rooms\""));
        assert_eq!(Catalog::parse(&text).unwrap(), old);
    }

    #[test]
    fn refuses_unsafe_or_newer_catalogs() {
        let base = Catalog::bundled();
        let mut c = base.clone();
        c.games[0].module.folder = "../escape".into();
        assert!(Catalog::parse(&serde_json::to_string(&c).unwrap()).is_err());
        let mut c = base.clone();
        c.games[0].module.launcher = "C:/Windows/x.exe".into();
        assert!(Catalog::parse(&serde_json::to_string(&c).unwrap()).is_err());
        let mut c = base.clone();
        c.games[1].id = "usf4".into();
        assert!(Catalog::parse(&serde_json::to_string(&c).unwrap()).is_err());
        let mut c = base.clone();
        c.games[0].module.logs[0].dir = "{appdata}/../../x".into();
        assert!(Catalog::parse(&serde_json::to_string(&c).unwrap()).is_err());
        let mut c = base.clone();
        c.games[0].module.logs[0].dir = "/etc".into();
        assert!(Catalog::parse(&serde_json::to_string(&c).unwrap()).is_err());
        let mut c = base.clone();
        c.games[0].module.existing.folders = vec!["{localappdata}/../x".into()];
        assert!(Catalog::parse(&serde_json::to_string(&c).unwrap()).is_err());
        let mut c = base.clone();
        c.games[0].module.existing.folders = vec!["C:/Ember".into()];
        assert!(Catalog::parse(&serde_json::to_string(&c).unwrap()).is_err());
        let mut c = base.clone();
        c.games[0].module.existing.uninstall_keys = vec![r"..\\Run".into()];
        assert!(Catalog::parse(&serde_json::to_string(&c).unwrap()).is_err());
        let mut c = base;
        c.schema = SCHEMA + 1;
        assert!(matches!(Catalog::parse(&serde_json::to_string(&c).unwrap()), Err(CatalogError::Schema(_))));
    }
}
