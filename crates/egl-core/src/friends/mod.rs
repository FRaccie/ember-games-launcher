//! The Friends tab: the player's SF4 Ember friends, read once through Ember's own helper
//! (`sf4-net.exe`) when the player asks for it. SF4 Ember on Windows only.
//!
//! The one request that answers the list (`friends_sync`) also REPORTS the player: where they are,
//! and the name, flag and main fighter their friends see. So:
//! - it always says `offline`, and is never sent while Ember or one of its games runs, as it would
//!   wipe what the game reported (looked at before the helper starts and again right before the sync);
//! - every ask moves the player's "last online": only on the player's own action, one at a time and
//!   at least [`GAP`] apart (`Gate`);
//! - name, flag and main are those in Ember's settings file, or nothing is asked.
//!
//! Nothing here changes the friends list or reads the Ember ID's files, and the page gets only what
//! it shows: no friend code, no invitation, no friend or request ids.

// Only Windows asks; elsewhere the pure parts are there for their tests.
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
mod win;
mod wire;

use crate::catalog::Game;
use crate::rooms::{self, RoomList, RoomsError};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The least time between two asks.
pub const GAP: Duration = Duration::from_secs(30);
/// The most time one ask takes, the helper's start and end included.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The only game whose friends the launcher reads.
pub const GAME: &str = "usf4";
/// While one of these runs (any Ember build's, wherever it is), nothing is asked.
const EMBER_EXES: [&str; 3] = ["ssfiv.exe", "sf4-net.exe", "launcher.exe"];

const FIGHTERS: i64 = 44;
const MAX_NAME_BYTES: usize = 32;
/// More than Ember's own limit (200); the rest is not read.
const MAX_FRIENDS: usize = 500;
const NAME_CHARS: usize = 32;
const ROOM_CHARS: usize = 48;

/// The countries Ember has a flag for (its Countries.hxx, ISO 3166-1). Any other is none.
const COUNTRIES: &str = "AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM US UY UZ VA VC VE VG VI VN VU WF WS YE YT ZA ZM ZW";

fn country(code: &str) -> Option<String> {
    (code.len() == 2 && COUNTRIES.split(' ').any(|c| c == code)).then(|| code.to_string())
}

// ------------------------------------------------------------ why there is no (new) list

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Linux,
    NotInstalled,
    /// The mod is being installed or updated.
    Installing,
    /// The exe that runs.
    Running(String),
    /// The running programs could not be read, so whether Ember runs is not known.
    CannotLook,
    NoName,
    Unsupported,
    NoEmberId,
    EmberIdNotReady,
    NoDiscord,
    Off,
    Unavailable,
    NotTrusted,
    Offline,
    Slow,
    /// Another ask is on its way.
    Asking,
    /// Seconds until the next ask may go.
    Wait(u64),
    /// Anything else: a short code, never an answer's text.
    Helper(String),
}

/// What the page shows of a refusal.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Problem {
    pub code: &'static str,
    pub title: String,
    pub detail: String,
}

impl Refusal {
    /// A refusal known only by its code, kept to the letters codes are made of.
    fn helper(code: &str) -> Self {
        let code: String =
            code.chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_').take(40).collect();
        Refusal::Helper(if code.is_empty() { "unknown".into() } else { code })
    }

    /// The refusal a helper's `reason` stands for.
    fn from_reason(reason: &str) -> Self {
        match reason {
            "no_discord_account" | "discord_required" => Refusal::NoDiscord,
            "friends_off" => Refusal::Off,
            "friends_unavailable" => Refusal::Unavailable,
            "bridge_unreachable" | "service_unavailable" => Refusal::Offline,
            "bridge_not_approved" => Refusal::NotTrusted,
            "identity_unavailable" | "identity_busy" => Refusal::EmberIdNotReady,
            "unsupported" | "unsupported_version" | "unsupported_bridge" | "invalid_request" => Refusal::Unsupported,
            r if r.starts_with("http_5") => Refusal::Offline,
            r => Refusal::helper(r),
        }
    }

    pub fn problem(&self) -> Problem {
        let (code, title, detail): (_, &str, String) = match self {
            Refusal::Linux => (
                "linux",
                "Windows only for now.",
                "On Linux and Steam Deck, see your friends in SF4 Ember under Friends.".into(),
            ),
            Refusal::NotInstalled => (
                "not_installed",
                "SF4 Ember is not installed.",
                "Install it in the Library and start it once; your friends then show here.".into(),
            ),
            Refusal::Installing => {
                ("installing", "SF4 Ember is being installed or updated.", "Press Refresh when that is done.".into())
            }
            Refusal::Running(exe) => (
                "running",
                "Ember is running: see your friends in the game.",
                format!("{exe} is open. Close it and press Refresh to see them here."),
            ),
            Refusal::CannotLook => (
                "cannot_look",
                "The launcher could not check whether Ember is running.",
                "So it did not ask for your friends. Try again in a moment.".into(),
            ),
            Refusal::NoName => (
                "no_name",
                "Start Ember once and set your name first.",
                "Your friends see the name set in Ember, and the launcher could not read one.".into(),
            ),
            Refusal::Unsupported => (
                "unsupported",
                "This Ember version is not supported yet.",
                "Update SF4 Ember and the launcher, or see your friends in the game.".into(),
            ),
            Refusal::NoEmberId => (
                "no_ember_id",
                "You have no Ember ID on this PC yet.",
                "Start Ember, make an Ember ID and connect Discord in its Settings, then come back.".into(),
            ),
            Refusal::EmberIdNotReady => (
                "ember_id_not_ready",
                "Your Ember ID is not ready on this PC.",
                "Start Ember and look at your Ember ID there, then press Refresh.".into(),
            ),
            Refusal::NoDiscord => (
                "no_discord_account",
                "Connect Discord in Ember to have friends.",
                "Your friends list belongs to your Discord account. Start Ember and connect it under Settings, Online, Discord."
                    .into(),
            ),
            Refusal::Off => (
                "friends_off",
                "Friends are turned off.",
                "You turned friends off in Ember. Turn them on again there, under Friends.".into(),
            ),
            Refusal::Unavailable => (
                "friends_unavailable",
                "Ember's service has no friends lists right now.",
                "Try again later.".into(),
            ),
            Refusal::NotTrusted => (
                "not_trusted",
                "Your Ember does not know Ember's online service yet.",
                "Start Ember once and open Online play, then press Refresh.".into(),
            ),
            Refusal::Offline => {
                ("offline", "No connection to Ember's service.", "Check your internet and press Refresh.".into())
            }
            Refusal::Slow => ("slow", "Ember's service did not answer in time.", "Press Refresh to try again.".into()),
            Refusal::Asking => {
                ("asking", "Your friends are already being looked up.", "The list shows here in a moment.".into())
            }
            Refusal::Wait(s) => (
                "wait",
                "Your friends were looked up just now.",
                format!("You can refresh again in {s} second{}.", if *s == 1 { "" } else { "s" }),
            ),
            Refusal::Helper(code) => (
                "failed",
                "Your friends could not be looked up.",
                format!("Press Refresh to try again, or see them in the game. (Code: {code})"),
            ),
        };
        Problem { code, title: title.into(), detail }
    }
}

// ------------------------------------------------------------ one ask at a time, not too often

/// Lets one ask through at a time, and the next only [`GAP`] after the helper was last used.
#[derive(Default, Clone)]
pub struct Gate(Arc<Mutex<GateState>>);

#[derive(Default)]
struct GateState {
    asking: bool,
    used: Option<Instant>,
}

/// The right to ask once; the next may go once it is dropped.
pub struct Turn {
    gate: Gate,
    used: bool,
}

impl Gate {
    pub fn begin(&self) -> Result<Turn, Refusal> {
        self.begin_at(Instant::now())
    }

    fn begin_at(&self, now: Instant) -> Result<Turn, Refusal> {
        let mut g = self.0.lock().unwrap();
        if g.asking {
            return Err(Refusal::Asking);
        }
        if let Some(left) = g.used.and_then(|t| (t + GAP).checked_duration_since(now)).filter(|d| !d.is_zero()) {
            return Err(Refusal::Wait(left.as_secs_f64().ceil() as u64));
        }
        g.asking = true;
        Ok(Turn { gate: self.clone(), used: false })
    }
}

impl Turn {
    /// The helper is about to start: from here the gap counts, whatever comes of it.
    pub fn used(&mut self) {
        self.used = true;
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut g = self.gate.0.lock().unwrap();
        g.asking = false;
        if self.used {
            g.used = Some(Instant::now());
        }
    }
}

// ------------------------------------------------------------ what the sync says of the player

/// The player as Ember's settings have them, and as their friends see them.
#[derive(Debug, Clone, PartialEq)]
pub struct Own {
    pub name: String,
    pub country: Option<String>,
    pub main: i64,
}

/// Reads them from the text of Ember's settings.json, with the game's own rules (PlayerPreferences,
/// CountryPreference, ListingName): a saved country is "hidden" (none), a code Ember knows, or
/// Windows' region for "auto" and everything else; a main that is not a fighter's number is the
/// first. Without a usable name there is nothing to send.
pub fn own(settings: &str, windows_country: impl FnOnce() -> Option<String>) -> Result<Own, Refusal> {
    let doc = crate::embercfg::parse(settings.trim_start_matches('\u{feff}')).map_err(|_| Refusal::NoName)?;
    // The order the game reads its sections in, the last one winning.
    let saved = |key: &str| ["profile", "netplay", "legacyLauncher"].iter().find_map(|s| doc[*s].get(key));
    let name = saved("displayName").and_then(Value::as_str).map(str::trim).unwrap_or_default();
    if name.is_empty() || name.len() > MAX_NAME_BYTES || name.chars().any(char::is_control) {
        return Err(Refusal::NoName);
    }
    let country = match saved("country").and_then(Value::as_str) {
        Some("hidden") => None,
        Some(code) if country(code).is_some() => country(code),
        _ => windows_country().and_then(|c| country(&c.to_ascii_uppercase())),
    };
    let main = saved("mainFighter").and_then(Value::as_i64).filter(|m| (0..FIGHTERS).contains(m)).unwrap_or(0);
    Ok(Own { name: name.to_string(), country, main })
}

/// The one request that answers the list. The player is always reported `offline`.
pub fn sync_request(bridge: &str, build_id: &str, own: &Own) -> Value {
    let mut listing = json!({ "name": own.name });
    if let Some(c) = &own.country {
        listing["country"] = c.as_str().into();
    }
    json!({
        "op": "friends_sync",
        "bridge_id": bridge,
        "sync": {
            "build_id": build_id,
            "game": GAME,
            "listing": listing,
            "main": own.main,
            "presence": { "activity": "offline" },
        },
    })
}

// ------------------------------------------------------------ what the page shows

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Group {
    Room,
    Online,
    Offline,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Friend {
    pub name: String,
    /// A two-letter code Ember has a flag for.
    pub country: Option<String>,
    pub group: Group,
    /// What they do, in plain words; empty for an offline friend.
    pub doing: String,
    /// Why there is no Join, or what to do instead ("Full", "Open Ember to join").
    pub hint: String,
    /// The public room Join opens: in the rooms list, with a seat free and not locked.
    pub join: Option<String>,
    /// Offline: how long ago they were last online when the list came, in seconds.
    pub seen_ago: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FriendList {
    /// When the list came (unix seconds, this PC's clock).
    pub got_at: u64,
    /// In a room, online, offline; by name, the offline ones by when they were last there.
    pub friends: Vec<Friend>,
    /// Friends left out because they could not be read.
    pub dropped: usize,
    /// Friend requests waiting for an answer in the game.
    pub requests: usize,
}

/// A game's short title, as Ember names it; none for one this launcher does not know.
fn title(game: &str) -> Option<&'static str> {
    match game {
        "usf4" => Some("USF4"),
        "sfv" => Some("SFV"),
        "sfxt" => Some("SFxT"),
        "umvc3" => Some("UMvC3"),
        _ => None,
    }
}

/// One friend, or None when there is no name or presence to show. Unknown values of a known field
/// read as the plain one, as Ember reads them.
fn friend(v: &Value, feed: &RoomList, now: u64) -> Option<Friend> {
    let name = rooms::clean(v.get("name")?.as_str()?, NAME_CHARS);
    let at = v.get("presence")?.as_object()?;
    if name.is_empty() {
        return None;
    }
    let text = |k: &str| at.get(k).and_then(Value::as_str);
    let mut f = Friend {
        name,
        country: v.get("country").and_then(Value::as_str).and_then(country),
        group: Group::Online,
        doing: String::new(),
        hint: String::new(),
        join: None,
        seen_ago: None,
    };
    let other = text("game").filter(|g| *g != GAME);
    let playing = other.map(|g| format!("Playing {}", title(g).unwrap_or("another game")));
    match text("state") {
        Some("offline") => {
            f.group = Group::Offline;
            f.seen_ago = at.get("seen_at").and_then(Value::as_u64).filter(|t| *t > 0).map(|t| now.saturating_sub(t));
        }
        Some("room") => {
            f.group = Group::Room;
            match playing {
                Some(p) => f.doing = p,
                None => in_room(&mut f, at, feed),
            }
        }
        _ => {
            f.doing = playing.unwrap_or_else(|| {
                if text("activity") == Some("offline_play") { "Playing offline" } else { "In the menus" }.into()
            });
        }
    }
    Some(f)
}

/// What a friend does in an SF4 room, and whether Join can open it. The answer's own `joinable` is
/// not used: the service forgets who asked (and their build) when they report `offline`, so it is
/// always false here. The public rooms list says what is open.
fn in_room(f: &mut Friend, at: &serde_json::Map<String, Value>, feed: &RoomList) {
    let private = at.get("private").and_then(Value::as_bool).unwrap_or(false);
    let room = at.get(if private { "private_room" } else { "room" }).filter(|r| r.is_object());
    let field = |k: &str| room.and_then(|r| r.get(k));
    let name = rooms::clean(field("name").and_then(Value::as_str).unwrap_or_default(), ROOM_CHARS);
    let place = match (private, name.is_empty()) {
        (true, true) => "a private room".to_string(),
        (true, false) => format!("a private room, {name}"),
        (false, true) => "a room".to_string(),
        (false, false) => name,
    };
    let table = at.get("table").and_then(Value::as_u64).filter(|t| *t < 8).map(|t| t + 1);
    f.doing = match (at.get("status").and_then(Value::as_str), table) {
        (Some("fighting"), Some(t)) => format!("Fighting at table {t} in {place}"),
        (Some("fighting"), None) => format!("Fighting in {place}"),
        (Some("watching"), Some(t)) => format!("Watching table {t} in {place}"),
        (Some("watching"), None) => format!("Watching in {place}"),
        (Some("training"), _) => format!("Training in {place}"),
        _ => format!("In {place}"),
    };
    if private {
        let seats = |k: &str| field(k).and_then(Value::as_u64);
        // Only a room its host offers to friends has facts, and only that one can be joined in Ember.
        if let (Some(members), Some(capacity)) = (seats("members"), seats("capacity")) {
            f.hint = if members < capacity { "Open Ember to join" } else { "Full" }.into();
        }
        return;
    }
    let listed = field("room_id").and_then(Value::as_str).and_then(|id| feed.rooms.iter().find(|r| r.id == id));
    match listed {
        Some(r) if r.locked => f.hint = "Locked".into(),
        Some(r) if r.full => f.hint = "Full".into(),
        Some(r) => f.join = Some(r.id.clone()),
        None => {}
    }
}

/// The page's list from a friends answer. `feed` is the public rooms list of the same moment: its
/// clock is the service's, which "last online" is on.
pub fn page(data: &Value, feed: &RoomList, got_at: u64) -> Result<FriendList, Refusal> {
    let all = data.get("friends").and_then(Value::as_array).ok_or_else(|| Refusal::helper("bad_answer"))?;
    let now = if feed.listed_at > 0 { feed.listed_at } else { got_at };
    let mut friends: Vec<Friend> = all.iter().take(MAX_FRIENDS).filter_map(|v| friend(v, feed, now)).collect();
    let dropped = all.len() - friends.len();
    friends.sort_by_cached_key(|f| {
        let seen = if f.group == Group::Offline { f.seen_ago.unwrap_or(u64::MAX) } else { 0 };
        (f.group, seen, f.name.to_lowercase())
    });
    let requests = data.get("incoming").and_then(Value::as_array).map_or(0, Vec::len);
    Ok(FriendList { got_at, friends, dropped, requests })
}

// ------------------------------------------------------------ the ask

/// What an ask needs from the launcher.
pub struct Place {
    /// The folder of the installed mod.
    pub dir: Option<PathBuf>,
    /// Ember's settings.json.
    pub settings: Option<PathBuf>,
    /// More exes (lower case) that may not run: the games Ember plays and their launchers.
    pub exes: Vec<String>,
}

/// Which of the exes that may not run does, leaving out the helper the launcher started itself.
fn clear(running: Option<Vec<(u32, String)>>, exes: &[String], own: Option<u32>) -> Result<(), Refusal> {
    let running = running.filter(|r| !r.is_empty()).ok_or(Refusal::CannotLook)?;
    let hit = running
        .into_iter()
        .find(|(pid, n)| Some(*pid) != own && (EMBER_EXES.contains(&n.as_str()) || exes.iter().any(|e| e == n)));
    hit.map_or(Ok(()), |(_, n)| Err(Refusal::Running(n)))
}

fn feed_refusal(e: RoomsError) -> Refusal {
    match e {
        RoomsError::Slow => Refusal::Slow,
        RoomsError::Offline | RoomsError::Http(_) => Refusal::Offline,
        RoomsError::NoFeed(_) => Refusal::Unavailable,
        RoomsError::Bad(_) => Refusal::helper("bad_rooms_list"),
    }
}

/// Asks once. Also returns the public rooms list it was read with, which Join is checked against.
#[cfg(windows)]
pub async fn ask(
    http: &reqwest::Client,
    game: &Game,
    place: Place,
    mut turn: Turn,
) -> Result<(FriendList, RoomList), Refusal> {
    let deadline = Instant::now() + TIMEOUT;
    let dir = place.dir.ok_or(Refusal::NotInstalled)?;
    let (helper, sidecar) = (dir.join("sf4-net.exe"), dir.join("Sidecar.dll"));
    if !helper.is_file() || !sidecar.is_file() {
        return Err(Refusal::Unsupported);
    }
    clear(win::processes(), &place.exes, None)?;
    let text = place.settings.and_then(|p| std::fs::read_to_string(p).ok()).ok_or(Refusal::NoName)?;
    let own = own(&text, win::country)?;
    let feed = rooms::fetch(http, game).await.map_err(feed_refusal)?;
    let exes = place.exes;
    // The turn goes along, so it ends only when the helper is gone.
    tokio::task::spawn_blocking(move || {
        // The game's build id is the SHA-256 of its own Sidecar.dll (sf4e.cxx, GetHash).
        let build = crate::install::sha256_file(&sidecar).map_err(|_| Refusal::Unsupported)?;
        let sync = sync_request(&feed.bridge, &build, &own);
        clear(win::processes(), &exes, None)?;
        turn.used();
        let command = |pipe: &str| {
            let mut c = std::process::Command::new(&helper);
            c.args(["--pipe", pipe]).current_dir(&dir);
            c
        };
        let still_clear = |pid| clear(win::processes(), &exes, Some(pid));
        let data = win::ask(command, &feed.bridge, &sync, deadline, still_clear)?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Ok((page(&data, &feed, now)?, feed))
    })
    .await
    .map_err(|_| Refusal::helper("stopped"))?
}

#[cfg(not(windows))]
pub async fn ask(_: &reqwest::Client, _: &Game, _: Place, _: Turn) -> Result<(FriendList, RoomList), Refusal> {
    Err(Refusal::Linux)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: &str = "0f0123456789abcdef0123456789abcd";
    const LOCKED: &str = "1f0123456789abcdef0123456789abcd";
    const FULL: &str = "2f0123456789abcdef0123456789abcd";
    const GONE: &str = "3f0123456789abcdef0123456789abcd";

    fn feed() -> RoomList {
        let room = |id: &str, members: u32, locked: bool| json!({ "room_id": id, "name": "Room", "members": members, "capacity": 8, "locked": locked });
        let body = json!({ "bridge_id": "brg_a", "listed_at": 1_800_000_000u64,
            "rooms": [room(OPEN, 2, false), room(LOCKED, 2, true), room(FULL, 8, false)] });
        rooms::parse(&body.to_string(), GAME, "ember").unwrap()
    }

    fn one(presence: Value) -> Friend {
        let v = json!({ "id": "fr_1", "name": "Player 3", "country": "FR", "presence": presence });
        friend(&v, &feed(), 1_800_000_000).unwrap()
    }

    fn public(id: &str) -> Value {
        json!({ "state": "room", "status": "idle", "game": "usf4",
            "room": { "room_id": id, "name": "Casuals", "members": 2, "capacity": 8, "joinable": false } })
    }

    #[test]
    fn says_what_a_friend_does() {
        let f = one(public(OPEN));
        assert_eq!((f.group, f.doing.as_str(), f.hint.as_str()), (Group::Room, "In Casuals", ""));
        // `joinable` is false for everyone here; the rooms list decides.
        assert_eq!(f.join.as_deref(), Some(OPEN));
        let mut p = public(OPEN);
        p["status"] = "fighting".into();
        p["table"] = 1.into();
        assert_eq!(one(p.clone()).doing, "Fighting at table 2 in Casuals");
        p["status"] = "watching".into();
        assert_eq!(one(p.clone()).doing, "Watching table 2 in Casuals");
        p["status"] = "training".into();
        assert_eq!(one(p).doing, "Training in Casuals");

        assert_eq!((one(public(LOCKED)).join, one(public(LOCKED)).hint.as_str()), (None, "Locked"));
        assert_eq!((one(public(FULL)).join, one(public(FULL)).hint.as_str()), (None, "Full"));
        assert_eq!((one(public(GONE)).join, one(public(GONE)).hint.as_str()), (None, ""));
        // A room that closed meanwhile.
        assert_eq!(one(json!({ "state": "room", "status": "idle" })).doing, "In a room");

        let offered = |members: u8| {
            one(json!({ "state": "room", "status": "idle", "private": true, "game": "usf4",
                "private_room": { "name": "Den", "members": members, "capacity": 8, "joinable": false } }))
        };
        let f = offered(2);
        assert_eq!((f.doing.as_str(), f.hint.as_str(), f.join), ("In a private room, Den", "Open Ember to join", None));
        assert_eq!(offered(8).hint, "Full");
        let f = one(json!({ "state": "room", "status": "queued", "private": true }));
        assert_eq!((f.doing.as_str(), f.hint.as_str()), ("In a private room", ""));

        // Another game: never a Join, even if the answer named a room.
        let mut p = public(OPEN);
        p["game"] = "sfv".into();
        let f = one(p);
        assert_eq!((f.group, f.doing.as_str(), f.join), (Group::Room, "Playing SFV", None));
        let f = one(json!({ "state": "online", "activity": "menus", "game": "newgame" }));
        assert_eq!((f.group, f.doing.as_str()), (Group::Online, "Playing another game"));
        assert_eq!(
            one(json!({ "state": "online", "activity": "offline_play", "game": "usf4" })).doing,
            "Playing offline"
        );
        // States and activities of a later Ember read as plain online.
        assert_eq!(one(json!({ "state": "online", "activity": "dancing" })).doing, "In the menus");
        assert_eq!(one(json!({ "state": "away" })).group, Group::Online);

        let f = one(json!({ "state": "offline", "seen_at": 1_800_000_000u64 - 3 * 3600 }));
        assert_eq!((f.group, f.seen_ago, f.doing.as_str()), (Group::Offline, Some(3 * 3600), ""));
        assert_eq!(one(json!({ "state": "offline" })).seen_ago, None);
        assert_eq!(one(json!({ "state": "offline", "seen_at": 1_900_000_000u64 })).seen_ago, Some(0));
    }

    #[test]
    fn reads_the_list_and_leaves_secrets_and_bad_friends_out() {
        let secret = format!("emd1:{}", "S".repeat(122));
        let f = |name: Value, presence: Value| json!({ "id": "fr_hidden", "name": name, "since": 1, "presence": presence, "later": [1] });
        let data = json!({
            "code": "4F2A-91CX", "something_new": { "a": 1 },
            "friends": [
                f("zed".into(), json!({ "state": "offline", "seen_at": 1_799_990_000u64 })),
                f("Away".into(), json!({ "state": "offline" })),
                f("Player 7".into(), json!({ "state": "offline", "seen_at": 1_799_999_000u64 })),
                f("beta".into(), json!({ "state": "online", "activity": "menus" })),
                f("Alpha".into(), json!({ "state": "online", "activity": "menus" })),
                f("In\u{202e}side\n x".into(), public(OPEN)),
                f(5.into(), json!({ "state": "online" })),
                f("\u{200b}".into(), json!({ "state": "online" })),
                f("No presence".into(), Value::Null),
                "what",
            ],
            "incoming": [{ "id": "rq_hidden", "name": "Player 9" }, { "id": "rq_2", "name": "Player 8" }],
            "outgoing": [], "blocked": [{ "id": "bl_hidden", "name": "Blocked one" }],
            "invites": [{ "id": "iv_hidden", "friend": "fr_hidden", "room": { "secret": secret } }],
            "joining": { "friend": "fr_hidden", "secret": secret },
        });
        let l = page(&data, &feed(), 1_800_000_100).unwrap();
        let names: Vec<_> = l.friends.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Inside x", "Alpha", "beta", "Player 7", "zed", "Away"]);
        assert_eq!((l.dropped, l.requests, l.got_at), (4, 2, 1_800_000_100));
        let sent = serde_json::to_string(&l).unwrap();
        for hidden in ["4F2A", "emd1", "fr_", "rq_", "iv_", "bl_", "Blocked", "Player 9"] {
            assert!(!sent.contains(hidden), "{hidden} reached the page");
        }
        assert!(page(&json!({}), &feed(), 0).is_err());
        assert_eq!(page(&json!({ "friends": [] }), &feed(), 5).unwrap().friends, []);
    }

    fn settings(profile: Value, netplay: Value) -> String {
        json!({ "schemaVersion": 1, "profile": profile, "netplay": netplay, "overlay": {}, "legacyLauncher": {} })
            .to_string()
    }

    #[test]
    fn sends_what_the_game_would() {
        let windows = || Some("be".to_string());
        let own_of = |p: Value, n: Value| own(&settings(p, n), windows).unwrap();
        let me = own_of(json!({ "displayName": " Player 1 ", "mainFighter": 5 }), json!({ "country": "GB" }));
        assert_eq!(me, Own { name: "Player 1".into(), country: Some("GB".into()), main: 5 });
        let country = |c: Value| own_of(json!({ "displayName": "P" }), json!({ "country": c })).country;
        assert_eq!(country("auto".into()).as_deref(), Some("BE"));
        assert_eq!(country("hidden".into()), None);
        // Not a country of Ember's table, or not text: Automatic, as the game reads it.
        for odd in [json!("XX"), json!("gb"), json!("none"), json!(5), Value::Null] {
            assert_eq!(country(odd).as_deref(), Some("BE"));
        }
        let region = |c: Option<&str>| {
            own(&settings(json!({ "displayName": "P" }), json!({})), || c.map(str::to_string)).unwrap().country
        };
        assert_eq!((region(None), region(Some("XK")), region(Some("150"))), (None, None, None));
        for odd in [json!(44), json!(-1), json!(2.5), json!("5")] {
            assert_eq!(own_of(json!({ "displayName": "P", "mainFighter": odd }), json!({})).main, 0);
        }

        assert_eq!(
            sync_request("brg_a", "b1", &me),
            json!({ "op": "friends_sync", "bridge_id": "brg_a", "sync": { "build_id": "b1", "game": "usf4",
                "listing": { "name": "Player 1", "country": "GB" }, "main": 5, "presence": { "activity": "offline" } } })
        );
        let hidden = Own { country: None, ..me };
        assert_eq!(sync_request("brg_a", "b1", &hidden)["sync"]["listing"], json!({ "name": "Player 1" }));
    }

    #[test]
    fn asks_nothing_without_a_name() {
        let long = "x".repeat(33);
        for p in [
            json!({}),
            json!({ "displayName": " " }),
            json!({ "displayName": 5 }),
            json!({ "displayName": "a\nb" }),
            json!({ "displayName": long }),
        ] {
            assert_eq!(own(&settings(p, json!({})), || None), Err(Refusal::NoName));
        }
        for text in ["", "{", "[]", "{}", r#"{"schemaVersion":2,"profile":{"displayName":"P"}}"#] {
            assert_eq!(own(text, || None), Err(Refusal::NoName));
        }
    }

    #[test]
    fn one_ask_at_a_time_and_half_a_minute_apart() {
        let gate = Gate::default();
        let turn = gate.begin().unwrap();
        assert_eq!(gate.begin().err(), Some(Refusal::Asking));
        // Refused before the helper started: nothing was asked, so the next may go at once.
        drop(turn);
        let mut turn = gate.begin().unwrap();
        turn.used();
        drop(turn);
        let now = Instant::now();
        assert!(matches!(gate.begin_at(now), Err(Refusal::Wait(s)) if (29..=30).contains(&s)));
        assert!(
            matches!(gate.begin_at(now + GAP - Duration::from_secs(5)), Err(Refusal::Wait(s)) if (1..=5).contains(&s))
        );
        assert!(gate.begin_at(now + GAP).is_ok());
    }

    #[test]
    fn never_while_ember_runs() {
        let list = |l: &[(u32, &str)]| Some(l.iter().map(|(p, n)| (*p, n.to_string())).collect::<Vec<_>>());
        let sfv = ["streetfighterv.exe".to_string()];
        assert_eq!(clear(list(&[(4, "explorer.exe"), (5, "ember-games-launcher.exe")]), &sfv, None), Ok(()));
        for exe in ["ssfiv.exe", "sf4-net.exe", "launcher.exe", "streetfighterv.exe"] {
            assert_eq!(clear(list(&[(4, "a.exe"), (9, exe)]), &sfv, Some(8)), Err(Refusal::Running(exe.into())));
        }
        // The launcher's own helper does not count; a second one does.
        assert_eq!(clear(list(&[(8, "sf4-net.exe")]), &[], Some(8)), Ok(()));
        assert!(clear(list(&[(8, "sf4-net.exe"), (9, "sf4-net.exe")]), &[], Some(8)).is_err());
        // Not knowing is not clear.
        assert_eq!(clear(None, &[], None), Err(Refusal::CannotLook));
        assert_eq!(clear(list(&[]), &[], None), Err(Refusal::CannotLook));
    }

    #[test]
    fn refusals_have_words_and_no_foreign_text() {
        assert_eq!(
            Refusal::Running("ssfiv.exe".into()).problem().title,
            "Ember is running: see your friends in the game."
        );
        assert_eq!(Refusal::NoName.problem().title, "Start Ember once and set your name first.");
        assert_eq!(Refusal::Unsupported.problem().title, "This Ember version is not supported yet.");
        assert_eq!(Refusal::Linux.problem().title, "Windows only for now.");
        assert!(Refusal::Wait(1).problem().detail.ends_with("1 second."));
        assert_eq!(Refusal::from_reason("http_503"), Refusal::Offline);
        assert_eq!(Refusal::from_reason("C:\\Users\\Bob <b>"), Refusal::Helper("sersobb".into()));
        assert_eq!(Refusal::from_reason(""), Refusal::Helper("unknown".into()));
        assert_eq!(COUNTRIES.split(' ').count(), 249);
    }
}
