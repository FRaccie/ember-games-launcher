//! Public rooms: the rooms Ember's bridge lists for one game, as the website's rooms page and the
//! Discord rooms channels show them. The list is public (no sign-in) and comes from the URL the
//! catalog names for the game (`rooms.feed`). Room and host names are the players' own words: they
//! are cut to a length and stripped of control characters here, and the page puts them in as text.
//!
//! A room that fails a check is left out; the list still shows the rest. Join and share links are
//! built only from the checked ids and the game's own link scheme from the catalog.

use crate::catalog::Game;
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

/// The website that lists the rooms: feeds must be on it, and share links point to it.
pub const SITE: &str = "https://embernetplay.link/";

/// How long a look at the list may take; it is asked again every few seconds while shown.
const TIMEOUT: Duration = Duration::from_secs(8);
/// A list bigger than this is not read (the real one is a few KB).
const MAX_BYTES: usize = 1 << 20;
const MAX_ROOMS: usize = 500;
/// Seat counts above this are shown as this (the website lists such rooms too).
const MAX_SEATS: u64 = 999;
const NAME_CHARS: usize = 48;
const HOST_CHARS: usize = 32;

/// Where a room's creator plays from, by the code a room carries as `area`, in the order the area
/// filter lists them (the website's rooms.js, from Ember's own list).
pub const AREAS: [(&str, &str); 12] = [
    ("naw", "NA West"),
    ("nac", "NA Central"),
    ("nae", "NA East"),
    ("cam", "Central America & Caribbean"),
    ("sam", "South America"),
    ("euw", "Europe West"),
    ("eue", "Europe East"),
    ("mea", "Middle East & Africa"),
    ("sas", "South Asia"),
    ("eas", "East Asia"),
    ("sea", "South-East Asia"),
    ("oce", "Oceania"),
];

/// The relay a room's creator connects through (`region`): how they connect, never where they are.
const RELAYS: [(&str, &str); 4] = [
    ("use1", "US relay (Ember or n0)"),
    ("usw1", "n0 US West"),
    ("euc1", "Europe relay (Ember or n0)"),
    ("aps1", "n0 Asia"),
];

const ROTATIONS: [&str; 3] = ["Winner stays", "Loser stays", "Both rotate"];
/// Room types as the room model numbers them; a room whose host does not say is Classic.
const TYPES: [&str; 3] = ["Classic", "Arcade", "King of the hill"];

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RoomList {
    pub bridge: String,
    /// When the bridge made the list, on its clock (unix seconds).
    pub listed_at: u64,
    pub rooms: Vec<Room>,
    /// Rooms left out because a value failed its check.
    pub dropped: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Room {
    pub id: String,
    pub name: String,
    pub host: String,
    pub members: u32,
    /// 0: no seat limit (never full).
    pub capacity: u32,
    pub tables_playing: u32,
    /// The area code, when the room gives one Ember knows.
    pub area: Option<String>,
    /// What the card says of where the room is: its area, or else its relay.
    pub place: String,
    /// When the room was opened, on the bridge's clock.
    pub created_at: Option<u64>,
    pub locked: bool,
    pub full: bool,
    /// Not locked and a seat free.
    pub open: bool,
    pub wired_only: bool,
    /// "Classic", "Arcade", "King of the hill".
    pub kind: String,
    /// "First to 2", "Winner stays"... in the order the website shows them.
    pub rules: Vec<String>,
    /// `<scheme>://room/open?bridge=..&room=..`, what the game's Ember opens.
    pub join: String,
    /// The website's page for the room, to paste or send to a friend.
    pub share: String,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum RoomsError {
    #[error("{0} lists no public rooms")]
    NoFeed(String),
    #[error("no connection to embernetplay.link")]
    Offline,
    #[error("embernetplay.link did not answer in time")]
    Slow,
    #[error("the room list answered with error {0}")]
    Http(u16),
    #[error("the room list could not be read: {0}")]
    Bad(String),
}

fn label(table: &[(&'static str, &'static str)], code: &str) -> Option<&'static str> {
    table.iter().find(|(c, _)| *c == code).map(|(_, l)| *l)
}

/// A feed URL the catalog may name: on the website, a plain path.
pub fn feed_ok(url: &str) -> bool {
    url.strip_prefix(SITE).is_some_and(|p| {
        !p.is_empty()
            && p.len() <= 64
            && !p.contains("..")
            && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
    })
}

/// A link scheme the catalog may name for joining: one of Ember's own ("ember", "ember-<game>"), so a
/// join link can never be a web, file or script link.
pub fn scheme_ok(s: &str) -> bool {
    (s == "ember" || s.strip_prefix("ember-").is_some_and(|g| !g.is_empty()))
        && s.len() <= 32
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn bridge_ok(b: &str) -> bool {
    b.strip_prefix("brg_").is_some_and(|r| {
        (1..=64).contains(&r.len()) && r.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    })
}

pub(crate) fn room_id_ok(r: &str) -> bool {
    r.len() == 32 && r.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// The join link for a room of this game, from ids that pass their checks.
pub fn join_link(scheme: &str, bridge: &str, room: &str) -> Option<String> {
    (scheme_ok(scheme) && bridge_ok(bridge) && room_id_ok(room))
        .then(|| format!("{scheme}://room/open?bridge={bridge}&room={room}"))
}

/// The website's page for a room.
pub fn share_link(bridge: &str, room: &str) -> Option<String> {
    (bridge_ok(bridge) && room_id_ok(room)).then(|| format!("{SITE}r#{bridge}/{room}"))
}

/// Invisible characters a name could use to turn the text around it (bidi controls) or to look
/// like another name or like nothing (zero-width and other format characters).
fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00ad}'
            | '\u{061c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
    )
}

/// A player's words: control and invisible characters out, spaces squeezed, at most `max` characters.
pub(crate) fn clean(s: &str, max: usize) -> String {
    let visible: String = s.chars().filter(|c| !invisible(*c)).collect();
    let squeezed = visible.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty());
    let plain = squeezed.collect::<Vec<_>>().join(" ");
    if plain.chars().count() <= max {
        plain
    } else {
        let cut: String = plain.chars().take(max - 1).collect();
        format!("{}…", cut.trim_end())
    }
}

fn small(v: &Value, key: &str, max: u64) -> Option<u32> {
    v.get(key)?.as_u64().filter(|n| *n <= max).map(|n| n as u32)
}

/// A seat count: any whole number, shown as at most `MAX_SEATS`.
fn seats(v: &Value, key: &str) -> Option<u32> {
    v.get(key)?.as_u64().map(|n| n.min(MAX_SEATS) as u32)
}

fn flag(v: &Value, key: &str) -> Option<bool> {
    match v.get(key) {
        None | Some(Value::Null) => Some(false),
        Some(b) => b.as_bool(),
    }
}

/// One room of the list, or None when a value fails its check.
fn room(v: &Value, game: &str, scheme: &str, bridge: &str, listed_at: u64) -> Option<Room> {
    let id = v.get("room_id")?.as_str().filter(|r| room_id_ok(r))?;
    let name = clean(v.get("name")?.as_str()?, NAME_CHARS);
    let host = match v.get("host_name") {
        None | Some(Value::Null) => String::new(),
        Some(h) => clean(h.as_str()?, HOST_CHARS),
    };
    if name.is_empty() {
        return None;
    }
    // Capacity 0 is a room with no seat limit, as the website reads it: never full.
    let capacity = seats(v, "capacity")?;
    let members = seats(v, "members")?;
    let tables_playing = match v.get("tables_playing") {
        None => 0,
        Some(_) => small(v, "tables_playing", 64)?,
    };
    let area = v.get("area").and_then(Value::as_str).filter(|a| label(&AREAS, a).is_some());
    let region = v
        .get("region")
        .and_then(Value::as_str)
        .filter(|r| (1..=8).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_alphanumeric()));
    let place = match (area, region) {
        (Some(a), _) => label(&AREAS, a).unwrap_or_default().to_string(),
        (None, Some(r)) => format!("Relay: {}", label(&RELAYS, r).map_or_else(|| r.to_uppercase(), str::to_string)),
        (None, None) => String::new(),
    };
    // A room opened "after" the list, or before Ember had rooms, has no age worth showing.
    let created_at = v
        .get("created_at")
        .and_then(Value::as_u64)
        .filter(|t| *t > 1_600_000_000 && *t <= listed_at.saturating_add(3600));
    let locked = flag(v, "locked")?;
    let wired_only = flag(v, "wired_only")?;
    let full = capacity > 0 && members >= capacity;
    let kind_code = small(v, "room_type", 255).map_or(0, |k| k as usize);
    let kind_code = if kind_code < TYPES.len() { kind_code } else { 0 };
    let mut rules = Vec::new();
    if let Some(set) = small(v, "set_format", 99) {
        // An Arcade or King of the hill room with no set length plays sets of one game, and nobody
        // rotates: the cabinets pair players.
        let set = if kind_code != 0 { set.max(1) } else { set };
        if set > 0 {
            rules.push(format!("First to {set}"));
            if kind_code == 0 {
                if let Some(r) = small(v, "rotation", 255).and_then(|r| ROTATIONS.get(r as usize)) {
                    rules.push(r.to_string());
                }
            }
        }
    }
    // The bridge writes `game` only for a game other than USF4; a room of another game is not this one's.
    let room_game = v.get("game").and_then(Value::as_str).unwrap_or("usf4");
    if room_game != game {
        return None;
    }
    Some(Room {
        id: id.to_string(),
        name,
        host,
        members,
        capacity,
        tables_playing,
        area: area.map(str::to_string),
        place,
        created_at,
        locked,
        full,
        open: !locked && !full,
        wired_only,
        kind: TYPES[kind_code].to_string(),
        rules,
        join: join_link(scheme, bridge, id)?,
        share: share_link(bridge, id)?,
    })
}

/// Reads the bridge's list for `game` (its id and link scheme from the catalog).
pub fn parse(text: &str, game: &str, scheme: &str) -> Result<RoomList, RoomsError> {
    let body: Value = serde_json::from_str(text).map_err(|e| RoomsError::Bad(e.to_string()))?;
    let bridge = body
        .get("bridge_id")
        .and_then(Value::as_str)
        .filter(|b| bridge_ok(b))
        .ok_or_else(|| RoomsError::Bad("no bridge id".into()))?;
    let list = body.get("rooms").and_then(Value::as_array).ok_or_else(|| RoomsError::Bad("no room list".into()))?;
    let listed_at = body.get("listed_at").and_then(Value::as_u64).unwrap_or(0);
    let mut rooms = Vec::new();
    let mut dropped = 0;
    for v in list.iter().take(MAX_ROOMS) {
        let other_game = v.get("game").and_then(Value::as_str).is_some_and(|g| g != game);
        match room(v, game, scheme, bridge, listed_at) {
            Some(r) if !rooms.iter().any(|x: &Room| x.id == r.id) => rooms.push(r),
            _ if other_game => {}
            _ => dropped += 1,
        }
    }
    dropped += list.len().saturating_sub(MAX_ROOMS);
    Ok(RoomList { bridge: bridge.to_string(), listed_at, rooms, dropped })
}

fn too_big() -> RoomsError {
    RoomsError::Bad("the list is too big".into())
}

/// Whether the answer's status and announced size let its body be read.
fn check_head(status: u16, content_length: Option<u64>) -> Result<(), RoomsError> {
    if !(200..300).contains(&status) {
        return Err(RoomsError::Http(status));
    }
    if content_length.is_some_and(|n| n > MAX_BYTES as u64) {
        return Err(too_big());
    }
    Ok(())
}

/// Adds a piece of the body, refusing as soon as the whole passes `MAX_BYTES`, whatever the
/// answer announced.
fn take_chunk(body: &mut Vec<u8>, chunk: &[u8]) -> Result<(), RoomsError> {
    if body.len() + chunk.len() > MAX_BYTES {
        return Err(too_big());
    }
    body.extend_from_slice(chunk);
    Ok(())
}

/// The answer's text, when its status, size and encoding are right.
fn check_reply(status: u16, content_length: Option<u64>, body: &[u8]) -> Result<&str, RoomsError> {
    check_head(status, content_length)?;
    if body.len() > MAX_BYTES {
        return Err(too_big());
    }
    std::str::from_utf8(body).map_err(|e| RoomsError::Bad(e.to_string()))
}

/// Fetches and reads the game's public rooms.
pub async fn fetch(http: &reqwest::Client, game: &Game) -> Result<RoomList, RoomsError> {
    let feed = game.rooms.as_ref().ok_or_else(|| RoomsError::NoFeed(game.name.clone()))?;
    if !feed_ok(&feed.feed) {
        return Err(RoomsError::NoFeed(game.name.clone()));
    }
    let net = |e: reqwest::Error| {
        if e.is_timeout() {
            RoomsError::Slow
        } else if e.is_connect() {
            RoomsError::Offline
        } else {
            RoomsError::Bad(e.to_string())
        }
    };
    let mut resp = http
        .get(&feed.feed)
        .timeout(TIMEOUT)
        .header(reqwest::header::CACHE_CONTROL, "no-cache")
        .send()
        .await
        .map_err(net)?;
    // A redirect may not take the list off the website.
    if !resp.url().as_str().starts_with(SITE) {
        return Err(RoomsError::Bad("the list moved off embernetplay.link".into()));
    }
    let (status, length) = (resp.status().as_u16(), resp.content_length());
    check_head(status, length)?;
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(net)? {
        take_chunk(&mut body, &chunk)?;
    }
    parse(check_reply(status, length, &body)?, &game.id, &feed.link_scheme)
}

/// Whether Windows has a handler for the scheme, so a join link opens the game's Ember.
#[cfg(windows)]
pub fn scheme_registered(scheme: &str) -> bool {
    use winreg::enums::{HKEY_CLASSES_ROOT, KEY_READ};
    use winreg::RegKey;
    scheme_ok(scheme)
        && RegKey::predef(HKEY_CLASSES_ROOT)
            .open_subkey_with_flags(format!(r"{scheme}\shell\open\command"), KEY_READ)
            .and_then(|k| k.get_value::<String, _>(""))
            .is_ok_and(|c| !c.trim().is_empty())
}

/// Linux: the game's Ember runs inside Proton, and the desktop has no handler for its links.
#[cfg(not(windows))]
pub fn scheme_registered(_: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const USF4: &str = include_str!("../testdata/rooms/rooms.json");
    const SFXT: &str = include_str!("../testdata/rooms/rooms-sfxt.json");
    const SFV: &str = include_str!("../testdata/rooms/rooms-sfv.json");

    #[test]
    fn reads_the_saved_lists() {
        let l = parse(USF4, "usf4", "ember").unwrap();
        assert_eq!(l.bridge, "brg_0dbc0598-2312-4ce3-9df8-e160330565e6");
        assert_eq!(l.listed_at, 1797674034);
        assert_eq!((l.rooms.len(), l.dropped), (6, 0));
        let first = &l.rooms[0];
        assert_eq!(first.name, "NA East casuals");
        assert_eq!(first.host, "Player One");
        assert_eq!((first.members, first.capacity, first.tables_playing), (2, 16, 0));
        assert_eq!((first.area.as_deref(), first.place.as_str()), (Some("nae"), "NA East"));
        assert!(first.open && first.wired_only && !first.locked && !first.full);
        assert_eq!(first.rules, ["First to 2", "Winner stays"]);
        assert_eq!(
            first.join,
            "ember://room/open?bridge=brg_0dbc0598-2312-4ce3-9df8-e160330565e6&room=5a1f0c3e9b7d4a2c8e6f1b3d5c7a9e01"
        );
        assert_eq!(
            first.share,
            "https://embernetplay.link/r#brg_0dbc0598-2312-4ce3-9df8-e160330565e6/5a1f0c3e9b7d4a2c8e6f1b3d5c7a9e01"
        );
        assert_eq!(l.rooms[1].name, "The \"Code of Conduct\" room");
        assert_eq!(l.rooms[3].rules, ["First to 1", "Winner stays"]);
        assert!(!l.rooms[3].wired_only);
        // Arcade, locked, no area: its relay; no set length is one game, and nobody rotates.
        let arcade = &l.rooms[4];
        assert_eq!((arcade.kind.as_str(), arcade.place.as_str()), ("Arcade", "Relay: n0 Asia"));
        assert!(arcade.locked && !arcade.open && arcade.area.is_none());
        assert_eq!(arcade.rules, ["First to 1"]);
        let full = &l.rooms[5];
        assert!(full.full && !full.open);
        assert_eq!(full.rules, ["First to 5", "Both rotate"]);

        let s = parse(SFXT, "sfxt", "ember-sfxt").unwrap();
        assert_eq!(s.rooms.len(), 1);
        assert!(s.rooms[0].join.starts_with("ember-sfxt://room/open?bridge=brg_b34c2464-"));
        assert_eq!(s.rooms[0].capacity, 4);
        // The same list read as another game's has none of its rooms, and drops none.
        let other = parse(SFXT, "usf4", "ember").unwrap();
        assert_eq!((other.rooms.len(), other.dropped), (0, 0));

        let v = parse(SFV, "sfv", "ember-sfv").unwrap();
        assert!(v.rooms.is_empty() && v.dropped == 0);
    }

    #[test]
    fn leaves_out_rooms_that_fail_a_check() {
        let mut body: Value = serde_json::from_str(USF4).unwrap();
        let rooms = body["rooms"].as_array_mut().unwrap();
        let base = rooms[0].clone();
        let bad = |f: &dyn Fn(&mut Value)| {
            let mut r = base.clone();
            f(&mut r);
            r
        };
        let mut extra = vec![
            bad(&|r| r["room_id"] = "../../x".into()),
            bad(&|r| r["room_id"] = "5A1F0C3E9B7D4A2C8E6F1B3D5C7A9E01".into()),
            bad(&|r| r["room_id"] = "5a1f0c3e9b7d4a2c8e6f1b3d5c7a9e0".into()),
            bad(&|r| r["capacity"] = (-1).into()),
            bad(&|r| r["capacity"] = "16".into()),
            bad(&|r| r["members"] = (-1).into()),
            bad(&|r| r["name"] = 5.into()),
            bad(&|r| r["name"] = " \n ".into()),
            bad(&|r| r["locked"] = "no".into()),
            // The same room twice is listed once.
            base.clone(),
        ];
        rooms.append(&mut extra);
        let l = parse(&body.to_string(), "usf4", "ember").unwrap();
        assert_eq!((l.rooms.len(), l.dropped), (6, 10));

        // A long or odd name is cut and cleaned, not dropped.
        let mut body: Value = serde_json::from_str(USF4).unwrap();
        body["rooms"][0]["name"] = format!("a\u{202e}b\tc\n{}", "x".repeat(200)).into();
        body["rooms"][0]["host_name"] = Value::Null;
        body["rooms"][0]["area"] = "mars".into();
        body["rooms"][0]["region"] = "zz9".into();
        let r = parse(&body.to_string(), "usf4", "ember").unwrap().rooms.remove(0);
        assert!(r.name.starts_with("ab c x") && r.name.ends_with('…'), "{}", r.name);
        assert_eq!(r.name.chars().count(), NAME_CHARS);
        assert_eq!((r.host.as_str(), r.area, r.place.as_str()), ("", None, "Relay: ZZ9"));

        // Capacity 0 has no seat limit and is never full; big counts are shown capped, not dropped;
        // a listed_at at the end of the clock does not overflow.
        let mut body: Value = serde_json::from_str(USF4).unwrap();
        body["listed_at"] = u64::MAX.into();
        body["rooms"][0]["capacity"] = 0.into();
        body["rooms"][0]["members"] = 40.into();
        body["rooms"][1]["capacity"] = 100000.into();
        body["rooms"][1]["members"] = 100000.into();
        let l = parse(&body.to_string(), "usf4", "ember").unwrap();
        assert_eq!(l.dropped, 0);
        let (a, b) = (&l.rooms[0], &l.rooms[1]);
        assert_eq!((a.capacity, a.members, a.full, a.open), (0, 40, false, true));
        assert_eq!((b.capacity, b.members, b.full), (999, 999, true));
        assert!(a.created_at.is_some());
    }

    #[test]
    fn invisible_characters_are_taken_out_before_spaces_are_squeezed() {
        assert_eq!(clean("a \u{202e} b", 48), "a b");
        assert_eq!(clean("Pla\u{200b}yer\u{feff} \u{2066}One\u{2069}", 48), "Player One");
        assert_eq!(clean("x\u{061c}\u{200f}\u{2060}\u{00ad}y", 48), "xy");
        // A name made only of invisible characters is no name: the room is left out.
        let mut body: Value = serde_json::from_str(USF4).unwrap();
        body["rooms"][0]["name"] = "\u{200b}\u{200b} \u{feff}".into();
        let l = parse(&body.to_string(), "usf4", "ember").unwrap();
        assert_eq!((l.rooms.len(), l.dropped), (5, 1));
    }

    #[test]
    fn reads_only_a_good_answer() {
        assert_eq!(check_reply(200, Some(2), b"{}"), Ok("{}"));
        assert_eq!(check_reply(204, None, b""), Ok(""));
        assert_eq!(check_reply(404, Some(2), b"{}"), Err(RoomsError::Http(404)));
        assert_eq!(check_reply(503, None, b""), Err(RoomsError::Http(503)));
        assert_eq!(check_reply(301, None, b""), Err(RoomsError::Http(301)));
        assert_eq!(check_reply(200, Some(MAX_BYTES as u64 + 1), b"{}"), Err(too_big()));
        assert_eq!(check_reply(200, None, &vec![b' '; MAX_BYTES + 1]), Err(too_big()));
        assert!(check_reply(200, None, &vec![b' '; MAX_BYTES]).is_ok());
        assert!(matches!(check_reply(200, None, b"\xff\xfe{}"), Err(RoomsError::Bad(_))));
        assert!(matches!(check_reply(200, None, b"caf\xc3"), Err(RoomsError::Bad(_))));

        // An answer with no length, or a wrong one, stops at the cap while it is read.
        let mut body = Vec::new();
        let piece = vec![b'x'; 64 * 1024];
        let mut taken = 0;
        while take_chunk(&mut body, &piece).is_ok() {
            taken += 1;
        }
        assert_eq!((taken, body.len()), (MAX_BYTES / piece.len(), MAX_BYTES));
        assert_eq!(take_chunk(&mut body, b"x"), Err(too_big()));
        assert_eq!(RoomsError::Slow.to_string(), "embernetplay.link did not answer in time");
    }

    #[test]
    fn refuses_a_list_without_a_good_bridge() {
        for text in [
            "",
            "[]",
            r#"{"rooms":[]}"#,
            r#"{"bridge_id":"brg_","rooms":[]}"#,
            r#"{"bridge_id":"brg_x&room=y","rooms":[]}"#,
            r#"{"bridge_id":"other","rooms":[]}"#,
            r#"{"bridge_id":"brg_ok"}"#,
        ] {
            assert!(matches!(parse(text, "usf4", "ember"), Err(RoomsError::Bad(_))), "{text}");
        }
        assert!(parse(r#"{"bridge_id":"brg_ok","rooms":[]}"#, "usf4", "ember").is_ok());
    }

    #[test]
    fn links_only_from_checked_parts() {
        let room = "5a1f0c3e9b7d4a2c8e6f1b3d5c7a9e01";
        assert!(join_link("ember", "brg_a", room).is_some());
        assert_eq!(join_link("javascript", "brg_a", room), None);
        assert_eq!(join_link("ember-", "brg_a", room), None);
        assert_eq!(join_link("Ember", "brg_a", room), None);
        assert_eq!(join_link("ember:", "brg_a", room), None);
        assert_eq!(join_link("ember", "brg_a&x=1", room), None);
        assert_eq!(join_link("ember", "brg_a", "x"), None);
        assert_eq!(share_link("brg_a", room).unwrap(), format!("https://embernetplay.link/r#brg_a/{room}"));

        assert!(feed_ok("https://embernetplay.link/rooms-sfxt.json"));
        assert!(!feed_ok("https://embernetplay.link.evil.example/rooms.json"));
        assert!(!feed_ok("http://embernetplay.link/rooms.json"));
        assert!(!feed_ok("https://embernetplay.link/../x"));
        assert!(!feed_ok("https://embernetplay.link/"));
        assert!(!feed_ok("https://embernetplay.link/a?b=c"));
        assert!(
            scheme_ok("ember-sfxt")
                && scheme_ok("ember")
                && !scheme_ok("embers")
                && !scheme_ok("")
                && !scheme_ok("https")
        );
    }
}
