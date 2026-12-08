//! TvC's graphics presets in `tvc.ini` (next to `tvc.exe`, TvC Stars' runtime/config.c): Quality, Balanced and
//! Performance set the internal resolution (`scale`), antialiasing (`msaa`) and anisotropic filtering (`aniso`), and
//! nothing else: the renderer, the controls, comments and every other line stay as they are. The game reads the file
//! at start (an edit applies at the next start), and its F1 menu edits the same lines.
//!
//! The game's own rules, followed here: a line is `key=value`; lines starting with `;` are comments; the key is
//! everything before the first `=` (so ` scale=2` is not `scale`); the value is the first word after it, read as C's
//! `atoi`; a later line wins; `scale` is kept within 1 to 8. A key that is not in the file keeps the game's compiled
//! default (Quality's values), and the game writes its full default file only when there is none. Its F1 menu
//! rewrites a `key=` line in place or appends it (cfg_set_str); a preset does the same, keeping each line's ending.

use serde::Serialize;
use std::path::{Path, PathBuf};

/// The settings a preset sets.
pub const KEYS: [&str; 3] = ["scale", "msaa", "aniso"];

/// The game's compiled defaults (config.c): what a missing key or a missing file means.
pub const DEFAULTS: Values = Values { scale: 2, msaa: 4, aniso: 4 };
const DEFAULT_RENDERER: i64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Values {
    pub scale: i64,
    pub msaa: i64,
    pub aniso: i64,
}

impl Values {
    fn get(&self, key: &str) -> i64 {
        match key {
            "scale" => self.scale,
            "msaa" => self.msaa,
            _ => self.aniso,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    /// What it sets, for the page.
    pub detail: &'static str,
    pub values: Values,
}

pub fn presets() -> Vec<Preset> {
    vec![
        Preset {
            id: "quality",
            label: "Quality",
            detail: "2x resolution, 4x antialiasing, 4x texture filtering (the default)",
            values: DEFAULTS,
        },
        Preset {
            id: "balanced",
            label: "Balanced",
            detail: "2x resolution, 2x antialiasing, 4x texture filtering",
            values: Values { scale: 2, msaa: 2, aniso: 4 },
        },
        Preset {
            id: "performance",
            label: "Performance",
            detail: "1x resolution, no antialiasing, 2x texture filtering: for older or integrated GPUs",
            values: Values { scale: 1, msaa: 1, aniso: 2 },
        },
    ]
}

/// The preset these values are, if any ("Custom" otherwise).
pub fn preset_of(v: &Values) -> Option<&'static str> {
    presets().into_iter().find(|p| p.values == *v).map(|p| p.id)
}

/// What the page shows: the values the game will use, the preset they are (None: Custom), the renderer (not changed
/// by a preset; 1 Vulkan, 2 DirectX 11, 0 OpenGL).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Graphics {
    pub values: Values,
    pub preset: Option<&'static str>,
    pub renderer: i64,
    /// tvc.ini exists (else the game's defaults apply and the game writes its file at the first start).
    pub exists: bool,
    pub presets: Vec<Preset>,
}

/// C's atoi: leading blanks, a sign, digits; 0 when there are none.
fn atoi(s: &str) -> i64 {
    let s = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let (neg, digits) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut n: i64 = 0;
    for c in digits.bytes().take_while(u8::is_ascii_digit) {
        n = n.saturating_mul(10).saturating_add(i64::from(c - b'0'));
    }
    if neg {
        -n
    } else {
        n
    }
}

/// One line as the game reads it: (key, value) or None (a comment, a blank line, no `=`, nothing after it).
fn entry(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.starts_with(';') {
        return None;
    }
    let (k, rest) = line.split_once('=')?;
    let v = rest.split_ascii_whitespace().next()?;
    (!k.is_empty()).then_some((k, v))
}

/// The values and the renderer the game takes from this text.
pub fn parse(text: &str) -> (Values, i64) {
    let mut v = DEFAULTS;
    let mut renderer = DEFAULT_RENDERER;
    for line in text.split('\n') {
        let Some((k, val)) = entry(line) else { continue };
        let n = atoi(val);
        match k {
            "scale" => v.scale = n.clamp(1, 8),
            "msaa" => v.msaa = n,
            "aniso" => v.aniso = n,
            "renderer" => renderer = n,
            _ => {}
        }
    }
    (v, renderer)
}

/// The text with the preset's keys set: every `key=` line of those keys rewritten in place (its own line ending
/// kept), missing ones appended, everything else byte for byte. `None` (no file): just those keys.
pub fn rewrite(text: Option<&str>, v: &Values) -> String {
    let Some(text) = text else {
        return KEYS.iter().map(|k| format!("{k}={}\n", v.get(k))).collect();
    };
    let mut out = String::with_capacity(text.len() + 32);
    let mut done = [false; KEYS.len()];
    for line in text.split_inclusive('\n') {
        let key = KEYS.iter().position(|k| line.strip_prefix(k).is_some_and(|r| r.starts_with('=')));
        match key {
            Some(i) => {
                let end = if line.ends_with("\r\n") {
                    "\r\n"
                } else if line.ends_with('\n') {
                    "\n"
                } else {
                    ""
                };
                out.push_str(&format!("{}={}{end}", KEYS[i], v.get(KEYS[i])));
                done[i] = true;
            }
            None => out.push_str(line),
        }
    }
    let crlf = text.contains("\r\n");
    for (i, k) in KEYS.iter().enumerate() {
        if !done[i] {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str(if crlf { "\r\n" } else { "\n" });
            }
            out.push_str(&format!("{k}={}{}", v.get(k), if crlf { "\r\n" } else { "\n" }));
        }
    }
    out
}

/// The game's tvc.ini for the game's exe (`TvC_Stars\tvc.exe`).
pub fn ini_for(exe: &Path) -> PathBuf {
    exe.with_file_name("tvc.ini")
}

pub fn read(ini: &Path) -> Result<Graphics, String> {
    let text = match std::fs::read(ini) {
        Ok(b) => Some(String::from_utf8_lossy(&b).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", ini.display())),
    };
    let (values, renderer) = text.as_deref().map(parse).unwrap_or((DEFAULTS, DEFAULT_RENDERER));
    Ok(Graphics { values, preset: preset_of(&values), renderer, exists: text.is_some(), presets: presets() })
}

/// Sets a preset (the game must be closed: the caller checks). Only the preset's three keys change.
pub fn apply(ini: &Path, preset: &str) -> Result<Graphics, String> {
    let p = presets().into_iter().find(|p| p.id == preset).ok_or_else(|| format!("no preset {preset}"))?;
    let dir = ini.parent().filter(|d| d.is_dir()).ok_or_else(|| format!("{} is not there yet", ini.display()))?;
    let text = match std::fs::read(ini) {
        Ok(b) => Some(String::from_utf8(b).map_err(|_| format!("{} is not text; it was not changed", ini.display()))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", ini.display())),
    };
    let new = rewrite(text.as_deref(), &p.values);
    if text.as_deref() != Some(new.as_str()) {
        crate::install::write_atomic(ini, new.as_bytes())
            .map_err(|e| format!("{}: {e}", dir.join("tvc.ini").display()))?;
    }
    read(ini)
}

/// The game is running from `exe` (Windows keeps a running exe open without write sharing). Elsewhere: false.
pub fn exe_running(exe: &Path) -> bool {
    if !cfg!(windows) {
        return false;
    }
    match std::fs::OpenOptions::new().write(true).open(exe) {
        Ok(_) => false,
        Err(e) => e.raw_os_error() == Some(32), // ERROR_SHARING_VIOLATION
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The start of the file the game writes when there is none (config.c), with a player's own lines.
    const GAME: &str = "; TvC native port settings\n; renderer: 1 Vulkan, 2 DirectX 11, 0 OpenGL (fallback)\nrenderer=2\nscale=2\nfullscreen=0\n; anisotropic filtering 1,2,4,8,16\naniso=4\n; antialiasing samples 1,2,4,8\nmsaa=4\np1.pad=0\np1.key.a=J\np1.key.start=SPACE\n";

    #[test]
    fn reads_as_the_game() {
        assert_eq!(parse(GAME), (DEFAULTS, 2));
        assert_eq!(preset_of(&parse(GAME).0), Some("quality"));
        // Missing keys keep the defaults; an empty file is the defaults.
        assert_eq!(parse("msaa=2\n").0, Values { scale: 2, msaa: 2, aniso: 4 });
        assert_eq!(parse("").0, DEFAULTS);
        // A later line wins; comments, ` scale` and `scale =` are not the key; the value is atoi of its first word.
        assert_eq!(parse("scale=1\nscale=3\n").0.scale, 3);
        assert_eq!(parse(";scale=1\n scale=1\nscale =1\n").0.scale, 2);
        assert_eq!(parse("msaa= 8 x\r\naniso=16abc\r\n").0, Values { scale: 2, msaa: 8, aniso: 16 });
        assert_eq!(parse("aniso=x\n").0.aniso, 0);
        assert_eq!(parse("msaa=\n").0.msaa, 4);
        // scale is clamped as the game does.
        assert_eq!(parse("scale=0\n").0.scale, 1);
        assert_eq!(parse("scale=12\n").0.scale, 8);
    }

    #[test]
    fn presets_and_custom() {
        assert_eq!(preset_of(&Values { scale: 2, msaa: 2, aniso: 4 }), Some("balanced"));
        assert_eq!(preset_of(&Values { scale: 1, msaa: 1, aniso: 2 }), Some("performance"));
        assert_eq!(preset_of(&Values { scale: 3, msaa: 4, aniso: 4 }), None);
        assert_eq!(preset_of(&Values { scale: 1, msaa: 1, aniso: 16 }), None);
        let ids: Vec<_> = presets().iter().map(|p| p.id).collect();
        assert_eq!(ids, ["quality", "balanced", "performance"]);
    }

    #[test]
    fn rewrite_changes_only_the_preset_lines() {
        let perf = Values { scale: 1, msaa: 1, aniso: 2 };
        let out = rewrite(Some(GAME), &perf);
        assert_eq!(
            out,
            GAME.replace("scale=2\n", "scale=1\n").replace("aniso=4\n", "aniso=2\n").replace("msaa=4\n", "msaa=1\n")
        );
        assert_eq!(parse(&out), (perf, 2), "the renderer stays");
        assert!(out.contains("p1.key.a=J\np1.key.start=SPACE\n"));
        // Back to Quality gives the file back byte for byte.
        assert_eq!(rewrite(Some(&out), &DEFAULTS), GAME);
    }

    #[test]
    fn rewrite_keeps_line_endings_and_appends_missing_keys() {
        let crlf = "; mine\r\nrenderer=0\r\nscale=3\r\np2.pad=-1";
        let out = rewrite(Some(crlf), &Values { scale: 2, msaa: 2, aniso: 4 });
        assert_eq!(out, "; mine\r\nrenderer=0\r\nscale=2\r\np2.pad=-1\r\nmsaa=2\r\naniso=4\r\n");
        assert_eq!(preset_of(&parse(&out).0), Some("balanced"));
        // Every line of a key is rewritten (the game reads the last one), comments and look-alikes are not.
        let dup = "scale=4\n;scale=4\nscale=5\nscalex=9\nmsaa=8\naniso=8\n";
        assert_eq!(rewrite(Some(dup), &DEFAULTS), "scale=2\n;scale=4\nscale=2\nscalex=9\nmsaa=4\naniso=4\n");
    }

    #[test]
    fn no_file_gets_only_the_preset_keys() {
        assert_eq!(rewrite(None, &Values { scale: 1, msaa: 1, aniso: 2 }), "scale=1\nmsaa=1\naniso=2\n");
        assert_eq!(rewrite(Some(""), &DEFAULTS), "scale=2\nmsaa=4\naniso=4\n");
    }

    #[test]
    fn files() {
        let t = tempfile::tempdir().unwrap();
        let ini = t.path().join("TvC_Stars").join("tvc.ini");
        // No game folder yet: nothing is made.
        assert!(apply(&ini, "performance").is_err());
        std::fs::create_dir_all(ini.parent().unwrap()).unwrap();
        let g = read(&ini).unwrap();
        assert!(!g.exists);
        assert_eq!((g.preset, g.renderer), (Some("quality"), 1));
        let g = apply(&ini, "performance").unwrap();
        assert!(g.exists);
        assert_eq!(g.preset, Some("performance"));
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), "scale=1\nmsaa=1\naniso=2\n");
        std::fs::write(&ini, GAME).unwrap();
        assert_eq!(apply(&ini, "balanced").unwrap().preset, Some("balanced"));
        let text = std::fs::read_to_string(&ini).unwrap();
        assert!(
            text.starts_with("; TvC native port settings\n")
                && text.contains("renderer=2\n")
                && text.contains("p1.key.a=J\n")
        );
        std::fs::write(&ini, "scale=3\n").unwrap();
        assert_eq!(read(&ini).unwrap().preset, None);
        assert!(apply(&ini, "ultra").is_err());
        assert!(!ini.with_extension("tmp").exists());
        assert!(!exe_running(&ini));
    }
}
