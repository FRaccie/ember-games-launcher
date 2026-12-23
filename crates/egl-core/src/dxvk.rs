//! SF4 Ember's Vulkan (DXVK) settings: the `netplay.dxvk` object of its settings.json, and the player's own
//! dxvk.conf lines in dxvk.user.conf beside it. The format is SF4 Ember's docs/design/DXVK_SETTINGS.md; values
//! outside it load there as the default, so here they are shown as the default and never written. Ember's own
//! dxvk/dxvk.conf is made again at each start and is never touched.

use crate::embercfg;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// The object's `version` this reads and writes.
const VERSION: i64 = 1;
/// Ember reads this much of dxvk.user.conf.
const EXTRA_MAX: usize = 64 * 1024;

const NO_VSYNC: &str = "VSync On adds input lag and keeps Ember from holding both players' frames in step, so Ember \
                        does not keep it. For no tearing lines, use Tear-free.";
const NO_LOW_CAP: &str = "Ember does not keep limits under 120 fps: they would upset its timing.";
const NEEDS_SLEEP: &str = "Only used with Latency sleep On.";

#[derive(Clone, Copy)]
enum Kind {
    Bool,
    /// One of these words.
    Word(&'static [&'static str]),
    /// min to max, or `unset`.
    Int {
        unset: i64,
        min: i64,
        max: i64,
    },
    Gpu,
}

struct Spec {
    key: &'static str,
    group: &'static str,
    label: &'static str,
    help: &'static str,
    default: fn() -> Value,
    kind: Kind,
}

const TRISTATE: Kind = Kind::Word(&["auto", "true", "false"]);

/// Every key of the object but `version`, in the panel's order; `enabled` is the switch above the groups.
fn specs() -> Vec<Spec> {
    let s = |key, group, label, default, kind, help| Spec { key, group, label, help, default, kind };
    vec![
        s("enabled", "", "Use DXVK (Vulkan)", || json!(false), Kind::Bool, "Another way to draw the same game. It can run smoother on some PCs. It changes only the picture on this PC, never the match."),
        s("deviceFilter", "GPU", "GPU", || json!(""), Kind::Gpu, "The graphics chip that draws the game. Leave on Automatic unless the game runs on the weaker one."),
        s("hideIntegratedGraphics", "GPU", "Hide integrated GPU", || json!(false), Kind::Bool, "Makes the game use your graphics card, not the weaker chip built into some processors. Turn on if the game runs slowly on a laptop."),
        s("enableDescriptorBuffer", "GPU", "Descriptor buffer", || json!("auto"), TRISTATE, "Leave on Automatic unless the game shows broken graphics or crashes with Vulkan on."),
        s("enableDescriptorHeap", "GPU", "Descriptor heap", || json!("auto"), TRISTATE, "Automatic keeps it off, because on RTX 50 and AMD cards it can freeze the game. Turn on only if a guide for your card says so."),
        s("enableGraphicsPipelineLibrary", "GPU", "Graphics Pipeline Library", || json!("auto"), TRISTATE, "Prepares graphics in small pieces, so an effect seen for the first time does not stutter. Leave on Automatic."),
        s("presentInterval", "Frame pacing", "VSync", || json!(-1), Kind::Int { unset: -1, min: 0, max: 0 }, "Game follows the game's own VSync, which Ember keeps off."),
        s("maxFrameRate", "Frame pacing", "Max frame rate", || json!(0), Kind::Int { unset: 0, min: 120, max: 1000 }, "The game always plays at 60 frames a second, so a limit changes nothing in a match. Leave off."),
        s("maxFrameLatency", "Frame pacing", "Max frame latency", || json!(0), Kind::Int { unset: 0, min: 1, max: 16 }, "How many frames your graphics card may prepare ahead. 1 gives the least input lag; raise it only if the picture stutters on a slow PC."),
        s("tearFree", "Frame pacing", "Tear-free", || json!("auto"), TRISTATE, "Removes tearing lines without adding input lag, if your graphics driver allows it. Off allows tearing."),
        s("allowFse", "Frame pacing", "Exclusive fullscreen (FSE)", || json!(false), Kind::Bool, "Some screens need it for G-Sync, FreeSync or HDR. Alt+Tab can stop working."),
        s("forceRefreshRate", "Frame pacing", "Force refresh rate", || json!(0), Kind::Int { unset: 0, min: 60, max: 1000 }, "The screen's refresh rate in fullscreen. The game still plays at 60 frames a second. Leave off unless your screen runs at the wrong rate."),
        s("latencySleep", "Frame pacing", "Latency sleep", || json!("auto"), TRISTATE, "With this DXVK version it does nothing in SF4, because the game paces its own frames. Leave on Automatic."),
        s("latencyTolerance", "Frame pacing", "Latency tolerance", || json!(1000), Kind::Int { unset: 0, min: 0, max: 20_000 }, "How strictly Latency sleep times each frame. Leave at 1 ms."),
        s("samplerAnisotropy", "Image", "Anisotropic filtering", || json!(-1), Kind::Int { unset: -1, min: 0, max: 16 }, "Keeps floors and walls seen at an angle sharp. Turn up if the stage looks blurry; some effects may look softer."),
        s("floatEmulation", "Image", "Float emulation", || json!("auto"), Kind::Word(&["auto", "true", "false", "strict"]), "Copies how Direct3D 9 graphics did their maths. Leave on Automatic unless something looks wrong with Vulkan on."),
        s("hud", "Performance HUD", "Performance HUD", || json!("off"), Kind::Word(&["off", "fps", "full"]), "A small overlay in the corner. FPS shows the frame rate, Full shows everything DXVK measures."),
        s("shaderCache", "Shader cache", "Shader cache", || json!(true), Kind::Bool, "Saves prepared graphics on disk, so effects do not stutter again the next time you play. Leave on."),
    ]
}

/// Whether the Ember build in `mod_dir` carries DXVK (inside its Sidecar.dll). Its build receipt says so:
/// `dxvk: {tag, sha256}`; null, or no such field, in a build without. Not the version or channel: any build can lack it.
pub fn carried(mod_dir: &Path) -> bool {
    std::fs::read_to_string(mod_dir.join("build-provenance.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
        .is_some_and(|v| v["dxvk"]["tag"].as_str().is_some_and(|t| !t.is_empty()))
}

/// Whether Ember keeps the value; the reason when it does not.
fn valid(s: &Spec, v: &Value) -> Result<(), String> {
    let bad = || format!("{} cannot be {v}", s.label);
    let ok = match s.kind {
        Kind::Bool => v.is_boolean(),
        Kind::Word(words) => v.as_str().is_some_and(|w| words.contains(&w)),
        Kind::Int { unset, min, max } => {
            let n = v.as_i64().ok_or_else(bad)?;
            match s.key {
                "presentInterval" if n > max => return Err(NO_VSYNC.into()),
                "maxFrameRate" if n != unset && n < min => return Err(NO_LOW_CAP.into()),
                _ => n == unset || (min..=max).contains(&n),
            }
        }
        Kind::Gpu => {
            let t = v.as_str().ok_or_else(bad)?;
            t.len() <= 255 && !t.bytes().any(|b| b < 32 || b == b'"' || b == 127)
        }
    };
    ok.then_some(()).ok_or_else(bad)
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Choice {
    pub value: Value,
    pub label: String,
    /// Why Ember does not keep this value: shown greyed, with the reason.
    pub refused: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub key: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub value: Value,
    pub choices: Vec<Choice>,
    /// Why the whole row has no effect now.
    pub unused: Option<&'static str>,
}

/// How the last game start went with Vulkan on, from Ember's log.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LastStart {
    /// The log's own time, "2026-12-20 15:48".
    pub at: String,
    pub in_use: bool,
    pub text: String,
}

/// The player's own lines, or why they cannot be edited here.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Extra {
    pub path: PathBuf,
    pub text: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub enabled: bool,
    pub rows: Vec<Row>,
    pub last: Option<LastStart>,
    pub extra: Extra,
}

/// The saved object; none yet is an empty one. Another version is another format: hands off.
fn section(doc: &Map<String, Value>) -> Result<Option<&Map<String, Value>>, String> {
    let Some(v) = doc["netplay"].get("dxvk") else { return Ok(None) };
    let o = v.as_object().ok_or("Ember's Vulkan settings are not what Ember writes; change them in the game.")?;
    if o.get("version").is_some_and(|v| v.as_i64() != Some(VERSION)) {
        return Err("Ember's Vulkan settings are from another Ember version; change them in the game, or update the \
                    launcher."
            .into());
    }
    Ok(Some(o))
}

/// Microseconds as Ember shows them: 250 is "0.25 ms".
fn ms(us: i64) -> String {
    format!("{} ms", us as f64 / 1000.0)
}

fn choices(s: &Spec, current: &Value, gpus: &[String]) -> Vec<Choice> {
    let c = |value: Value, label: &str| Choice { value, label: label.into(), refused: None };
    let no = |value: i64, label: &str, why| Choice { value: json!(value), label: label.into(), refused: Some(why) };
    let list = |first: Choice, values: &[i64], label: fn(i64) -> String| {
        std::iter::once(first).chain(values.iter().map(|&v| c(json!(v), &label(v)))).collect::<Vec<_>>()
    };
    let label: fn(i64) -> String = match s.key {
        "maxFrameRate" => |v| format!("{v} fps"),
        "forceRefreshRate" => |v| format!("{v} Hz"),
        "latencyTolerance" => ms,
        "samplerAnisotropy" => |v| format!("{v}x"),
        _ => |v| v.to_string(),
    };
    let mut out = match s.kind {
        Kind::Bool => vec![c(json!(false), "Off"), c(json!(true), "On")],
        Kind::Word(words) => words
            .iter()
            .map(|w| {
                let l = match *w {
                    "auto" if s.key == "enableDescriptorHeap" => "Automatic (safe)",
                    "auto" => "Automatic",
                    "true" => "On",
                    "false" | "off" => "Off",
                    "strict" => "Strict",
                    "fps" => "FPS",
                    _ => "Full",
                };
                c(json!(w), l)
            })
            .collect(),
        Kind::Gpu => {
            let mut l = vec![c(json!(""), "Automatic")];
            l.extend(gpus.iter().map(|g| c(json!(g), g)));
            l
        }
        // The steps Ember's own menu offers.
        Kind::Int { .. } => match s.key {
            "presentInterval" => vec![c(json!(-1), "Game"), c(json!(0), "Off"), no(1, "On", NO_VSYNC)],
            "maxFrameRate" => {
                let mut l = list(c(json!(0), "Off"), &[120, 144, 165, 240, 300, 360], label);
                l.insert(1, no(60, "60 fps", NO_LOW_CAP));
                l
            }
            "forceRefreshRate" => list(c(json!(0), "Off"), &[60, 120, 144, 165, 240, 300, 360], label),
            "maxFrameLatency" => list(c(json!(0), "Game"), &[1, 2, 3, 4], label),
            "latencyTolerance" => list(c(json!(0), &ms(0)), &[250, 500, 1000, 1500, 2000, 3000, 5000], label),
            _ => {
                let mut l = list(c(json!(-1), "Game"), &[2, 4, 8, 16], label);
                l.insert(1, c(json!(0), "Off"));
                l
            }
        },
    };
    // A value set by hand, or a GPU that is gone: shown in its place among the others.
    if !out.iter().any(|x| x.value == *current) {
        match current.as_i64() {
            Some(n) => {
                let at = out.iter().position(|x| x.value.as_i64() > Some(n)).unwrap_or(out.len());
                out.insert(at, c(json!(n), &label(n)));
            }
            None => out.push(c(current.clone(), current.as_str().unwrap_or_default())),
        }
    }
    out
}

/// The panel's rows for the text of settings.json.
fn rows(doc: &Map<String, Value>, gpus: &[String]) -> Result<Vec<Row>, String> {
    let empty = Map::new();
    let saved = section(doc)?.unwrap_or(&empty);
    let value = |s: &Spec| saved.get(s.key).filter(|v| valid(s, v).is_ok()).cloned().unwrap_or_else(s.default);
    let sleep = saved.get("latencySleep") == Some(&json!("true"));
    Ok(specs()
        .iter()
        // Only a PC with more than one GPU has a choice to make.
        .filter(|s| s.key != "deviceFilter" || gpus.len() > 1 || value(s) != json!(""))
        .map(|s| {
            let value = value(s);
            Row {
                key: s.key,
                group: s.group,
                label: s.label,
                help: s.help,
                choices: choices(s, &value, gpus),
                value,
                unused: (s.key == "latencyTolerance" && !sleep).then_some(NEEDS_SLEEP),
            }
        })
        .collect())
}

/// settings.json with one Vulkan setting changed; everything else in it stays.
fn set(text: &str, key: &str, value: &Value) -> Result<String, String> {
    let mut doc = embercfg::parse(text)?;
    let s = specs()
        .into_iter()
        .find(|s| s.key == key)
        .ok_or_else(|| format!("{key} is not a setting the launcher changes"))?;
    valid(&s, value)?;
    section(&doc)?;
    let o = doc["netplay"]
        .as_object_mut()
        .expect("checked by parse")
        .entry("dxvk")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("checked by section");
    o.insert("version".into(), json!(VERSION));
    o.insert(key.into(), value.clone());
    embercfg::to_text(doc, text)
}

/// Saves one setting, under Ember's own lock.
pub fn write(file: &Path, key: &str, value: &Value) -> Result<(), String> {
    embercfg::update(file, |text| set(text, key, value))
}

pub fn read(file: &Path, gpus: &[String]) -> Result<View, String> {
    let doc = embercfg::parse(&embercfg::read_text(file)?)?;
    let rows = rows(&doc, gpus)?;
    Ok(View {
        enabled: rows.iter().any(|r| r.key == "enabled" && r.value == json!(true)),
        rows,
        last: last_start(&file.with_file_name("logs")),
        extra: read_extra(&extra_path(file)),
    })
}

/// How Ember's log says a start with Vulkan on went (`Describe` in its DxvkConfig.hxx) and the reason its menu gives.
const OUTCOMES: [(&str, &str); 6] = [
    ("drawing through Vulkan (DXVK)", ""),
    ("Vulkan is on but the DXVK library could not be loaded", "the DXVK library could not be loaded"),
    ("Vulkan is on but DXVK could not start", "this PC has no Vulkan driver"),
    ("Vulkan is on but DXVK found no GPU it can use", "DXVK found no GPU it can use"),
    ("Vulkan is on but DXVK could not create the device", "DXVK could not set up the GPU"),
    ("Vulkan is on but the game loads its own d3d9.dll", ""),
];

/// The last start in Ember's logs; none when Vulkan was off then. sf4e.log is new at each start; a long session
/// moves its first part to sf4e.1.log.
fn last_start(logs: &Path) -> Option<LastStart> {
    let read = |n: &str| std::fs::read(logs.join(n)).map(|b| String::from_utf8_lossy(&b).into_owned());
    let now = read("sf4e.log").ok()?;
    if now.contains("Welcome to sf4e") {
        return outcome(&now);
    }
    outcome(&(read("sf4e.1.log").unwrap_or_default() + "\n" + &now))
}

fn outcome(log: &str) -> Option<LastStart> {
    let start = log.rfind("Welcome to sf4e").unwrap_or(0);
    // The last one counts: DXVK can start and then fail to make the device.
    log[start..].lines().rev().find_map(|l| {
        let (head, msg) = l.split_once("] Display: ")?;
        let (found, reason) = OUTCOMES.iter().find(|(t, _)| msg.starts_with(t))?;
        let in_use = *found == OUTCOMES[0].0;
        let text = if in_use {
            // "drawing through Vulkan (DXVK) v3.1.1 (path), 1 adapter(s)"
            format!("DXVK {}", msg[found.len()..].split_whitespace().next().unwrap_or_default()).trim().to_string()
        } else if reason.is_empty() {
            "The game folder has its own d3d9.dll (another mod or DXVK), and the game used that one. Remove it from \
             the game folder to use Ember's Vulkan."
                .into()
        } else {
            format!("Vulkan could not start, so the game drew with Direct3D 9: {reason}.")
        };
        Some(LastStart { at: head.trim_start_matches('[').chars().take(16).collect(), in_use, text })
    })
}

fn extra_path(settings: &Path) -> PathBuf {
    settings.with_file_name("dxvk.user.conf")
}

fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn read_extra(path: &Path) -> Extra {
    let mut e = Extra { path: path.to_path_buf(), ..Default::default() };
    match std::fs::read(path) {
        Ok(b) if b.len() > EXTRA_MAX => {
            e.error = Some("This file is over 64 KB; Ember reads only the first 64 KB.".into())
        }
        Ok(b) => match String::from_utf8(b) {
            Ok(t) => e.text = lf(&t),
            Err(_) => e.error = Some("This file is not plain UTF-8 text, so the launcher leaves it alone.".into()),
        },
        Err(x) if x.kind() == std::io::ErrorKind::NotFound => {}
        Err(x) => e.error = Some(x.to_string()),
    }
    e
}

/// Saves the player's own lines. `was` is the text the editor opened with: a file changed since is left alone.
pub fn write_extra(settings: &Path, text: &str, was: &str) -> Result<(), String> {
    let path = extra_path(settings);
    let now = read_extra(&path);
    if let Some(e) = now.error {
        return Err(e);
    }
    let text = lf(text);
    if text == now.text {
        return Ok(());
    }
    if now.text != lf(was) {
        return Err(
            "dxvk.user.conf was changed outside the launcher. Copy your lines, then open this panel again.".into()
        );
    }
    if text.contains('\0') {
        return Err("These lines hold a character that is not text.".into());
    }
    // Line ends as the file has them.
    let crlf = std::fs::read(&path).is_ok_and(|b| b.windows(2).any(|w| w == b"\r\n"));
    let out = if crlf { text.replace('\n', "\r\n") } else { text };
    if out.len() > EXTRA_MAX {
        return Err("Ember reads at most 64 KB of extra lines; make them shorter.".into());
    }
    crate::install::write_atomic(&path, out.as_bytes()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(dxvk: &str) -> String {
        format!(
            r#"{{"schemaVersion":1,"profile":{{}},"netplay":{{"a":1{dxvk}}},"overlay":{{}},"legacyLauncher":{{"z":2}}}}"#
        )
    }
    fn view(text: &str, gpus: &[&str]) -> Vec<Row> {
        let gpus: Vec<String> = gpus.iter().map(|g| g.to_string()).collect();
        rows(&embercfg::parse(text).unwrap(), &gpus).unwrap()
    }
    fn row<'a>(rows: &'a [Row], key: &str) -> &'a Row {
        rows.iter().find(|r| r.key == key).unwrap()
    }
    fn saved(text: &str) -> Value {
        serde_json::from_str::<Value>(text).unwrap()["netplay"]["dxvk"].clone()
    }

    #[test]
    fn the_defaults_are_embers() {
        // The key table of SF4 Ember's docs/design/DXVK_SETTINGS.md, without `version`.
        let doc = json!({"enabled": false, "hud": "off", "shaderCache": true, "deviceFilter": "",
            "hideIntegratedGraphics": false, "enableDescriptorBuffer": "auto", "enableDescriptorHeap": "auto",
            "enableGraphicsPipelineLibrary": "auto", "allowFse": false, "presentInterval": -1, "maxFrameRate": 0,
            "maxFrameLatency": 0, "tearFree": "auto", "latencySleep": "auto", "latencyTolerance": 1000,
            "forceRefreshRate": 0, "floatEmulation": "auto", "samplerAnisotropy": -1});
        let ours: Map<String, Value> = specs().iter().map(|s| (s.key.to_string(), (s.default)())).collect();
        assert_eq!(Value::Object(ours), doc);
        for s in specs() {
            assert!(valid(&s, &(s.default)()).is_ok(), "{}", s.key);
        }
    }

    #[test]
    fn only_a_build_whose_receipt_names_dxvk_carries_it() {
        let d = tempfile::tempdir().unwrap();
        assert!(!carried(d.path()), "no receipt");
        for (receipt, has) in [
            (r#"{"branch":"nightly","dxvk":{"tag":"v3.1.1","sha256":"ab"},"testsPassed":1}"#, true),
            ("\u{feff}{\"dxvk\":{\"tag\":\"v3.1.1\",\"sha256\":\"ab\"}}", true),
            (r#"{"branch":"nightly","dxvk":null}"#, false),
            (r#"{"branch":"release"}"#, false),
            (r#"{"dxvk":{}}"#, false),
            (r#"{"dxvk":{"tag":"v3"#, false),
        ] {
            std::fs::write(d.path().join("build-provenance.json"), receipt).unwrap();
            assert_eq!(carried(d.path()), has, "{receipt}");
        }
    }

    #[test]
    fn values_are_bounded_as_ember_bounds_them() {
        let t = file("");
        let ok = |k: &str, v: Value| assert!(set(&t, k, &v).is_ok(), "{k} {v}");
        let no = |k: &str, v: Value| assert!(set(&t, k, &v).is_err(), "{k} {v}");
        for (key, good, bad) in [
            ("presentInterval", vec![-1, 0], vec![-2, 1, 2]),
            ("maxFrameRate", vec![0, 120, 1000], vec![-1, 1, 60, 119, 1001]),
            ("maxFrameLatency", vec![0, 1, 16], vec![-1, 17]),
            ("latencyTolerance", vec![0, 1, 20_000], vec![-1, 20_001]),
            ("forceRefreshRate", vec![0, 60, 1000], vec![-1, 59, 1001]),
            ("samplerAnisotropy", vec![-1, 0, 16], vec![-2, 17]),
        ] {
            good.into_iter().for_each(|v| ok(key, json!(v)));
            bad.into_iter().for_each(|v| no(key, json!(v)));
        }
        ok("floatEmulation", json!("strict"));
        no("tearFree", json!("strict"));
        no("tearFree", json!(true));
        no("enabled", json!("true"));
        no("maxFrameLatency", json!(1.5));
        ok("deviceFilter", json!("x".repeat(255)));
        no("deviceFilter", json!("x".repeat(256)));
        no("deviceFilter", json!("a\"b"));
        no("deviceFilter", json!("a\nb"));
        no("version", json!(2));
        assert_eq!(set(&t, "presentInterval", &json!(1)).unwrap_err(), NO_VSYNC);
        assert_eq!(set(&t, "maxFrameRate", &json!(60)).unwrap_err(), NO_LOW_CAP);
    }

    #[test]
    fn set_keeps_everything_else() {
        let t = file(r#","dxvk":{"version":1,"later":[1],"hud":"fps","maxFrameRate":60}"#);
        let out = set(&t, "enabled", &json!(true)).unwrap();
        assert_eq!(saved(&out), json!({"version":1,"later":[1],"hud":"fps","maxFrameRate":60,"enabled":true}));
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!((&v["netplay"]["a"], &v["legacyLauncher"]["z"]), (&json!(1), &json!(2)));
        assert_eq!(saved(&set(&file(""), "hud", &json!("full")).unwrap()), json!({"version":1,"hud":"full"}));
    }

    #[test]
    fn another_version_is_left_alone() {
        for dxvk in [r#","dxvk":{"version":2}"#, r#","dxvk":{"version":"1"}"#, r#","dxvk":[]"#] {
            let t = file(dxvk);
            assert!(set(&t, "enabled", &json!(true)).is_err());
            assert!(rows(&embercfg::parse(&t).unwrap(), &[]).is_err());
        }
        assert!(set(&file(r#","dxvk":{}"#), "enabled", &json!(true)).is_ok(), "Ember reads no version as 1");
    }

    #[test]
    fn rows_show_what_ember_would_use() {
        let r =
            view(&file(r#","dxvk":{"presentInterval":1,"maxFrameRate":200,"hud":"x","samplerAnisotropy":3}"#), &["A"]);
        assert_eq!(row(&r, "presentInterval").value, json!(-1), "Ember does not keep VSync on");
        assert_eq!(row(&r, "hud").value, json!("off"));
        let labels = |k: &str| row(&r, k).choices.iter().map(|c| c.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels("maxFrameRate")[4..7], ["165 fps", "200 fps", "240 fps"], "a hand-set value in its place");
        assert_eq!(labels("samplerAnisotropy"), ["Game", "Off", "2x", "3x", "4x", "8x", "16x"]);
        assert_eq!(labels("latencyTolerance")[..3], ["0 ms", "0.25 ms", "0.5 ms"]);
        assert!(r.iter().all(|r| r.key != "deviceFilter"), "one GPU: no choice");
        assert!(r.iter().all(|r| r.choices.iter().any(|c| c.value == r.value && c.refused.is_none())));
        let refused: Vec<_> = r.iter().flat_map(|r| &r.choices).filter(|c| c.refused.is_some()).collect();
        assert_eq!(refused.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["On", "60 fps"]);
        assert_eq!(row(&r, "latencyTolerance").unused, Some(NEEDS_SLEEP));
        let r = view(&file(r#","dxvk":{"latencySleep":"true","deviceFilter":"Gone"}"#), &["A", "B"]);
        assert_eq!(row(&r, "latencyTolerance").unused, None);
        assert_eq!(row(&r, "deviceFilter").choices.len(), 4, "Automatic, both GPUs and the saved one");
    }

    #[test]
    fn the_last_start_is_read_from_embers_log() {
        // Lines of real starts on the test PC, 2026-12-20.
        const HEAD: &str = "[2026-12-20 15:47:00.424] [sf4e] [info] Welcome to sf4e\n\
            [2026-12-20 15:47:00.424] [sf4e] [info] Display: DXVK_HUD=fps\n";
        const ON: &str = "[2026-12-20 15:47:00.424] [sf4e] [info] Display: drawing through Vulkan (DXVK) v3.1.1 (C:\\x\\dxvk_d3d9.dll), 1 adapter(s)\n";
        const MISSING: &str = "[2026-12-20 15:48:47.105] [sf4e] [warning] Display: Vulkan is on but the DXVK library could not be loaded; using the system's Direct3D 9 (C:\\x.dll, Win32 126)\n";
        const DEVICE: &str = "[2026-12-20 15:48:48.000] [sf4e] [warning] Display: Vulkan is on but DXVK could not create the device; using the system's Direct3D 9 (CreateDevice 0x8876086c)\n";
        let on = outcome(&format!("{HEAD}{ON}")).unwrap();
        assert_eq!((on.in_use, on.text.as_str(), on.at.as_str()), (true, "DXVK v3.1.1", "2026-12-20 15:47"));
        let no = outcome(&format!("{HEAD}{MISSING}")).unwrap();
        assert!(!no.in_use && no.text.contains("the DXVK library could not be loaded"));
        assert!(!outcome(&format!("{HEAD}{ON}{DEVICE}")).unwrap().in_use, "started, then failed");
        assert_eq!(outcome(&format!("{HEAD}{MISSING}{HEAD}")), None, "the start after it had Vulkan off");
    }

    #[test]
    fn a_long_session_is_read_across_its_two_logs() {
        let d = tempfile::tempdir().unwrap();
        let put = |n: &str, t: &str| std::fs::write(d.path().join(n), t).unwrap();
        assert_eq!(last_start(d.path()), None);
        put("sf4e.1.log", "[2026-12-20 15:47:00.424] [sf4e] [info] Welcome to sf4e\n[2026-12-20 15:47:00.424] [sf4e] [warning] Display: Vulkan is on but DXVK found no GPU it can use; using the system's Direct3D 9\n");
        put("sf4e.log", "[2026-12-20 18:00:00.000] [sf4e] [info] Frame rate\n");
        assert!(!last_start(d.path()).unwrap().in_use);
        put("sf4e.log", "[2026-12-20 18:00:00.000] [sf4e] [info] Welcome to sf4e\n");
        assert_eq!(last_start(d.path()), None, "the older log is another start");
    }

    #[test]
    fn settings_and_extra_lines_on_disk() {
        let d = tempfile::tempdir().unwrap();
        let f = embercfg::path(d.path());
        std::fs::write(&f, file("")).unwrap();
        assert!(!read(&f, &[]).unwrap().enabled);
        write(&f, "enabled", &json!(true)).unwrap();
        let v = read(&f, &[]).unwrap();
        assert!(v.enabled && v.extra.text.is_empty());

        let x = d.path().join("dxvk.user.conf");
        write_extra(&f, "", "").unwrap();
        assert!(!x.exists(), "nothing to save makes no file");
        write_extra(&f, "a = 1\n", "").unwrap();
        assert_eq!(std::fs::read(&x).unwrap(), b"a = 1\n");
        std::fs::write(&x, "a = 1\r\nb = 2\r\n").unwrap();
        assert!(write_extra(&f, "c", "a = 1\n").is_err(), "changed outside");
        write_extra(&f, "a = 1\nb = 3\n", "a = 1\nb = 2\n").unwrap();
        assert_eq!(std::fs::read(&x).unwrap(), b"a = 1\r\nb = 3\r\n", "line ends kept");
        assert!(write_extra(&f, &"x".repeat(EXTRA_MAX + 1), "a = 1\nb = 3\n").is_err());
        std::fs::write(&x, [0xff, 0xfe]).unwrap();
        assert!(read(&f, &[]).unwrap().extra.error.is_some());
        assert!(write_extra(&f, "a", "").is_err());
        assert!(!d.path().join("dxvk").exists(), "Ember's own dxvk.conf is not ours");
    }
}
