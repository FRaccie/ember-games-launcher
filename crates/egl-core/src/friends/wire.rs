//! What is said to SF4 Ember's helper (`sf4-net.exe`) over its pipe: the frames, the handshake and
//! the only four requests the launcher ever sends (`identity_status`, `bridge_list`,
//! `friends_sync`, `shutdown`). Works on any stream, so it is tested without a helper.
//!
//! The answers can hold the player's Ember ID, friend code and room invitations: nothing here
//! prints or keeps them, and errors carry only a short code.

use super::Refusal;
use serde_json::{json, Value};
use std::io::{self, Read, Write};

const FRAME_VERSION: u16 = 1;
const HEADER: usize = 10;
/// The biggest frame the helper sends: a 512 KiB payload and the header.
const MAX_FRAME: usize = 512 * 1024 + HEADER;
/// The helper's answer to the handshake: its name and IPC version 2.
const HELLO: &[u8] = b"SF4N\x00\x02";
/// Frames of other kinds passed over while one answer is awaited.
const MAX_SKIPPED: usize = 10_000;

/// What the helper reads from its stdin before it opens the pipe.
pub fn bootstrap(pid: u32, nonce: &[u8; 32]) -> Vec<u8> {
    let mut b = b"SF4N".to_vec();
    b.extend(FRAME_VERSION.to_be_bytes());
    b.extend(pid.to_be_bytes());
    b.extend(nonce);
    b
}

pub fn write_frame(w: &mut impl Write, id: u64, payload: &[u8]) -> io::Result<()> {
    let len = HEADER + payload.len();
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "frame too big"));
    }
    let mut f = Vec::with_capacity(4 + len);
    f.extend((len as u32).to_be_bytes());
    f.extend(FRAME_VERSION.to_be_bytes());
    f.extend(id.to_be_bytes());
    f.extend(payload);
    w.write_all(&f)?;
    w.flush()
}

/// The next frame's message id and payload.
pub fn read_frame(r: &mut impl Read) -> io::Result<(u64, Vec<u8>)> {
    let bad = |what| io::Error::new(io::ErrorKind::InvalidData, what);
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if !(HEADER..=MAX_FRAME).contains(&len) {
        return Err(bad("frame size"));
    }
    let mut head = [0u8; HEADER];
    r.read_exact(&mut head)?;
    if head[..2] != FRAME_VERSION.to_be_bytes() {
        return Err(bad("frame version"));
    }
    let id = u64::from_be_bytes(head[2..].try_into().expect("8 bytes"));
    let mut payload = vec![0u8; len - HEADER];
    r.read_exact(&mut payload)?;
    Ok((id, payload))
}

struct Talk<'a, S> {
    s: &'a mut S,
    id: u64,
}

impl<S: Read + Write> Talk<'_, S> {
    fn send(&mut self, payload: &[u8]) -> Result<(), Refusal> {
        self.id += 1;
        write_frame(self.s, self.id, payload).map_err(broken)
    }

    /// One request, and the `tournament` event that answers it; other events are passed over.
    fn ask(&mut self, request: &Value) -> Result<Value, Refusal> {
        let command = json!({ "type": "tournament", "request": request });
        self.send(command.to_string().as_bytes())?;
        for _ in 0..MAX_SKIPPED {
            let (_, payload) = read_frame(self.s).map_err(broken)?;
            let Ok(event) = serde_json::from_slice::<Value>(&payload) else { continue };
            if event["type"] == "tournament" && event["request_id"].as_u64() == Some(self.id) {
                return match event["ok"].as_bool() {
                    Some(true) => Ok(event),
                    _ => Err(Refusal::from_reason(event["reason"].as_str().unwrap_or(""))),
                };
            }
        }
        Err(Refusal::helper("no_answer"))
    }
}

fn broken(e: io::Error) -> Refusal {
    Refusal::helper(if e.kind() == io::ErrorKind::InvalidData { "bad_frame" } else { "pipe_closed" })
}

/// The whole conversation; returns the friends answer's `data`. `clear` is asked directly before
/// the sync: it refuses when Ember started meanwhile, and then the sync is not sent. The helper is
/// told to stop on every way out.
pub fn converse<S: Read + Write>(
    s: &mut S,
    nonce: &[u8; 32],
    bridge: &str,
    sync: &Value,
    clear: impl FnOnce() -> Result<(), Refusal>,
) -> Result<Value, Refusal> {
    let mut t = Talk { s, id: 0 };
    t.send(nonce)?;
    let (_, hello) = read_frame(t.s).map_err(broken)?;
    if hello != HELLO {
        return Err(Refusal::Unsupported);
    }
    let out = friends(&mut t, bridge, sync, clear);
    let _ = t.send(br#"{"type":"shutdown"}"#);
    out
}

fn friends<S: Read + Write>(
    t: &mut Talk<S>,
    bridge: &str,
    sync: &Value,
    clear: impl FnOnce() -> Result<(), Refusal>,
) -> Result<Value, Refusal> {
    let id = t.ask(&json!({ "op": "identity_status" }))?;
    match id["identity"]["state"].as_str() {
        Some("ready") => {}
        Some("disabled") => return Err(Refusal::NoEmberId),
        _ => return Err(Refusal::EmberIdNotReady),
    }
    let trusted = t.ask(&json!({ "op": "bridge_list" }))?;
    let known = trusted["data"]["bridges"]
        .as_array()
        .is_some_and(|l| l.iter().any(|b| b["bridge_id"].as_str() == Some(bridge)));
    if !known {
        return Err(Refusal::NotTrusted);
    }
    clear()?;
    let mut answer = t.ask(sync)?;
    Ok(answer["data"].take())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::VecDeque;

    pub const BRIDGE: &str = "brg_test";

    /// A made-up helper: takes what is written, answers as sf4-net.exe does.
    pub struct Fake {
        pub nonce: Vec<u8>,
        pub hello: Vec<u8>,
        pub identity: &'static str,
        pub bridges: Value,
        /// The answer to the sync: data, or the reason it failed.
        pub friends: Result<Value, &'static str>,
        /// The ops it was asked, "shutdown" included.
        pub asked: Vec<String>,
        pub sync: Option<Value>,
        pub got: Vec<u8>,
        pub out: VecDeque<u8>,
    }

    impl Fake {
        pub fn new(friends: Result<Value, &'static str>) -> Self {
            Fake {
                nonce: vec![7; 32],
                hello: HELLO.to_vec(),
                identity: "ready",
                bridges: json!([{ "bridge_id": "brg_other" }, { "bridge_id": BRIDGE, "builtin": true }]),
                friends,
                asked: Vec::new(),
                sync: None,
                got: Vec::new(),
                out: VecDeque::new(),
            }
        }

        fn reply(&mut self, payload: &[u8]) {
            let mut f = Vec::new();
            write_frame(&mut f, 99, payload).unwrap();
            self.out.extend(f);
        }

        fn take(&mut self, id: u64, payload: &[u8]) {
            if id == 1 {
                assert_eq!(payload, self.nonce);
                let hello = self.hello.clone();
                return self.reply(&hello);
            }
            let v: Value = serde_json::from_slice(payload).unwrap();
            if v["type"] == "shutdown" {
                return self.asked.push("shutdown".into());
            }
            let op = v["request"]["op"].as_str().unwrap().to_string();
            self.asked.push(op.clone());
            // Events that are not the answer, as the real helper sends them between.
            self.reply(br#"{"type":"endpoint_ready"}"#);
            self.reply(b"\x00raw body");
            self.reply(br#"{"type":"tournament","request_id":0,"op":"identity_status","ok":true}"#);
            let mut e = json!({ "type": "tournament", "request_id": id, "op": op, "ok": true });
            match op.as_str() {
                "identity_status" => e["identity"] = json!({ "state": self.identity, "ember_id": "secret-id" }),
                "bridge_list" => e["data"] = json!({ "bridges": self.bridges, "removed": [] }),
                "friends_sync" => {
                    self.sync = Some(v["request"].clone());
                    match &self.friends {
                        Ok(d) => e["data"] = d.clone(),
                        Err(r) => {
                            e["ok"] = false.into();
                            e["reason"] = (*r).into();
                        }
                    }
                }
                other => panic!("the launcher may never ask {other}"),
            }
            self.reply(e.to_string().as_bytes());
        }
    }

    impl Write for Fake {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.got.extend(b);
            while self.got.len() >= 4 {
                let len = 4 + u32::from_be_bytes(self.got[..4].try_into().unwrap()) as usize;
                if self.got.len() < len {
                    break;
                }
                let frame: Vec<u8> = self.got.drain(..len).collect();
                let (id, payload) = read_frame(&mut &frame[..]).unwrap();
                self.take(id, &payload);
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for Fake {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            self.out.read(b)
        }
    }

    pub fn sync() -> Value {
        json!({ "op": "friends_sync", "bridge_id": BRIDGE, "sync": { "presence": { "activity": "offline" } } })
    }

    fn talk(f: &mut Fake) -> Result<Value, Refusal> {
        converse(f, &[7; 32], BRIDGE, &sync(), || Ok(()))
    }

    #[test]
    fn frames_are_the_helpers() {
        let mut f = Vec::new();
        write_frame(&mut f, 2, b"{}").unwrap();
        assert_eq!(f, b"\x00\x00\x00\x0c\x00\x01\x00\x00\x00\x00\x00\x00\x00\x02{}");
        assert_eq!(read_frame(&mut &f[..]).unwrap(), (2, b"{}".to_vec()));
        // Too short, too long, another version, cut off.
        for bad in [
            &b"\x00\x00\x00\x09\x00\x01\x00\x00\x00\x00\x00\x00\x00"[..],
            &b"\x00\x08\x00\x0b"[..],
            &b"\xff\xff\xff\xff"[..],
            &b"\x00\x00\x00\x0a\x00\x02\x00\x00\x00\x00\x00\x00\x00\x02"[..],
            &f[..f.len() - 1],
        ] {
            assert!(read_frame(&mut &bad[..]).is_err());
        }
        let big = vec![b' '; MAX_FRAME - HEADER];
        let mut f = Vec::new();
        write_frame(&mut f, 3, &big).unwrap();
        assert_eq!(read_frame(&mut &f[..]).unwrap().1.len(), 512 * 1024);
        assert!(write_frame(&mut f, 3, &vec![b' '; MAX_FRAME]).is_err());

        let b = bootstrap(0x01020304, &[9; 32]);
        assert_eq!((&b[..10], b.len()), (&b"SF4N\x00\x01\x01\x02\x03\x04"[..], 42));
    }

    #[test]
    fn asks_only_what_it_may_and_stops_the_helper() {
        let mut f = Fake::new(Ok(json!({ "friends": [] })));
        assert_eq!(talk(&mut f), Ok(json!({ "friends": [] })));
        assert_eq!(f.asked, ["identity_status", "bridge_list", "friends_sync", "shutdown"]);
        assert_eq!(f.sync, Some(sync()));
    }

    #[test]
    fn stops_before_the_sync_when_something_is_not_right() {
        let none = || Fake::new(Ok(json!({})));
        let mut f = Fake { hello: b"SF4N\x00\x03".to_vec(), ..none() };
        assert_eq!(talk(&mut f), Err(Refusal::Unsupported));
        assert!(f.asked.is_empty());

        for (state, why) in [
            ("disabled", Refusal::NoEmberId),
            ("locked", Refusal::EmberIdNotReady),
            ("recovery_required", Refusal::EmberIdNotReady),
        ] {
            let mut f = Fake { identity: state, ..none() };
            assert_eq!(talk(&mut f), Err(why));
            assert_eq!(f.asked, ["identity_status", "shutdown"]);
        }

        // Only a whole id counts, and only among the trusted ones.
        let mut f = Fake { bridges: json!([{ "bridge_id": "brg_test2" }, { "origin": BRIDGE }]), ..none() };
        assert_eq!(talk(&mut f), Err(Refusal::NotTrusted));
        assert_eq!(f.asked, ["identity_status", "bridge_list", "shutdown"]);

        // Ember started while the helper was asked: nothing is reported.
        let mut f = none();
        let out = converse(&mut f, &[7; 32], BRIDGE, &sync(), || Err(Refusal::Running("SSFIV.exe".into())));
        assert_eq!(out, Err(Refusal::Running("SSFIV.exe".into())));
        assert_eq!(f.asked, ["identity_status", "bridge_list", "shutdown"]);
        assert!(f.sync.is_none());
    }

    #[test]
    fn passes_on_why_the_sync_failed() {
        for (reason, why) in [
            ("no_discord_account", Refusal::NoDiscord),
            ("friends_off", Refusal::Off),
            ("friends_unavailable", Refusal::Unavailable),
            ("bridge_unreachable", Refusal::Offline),
            ("something_new", Refusal::helper("something_new")),
        ] {
            let mut f = Fake::new(Err(reason));
            assert_eq!(talk(&mut f), Err(why));
            assert_eq!(f.asked.last().unwrap(), "shutdown");
        }
    }
}
