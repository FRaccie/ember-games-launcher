//! The Microsoft Visual C++ runtime (x64) TvC Ember needs: DolphinTool 2609b and TvC Ember's overlay are built with
//! MSVC 14.51.
//!
//! - Present: `HKLM\SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64`, `Installed` = 1 and version 14.51 or later.
//! - Missing or older: Microsoft's redistributable from its permalink (`URL`), checked before it runs: a valid
//!   Authenticode signature whose signer is Microsoft Corporation (chain up to a Microsoft root) and a file version of
//!   14.51 or later. When the download fails, the copy in the release's build tools (`vcredist\vc_redist.x64.exe`)
//!   is used, checked the same way.
//! - It runs with `/install /quiet /norestart` (or `/repair` for a repair of the same version); Windows asks for
//!   permission. 0, 1638 (a newer one is there), 3010 and 1641 (restart wanted) go on; 1602 or a refused prompt is
//!   "cancelled", and the player can try again.
//!
//! Test switches (never set for players): TVC_EMBER_VC_FORCE_MISSING=1 treats the runtime as missing (the installer
//! then runs on a PC that has it and answers 0 or 1638); TVC_EMBER_VC_URL replaces the permalink (an http(s) URL, or
//! "none" for a download that fails); TVC_EMBER_VC_DRYRUN=1 checks the file it would run but does not run it.

use crate::win;
use std::path::{Path, PathBuf};

pub const URL: &str = "https://aka.ms/vc14/vc_redist.x64.exe";
pub const MIN: (u32, u32) = (14, 51);
const KEY: &str = r"SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64";

/// The runtime this PC has, from the registry.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Present {
    pub installed: bool,
    pub version: Option<String>,
    /// 14.51 or later and installed.
    pub ok: bool,
    /// TVC_EMBER_VC_FORCE_MISSING is set: treated as missing whatever the registry says.
    pub forced_missing: bool,
}

pub fn forced_missing() -> bool {
    std::env::var("TVC_EMBER_VC_FORCE_MISSING").is_ok_and(|v| !v.is_empty() && v != "0")
}

pub fn new_enough(major: u32, minor: u32) -> bool {
    (major, minor) >= MIN
}

#[cfg(windows)]
pub fn present() -> Present {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
    let k = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(KEY, KEY_READ | KEY_WOW64_64KEY);
    let (mut installed, mut version, mut ok) = (false, None, false);
    if let Ok(k) = k {
        let num = |n: &str| k.get_value::<u32, _>(n).ok();
        installed = num("Installed") == Some(1);
        if let (Some(a), Some(b), Some(c)) = (num("Major"), num("Minor"), num("Bld")) {
            version = Some(format!("{a}.{b}.{c}"));
            ok = installed && new_enough(a, b);
        }
    }
    let forced = forced_missing();
    Present { installed, version, ok: ok && !forced, forced_missing: forced }
}

#[cfg(not(windows))]
pub fn present() -> Present {
    Present { installed: false, version: None, ok: false, forced_missing: forced_missing() }
}

/// What an installer exit code means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// Done; Windows wants a restart at some point.
    DoneRestart,
    /// The player cancelled or refused the permission prompt.
    Cancelled,
    Failed(u32),
}

pub fn outcome(code: u32) -> Outcome {
    match code {
        0 | 1638 => Outcome::Done,
        3010 | 1641 => Outcome::DoneRestart,
        1602 | 1223 => Outcome::Cancelled,
        c => Outcome::Failed(c),
    }
}

pub const CANCELLED: &str =
    "The Microsoft Visual C++ runtime was not installed: Windows' permission prompt was declined or \
     cancelled. TvC Ember needs it. Press Retry and choose Yes when Windows asks.";

/// A redistributable fit to run: Microsoft's signature and 14.51 or later. Returns its file version.
pub fn check_file(exe: &Path) -> Result<String, String> {
    let s = win::signer(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    if s.name != "Microsoft Corporation" || s.org != "Microsoft Corporation" || !s.root.starts_with("Microsoft Root") {
        return Err(format!(
            "{} is not signed by Microsoft (signer \"{}\", organisation \"{}\", root \"{}\")",
            exe.display(),
            s.name,
            s.org,
            s.root
        ));
    }
    let v = win::file_version(exe).ok_or_else(|| format!("{} has no file version", exe.display()))?;
    if !new_enough(v[0] as u32, v[1] as u32) {
        return Err(format!("{} is version {}.{}.{}, older than 14.51", exe.display(), v[0], v[1], v[2]));
    }
    Ok(format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3]))
}

fn url() -> String {
    std::env::var("TVC_EMBER_VC_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| URL.to_string())
}

/// Downloads Microsoft's redistributable to `dest`. Only Microsoft's own hosts are taken (the permalink redirects
/// to download.visualstudio.microsoft.com), unless TVC_EMBER_VC_URL names a test server.
pub async fn download(http: &reqwest::Client, dest: &Path) -> Result<(), String> {
    let u = url();
    if u == "none" {
        return Err("download switched off (TVC_EMBER_VC_URL=none)".into());
    }
    let official = u == URL;
    let resp = http.get(&u).send().await.map_err(|e| e.to_string())?;
    let host = resp.url().host_str().unwrap_or("").to_ascii_lowercase();
    if official && (resp.url().scheme() != "https" || !(host == "microsoft.com" || host.ends_with(".microsoft.com"))) {
        return Err(format!("the permalink led to {host}, not Microsoft"));
    }
    let resp = resp.error_for_status().map_err(|e| e.to_string())?;
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    if bytes.len() < 1 << 20 || bytes.len() > 200 << 20 {
        return Err(format!("the download has an odd size ({} bytes)", bytes.len()));
    }
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(dest, &bytes).map_err(|e| e.to_string())
}

/// One line for the page or the log.
pub type Say<'a> = &'a (dyn Fn(&str, &str) + Send + Sync);

/// Makes sure the runtime is there: nothing to do when it is (unless `repair`), else Microsoft's download, else the
/// build tools' copy (`tools`), each checked before it runs. `work` holds the download.
pub async fn ensure(
    http: &reqwest::Client,
    work: &Path,
    tools: Option<&Path>,
    repair: bool,
    say: Say<'_>,
) -> Result<String, String> {
    let before = present();
    if before.ok && !repair {
        return Ok(format!("Visual C++ runtime {} is installed", before.version.unwrap_or_default()));
    }
    say(
        "Visual C++ runtime: downloading from Microsoft",
        "TvC Ember needs the Microsoft Visual C++ runtime (x64, 14.51 or later).",
    );
    let mut tried = Vec::new();
    let mut pick: Option<(PathBuf, String)> = None;
    let dl = work.join("vc_redist.x64.exe");
    let _ = std::fs::remove_file(&dl);
    match download(http, &dl).await.and_then(|_| check_file(&dl)) {
        Ok(v) => pick = Some((dl.clone(), v)),
        Err(e) => tried.push(format!("Microsoft's download: {e}")),
    }
    if pick.is_none() {
        say("Visual C++ runtime: using the copy in the build tools", &tried.join("; "));
        match tools.map(|t| t.join("vcredist").join("vc_redist.x64.exe")) {
            Some(copy) if copy.is_file() => match check_file(&copy) {
                Ok(v) => pick = Some((copy, v)),
                Err(e) => tried.push(format!("the build tools' copy: {e}")),
            },
            _ => tried.push("no copy in the build tools yet".into()),
        }
    }
    let Some((exe, version)) = pick else {
        return Err(format!(
            "The Microsoft Visual C++ runtime could not be installed ({}). Check the connection and press Retry, or \
             install it from {URL}.",
            tried.join("; ")
        ));
    };
    // A repair of the version that is there; an install otherwise (a newer one is an upgrade).
    let same = before.installed && before.version.as_deref().is_some_and(|v| version.starts_with(&format!("{v}.")));
    let args = if repair && same && !before.forced_missing {
        "/repair /quiet /norestart"
    } else {
        "/install /quiet /norestart"
    };
    say(
        "Installing the Microsoft Visual C++ runtime (needs your permission)",
        &format!(
            "Windows asks for your permission to install Microsoft's Visual C++ runtime {version} (signed by Microsoft). \
             Choose Yes to go on."
        ),
    );
    if std::env::var("TVC_EMBER_VC_DRYRUN").is_ok_and(|v| !v.is_empty() && v != "0") {
        return Ok(format!("dry run: would run {} {args} (version {version})", exe.display()));
    }
    let exe2 = exe.clone();
    let ran = tokio::task::spawn_blocking(move || win::run_wait(&exe2, args)).await.map_err(|e| e.to_string())??;
    if exe == dl {
        let _ = std::fs::remove_file(&dl);
    }
    let code = match ran {
        win::Ran::Refused => 1223,
        win::Ran::Exit(c) => c,
    };
    match outcome(code) {
        Outcome::Cancelled => return Err(CANCELLED.into()),
        Outcome::Failed(c) => {
            return Err(format!(
                "Installing the Microsoft Visual C++ runtime failed (code {c}). Press Retry, or install it from {URL}."
            ))
        }
        Outcome::Done | Outcome::DoneRestart => {}
    }
    let after = present();
    if !after.ok && !after.forced_missing {
        return Err(format!(
            "The Microsoft Visual C++ runtime is still missing after its installer (it says {}). Install it from {URL}, \
             then press Retry.",
            after.version.unwrap_or_else(|| "none".into())
        ));
    }
    let restart = if outcome(code) == Outcome::DoneRestart { "; Windows wants a restart later" } else { "" };
    Ok(format!("Visual C++ runtime {version}: installer answered {code}{restart}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes() {
        for c in [0, 1638] {
            assert_eq!(outcome(c), Outcome::Done);
        }
        for c in [3010, 1641] {
            assert_eq!(outcome(c), Outcome::DoneRestart);
        }
        assert_eq!(outcome(1602), Outcome::Cancelled);
        assert_eq!(outcome(1223), Outcome::Cancelled);
        assert_eq!(outcome(1603), Outcome::Failed(1603));
    }

    #[test]
    fn version_floor() {
        assert!(new_enough(14, 51) && new_enough(14, 52) && new_enough(15, 0));
        assert!(!new_enough(14, 50) && !new_enough(14, 44));
    }
}
