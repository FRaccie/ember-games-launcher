//! Portable copies. The release package's `Make-PortableCopy.ps1` (TvC Ember's scripts\make-portable.ps1) packs the
//! player's own install into one zip; a small copy's own `Restore-Movies.ps1` puts the full movies back. The setup runs
//! them with Windows PowerShell and shows their lines. A copy holds game data (tvc.exe built from the disc, the disc's
//! data): it is for the player's own use and stays on their PC.
//!
//! Make-PortableCopy.ps1 -Progress writes one line per step: `@step <id> <text>`, `@warn <text>`,
//! `@done <zip> <bytes>`, `@error <step> <text>`; exit code 0 on success, 1 on an error. Restore-Movies.ps1 writes
//! plain lines (`restored  files/thp/...`, PowerShell's `WARNING: ...`) and fails with an exception.

use serde::Serialize;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const NOT_SHARE: &str = "For your own use (e.g. moving to another PC). Don't share it: it contains game data.";
pub const MAKER: &str = "Make-PortableCopy.ps1";
pub const RESTORER: &str = "Restore-Movies.ps1";
pub const MANIFEST: &str = "portable.json";

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Line {
    Step { id: String, text: String },
    Warn { text: String },
    Done { zip: PathBuf, bytes: u64 },
    Error { step: String, text: String },
    Text { text: String },
}

fn split_word(s: &str) -> (String, String) {
    match s.split_once(' ') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (s.to_string(), String::new()),
    }
}

/// One line of Make-PortableCopy.ps1 -Progress (anything else is plain text).
pub fn parse(line: &str) -> Line {
    let l = line.trim_end_matches(['\r', '\n']);
    if let Some(r) = l.strip_prefix("@step ") {
        let (id, text) = split_word(r);
        return Line::Step { id, text };
    }
    if let Some(r) = l.strip_prefix("@warn ") {
        return Line::Warn { text: r.to_string() };
    }
    if let Some(r) = l.strip_prefix("@done ") {
        // The zip's path may hold spaces: the size is the last word.
        if let Some((zip, n)) = r.rsplit_once(' ') {
            if let Ok(bytes) = n.trim().parse() {
                return Line::Done { zip: PathBuf::from(zip), bytes };
            }
        }
    }
    if let Some(r) = l.strip_prefix("@error ") {
        let (step, text) = split_word(r);
        return Line::Error { step, text };
    }
    if let Some(r) = l.strip_prefix("WARNING: ") {
        return Line::Warn { text: r.to_string() };
    }
    Line::Text { text: l.to_string() }
}

/// Windows PowerShell 5.1, which every Windows 10 and 11 has (the scripts are written for it).
fn powershell() -> PathBuf {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let p = root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    if p.is_file() {
        p
    } else {
        PathBuf::from("powershell.exe")
    }
}

/// Runs `script` with `args` hidden, gives every output line to `on`; the exit code and the error output.
fn run_script(script: &Path, args: &[std::ffi::OsString], on: &mut dyn FnMut(Line)) -> Result<(i32, String), String> {
    let mut cmd = Command::new(powershell());
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .args(args)
        // as the .bat files do: a PowerShell 7 module path would load the wrong modules into Windows PowerShell
        .env_remove("PSModulePath")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("Cannot start Windows PowerShell: {e}"))?;
    let mut err = child.stderr.take().expect("piped");
    let errs = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = err.read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    });
    let mut out = BufReader::new(child.stdout.take().expect("piped"));
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match out.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let l = String::from_utf8_lossy(&buf);
                let l = l.trim_end();
                if !l.is_empty() {
                    on(parse(l));
                }
            }
        }
    }
    let code = child.wait().map_err(|e| e.to_string())?.code().unwrap_or(-1);
    Ok((code, errs.join().unwrap_or_default()))
}

/// The first lines of PowerShell's error output: the message, without the position and category lines.
fn error_text(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("At ") && !l.starts_with('+') && !l.starts_with("~"))
        .take(3)
        .collect();
    lines.join(" ")
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Made {
    pub zip: PathBuf,
    pub bytes: u64,
    pub warnings: Vec<String>,
}

/// The package's maker, when this install's release has one.
pub fn maker(dir: &Path) -> Option<PathBuf> {
    let p = dir.join("package").join(MAKER);
    (p.is_file() && dir.join("package").join("portable").join(RESTORER).is_file()).then_some(p)
}

/// Makes the small portable copy of the game in `game_dir` into `out` (with the save or not).
pub fn make_copy(
    dir: &Path,
    game_dir: &Path,
    out: &Path,
    save: bool,
    force: bool,
    on: &mut dyn FnMut(Line),
) -> Result<Made, String> {
    let script = maker(dir)
        .ok_or("This install's release has no portable copy maker (Make-PortableCopy.ps1): update TvC Ember first.")?;
    if out.as_os_str().is_empty() {
        return Err("Choose the folder the zip goes in.".into());
    }
    let mut args: Vec<std::ffi::OsString> = vec![
        "-Install".into(),
        game_dir.into(),
        "-Out".into(),
        out.into(),
        "-Save".into(),
        if save { "Yes" } else { "No" }.into(),
        "-Progress".into(),
    ];
    if force {
        args.push("-Force".into());
    }
    let (mut done, mut failed, mut warnings) = (None, None, Vec::new());
    let (code, stderr) = run_script(&script, &args, &mut |l| {
        match &l {
            Line::Done { zip, bytes } => done = Some((zip.clone(), *bytes)),
            Line::Error { text, .. } => failed = Some(text.clone()),
            Line::Warn { text } => warnings.push(text.clone()),
            _ => {}
        }
        on(l);
    })?;
    if let Some(e) = failed {
        return Err(e);
    }
    match done {
        Some((zip, bytes)) if code == 0 => Ok(Made { zip, bytes, warnings }),
        _ => {
            let e = error_text(&stderr);
            Err(if e.is_empty() { format!("Make-PortableCopy stopped (exit code {code}).") } else { e })
        }
    }
}

/// The portable copy in `dir`: the folder itself, or the one copy folder in it (the zip's root folder).
pub fn find_copy(dir: &Path) -> Option<PathBuf> {
    let is = |d: &Path| d.join(MANIFEST).is_file() && d.join(RESTORER).is_file();
    if is(dir) {
        return Some(dir.to_path_buf());
    }
    let inner: Vec<PathBuf> =
        std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir() && is(p)).collect();
    (inner.len() == 1).then(|| inner[0].clone())
}

/// Puts the full movies back into the small portable copy in `copy` from `from` (a disc image, an extracted disc, a
/// full install or a full portable zip). A disc image is read with `dolphin` (this install's build tools).
pub fn restore_movies(
    copy: &Path,
    from: &Path,
    dolphin: Option<&Path>,
    on: &mut dyn FnMut(Line),
) -> Result<String, String> {
    let copy = find_copy(copy).ok_or_else(|| {
        format!(
            "{} is not a portable copy of TvC Ember (no {MANIFEST} and {RESTORER}): choose the folder you unzipped it to.",
            copy.display()
        )
    })?;
    if !from.exists() {
        return Err(format!("{} is not there.", from.display()));
    }
    let mut args: Vec<std::ffi::OsString> = vec!["-From".into(), from.into()];
    if let Some(d) = dolphin.filter(|d| d.is_file()) {
        args.push("-DolphinTool".into());
        args.push(d.into());
    }
    let mut last = String::new();
    let (code, stderr) = run_script(&copy.join(RESTORER), &args, &mut |l| {
        if let Line::Text { text } = &l {
            last = text.clone();
        }
        on(l);
    })?;
    if code == 0 {
        Ok(if last.is_empty() { "Done.".into() } else { last })
    } else {
        let e = error_text(&stderr);
        Err(if e.is_empty() { format!("Restore-Movies stopped (exit code {code}).") } else { e })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_makers_lines() {
        assert_eq!(
            parse("@step zip Writing C:\\x y\\a.zip (12 files)..."),
            Line::Step { id: "zip".into(), text: "Writing C:\\x y\\a.zip (12 files)...".into() }
        );
        assert_eq!(parse("@step zip 200/4000 files"), Line::Step { id: "zip".into(), text: "200/4000 files".into() });
        assert_eq!(parse("@warn tvc.ini names a folder"), Line::Warn { text: "tvc.ini names a folder".into() });
        assert_eq!(
            parse("@done C:\\My Games\\TvC_Ember_Portable_0.1.0-beta.2_small.zip 1234567\r"),
            Line::Done {
                zip: PathBuf::from("C:\\My Games\\TvC_Ember_Portable_0.1.0-beta.2_small.zip"),
                bytes: 1234567
            }
        );
        assert_eq!(
            parse("@error install the game is running"),
            Line::Error { step: "install".into(), text: "the game is running".into() }
        );
        assert_eq!(
            parse("WARNING: files/thp/us/0000.thp: x is not the original"),
            Line::Warn { text: "files/thp/us/0000.thp: x is not the original".into() }
        );
        assert_eq!(parse("@done broken"), Line::Text { text: "@done broken".into() });
        assert_eq!(
            parse("restored  files/thp/us/0000.thp (12.0 MB)"),
            Line::Text { text: "restored  files/thp/us/0000.thp (12.0 MB)".into() }
        );
    }

    #[test]
    fn finds_the_copy_in_the_unzip_folder() {
        let t = tempfile::tempdir().unwrap();
        let c = t.path().join("TvC_Ember_Portable_0.1.0-beta.2_small");
        std::fs::create_dir_all(&c).unwrap();
        assert_eq!(find_copy(t.path()), None);
        std::fs::write(c.join(MANIFEST), "{}").unwrap();
        std::fs::write(c.join(RESTORER), "").unwrap();
        assert_eq!(find_copy(&c), Some(c.clone()));
        assert_eq!(find_copy(t.path()), Some(c.clone()));
    }

    #[test]
    fn error_output_keeps_the_message() {
        let e = "C:\\x\\Restore-Movies.ps1 : Not restored: files/thp/us/0000.thp.\r\nAt line:1 char:1\r\n+ & x\r\n+ ~~~\r\n    + CategoryInfo : x\r\n";
        assert_eq!(error_text(e), "C:\\x\\Restore-Movies.ps1 : Not restored: files/thp/us/0000.thp.");
    }
}
