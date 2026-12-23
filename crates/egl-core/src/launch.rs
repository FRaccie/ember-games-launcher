//! Starting a mod's own launcher. On Windows the launcher is started directly.
//! On Linux it must run inside the game's Proton session, so (as Ember's
//! Steam Deck installers do) a wrapper goes in front of the game's Steam
//! launch option and swaps the game's exe for the mod's launcher whenever
//! the game is started with -ember. Without -ember the game starts plain.

use crate::catalog::{Game, GameArgWhen};
use crate::steam::{self, GameInstall};
use crate::vdf;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("the mod is not installed")]
    NotInstalled,
    #[error("Steam must be closed to change {0}")]
    SteamRunning(&'static str),
    #[error("{0} has a character Steam's launch line cannot carry safely")]
    UnsafePath(String),
    #[error("Steam file {0}: {1}")]
    Vdf(String, vdf::VdfError),
    #[error("start this copy of the game once from Steam first, so Proton makes its folder")]
    NoPrefix,
}

/// Where the mod lives. Windows: the launcher's own data folder. Linux: inside
/// the game's Proton prefix (Ember's packaging refuses Z:\ paths there).
pub fn mod_dir(data: &Path, game: &Game, install: &GameInstall) -> PathBuf {
    if cfg!(windows) {
        data.join("mods").join(&game.module.folder)
    } else {
        steam::proton_prefix(install).join("drive_c/EmberGames").join(&game.module.folder)
    }
}

/// The option naming the game folder, when this install's folder is passed to the mod.
pub fn game_arg<'a>(game: &'a Game, install: &GameInstall) -> Option<&'a str> {
    let arg = game.module.game_arg.as_deref()?;
    match game.module.game_arg_when {
        GameArgWhen::Always => Some(arg),
        // A copy Steam did not install is not where the mod would look by itself.
        GameArgWhen::Picked => (install.manual || install.shortcut.is_some()).then_some(arg),
    }
}

/// The arguments the mod's launcher gets on Windows.
pub fn windows_args(game: &Game, install: &GameInstall) -> Vec<String> {
    match game_arg(game, install) {
        Some(arg) => vec![arg.to_string(), install.dir.to_string_lossy().into_owned()],
        None => Vec::new(),
    }
}

/// A non-Steam entry takes no arguments from outside, so "with -ember" is this file instead,
/// made right before Steam is asked to start the entry. The wrapper takes it away again.
fn ember_flag(data: &Path, shortcut: u32) -> PathBuf {
    data.join(format!("launch/{shortcut}.ember"))
}

fn shortcut_url(shortcut: u32) -> String {
    format!("steam://rungameid/{}", crate::shortcuts::rungameid(shortcut))
}

/// Linux: the shell line that has Steam start the game with Ember (for the mod's own Steam entry).
pub fn start_line(data: &Path, install: &GameInstall) -> Result<String, LaunchError> {
    let Some(id) = install.shortcut else {
        return Ok(format!("exec steam -applaunch {} -ember", install.appid));
    };
    let flag = ember_flag(data, id);
    check_safe(&flag.to_string_lossy())?;
    Ok(format!("touch \"{}\"\nexec steam {}", flag.display(), shortcut_url(id)))
}

/// Starts the mod. Windows: its launcher, in its folder. Linux: Steam starts
/// the game with -ember, and the wrapper runs the mod's launcher instead.
pub fn start(data: &Path, game: &Game, install: &GameInstall, dir: &Path) -> Result<(), LaunchError> {
    let launcher = dir.join(&game.module.launcher);
    if !launcher.is_file() {
        return Err(LaunchError::NotInstalled);
    }
    if cfg!(windows) {
        let mut cmd = std::process::Command::new(&launcher);
        cmd.args(windows_args(game, install)).current_dir(dir);
        cmd.spawn()?;
    } else {
        let mut cmd = match steam::steam_roots().first() {
            Some(root) => steam::steam_command(root),
            None => std::process::Command::new("steam"),
        };
        match install.shortcut {
            Some(id) => {
                crate::install::write_atomic(&ember_flag(data, id), b"")?;
                cmd.arg(shortcut_url(id));
            }
            None => {
                cmd.args(["-applaunch", &install.appid.to_string(), "-ember"]);
            }
        }
        steam::spawn_reaped(&mut cmd)?;
    }
    Ok(())
}

pub const WRAPPER: &str = r#"#!/bin/bash
# Ember Games Launcher: put in front of a game's Steam launch option as
#   "<this file>" %command%
# With -ember in the command, the game's exe is swapped for the Ember launcher
# named in launch/<appid>.conf, inside the game's own Proton session. Without
# -ember (the game's own Play button) the plain game starts. A non-Steam entry has
# no app id (SteamAppId is then whatever the game's steam_appid.txt says) and takes
# no arguments: its id is the name of its Proton folder, and a fresh
# launch/<id>.ember file stands for -ember.
here=$(dirname "$(readlink -f "$0")")
id=${SteamAppId:-${STEAM_COMPAT_APP_ID:-none}}
[ "$STEAM_COMPAT_APP_ID" = 0 ] && id=$(basename "${STEAM_COMPAT_DATA_PATH:-none}")
flag="$here/launch/$id.ember"
ember=
[[ " $* " == *" -ember "* ]] && ember=1
[ -n "$(find "$flag" -mmin -3 2>/dev/null)" ] && ember=1
rm -f "$flag"
[ -n "$ember" ] || exec "$@"
conf="$here/launch/$id.conf"
args=()
for a in "$@"; do [ "$a" = -ember ] || args+=("$a"); done
[ -f "$conf" ] || { echo "ember-games: no $conf; starting the plain game" >&2; exec "${args[@]}"; }
exe= launcher= gamearg= gamedir=
while IFS='=' read -r k v; do
  case "$k" in GAME_EXE) exe=$v ;; LAUNCHER) launcher=$v ;; GAME_ARG) gamearg=$v ;; GAME_DIR) gamedir=$v ;; esac
done < "$conf"
[ -f "$launcher" ] || { echo "ember-games: $launcher is gone; starting the plain game" >&2; exec "${args[@]}"; }
# Ember's launchers look for the game where Steam says it is (a non-Steam entry: where the player said).
gamedir=${gamedir:-$STEAM_COMPAT_INSTALL_PATH}
if [ -n "$gamedir" ]; then
  win="Z:${gamedir//\//\\}"
  export STEAM_APP_PATH="$win"
fi
shopt -s nocasematch
out=()
for a in "${args[@]}"; do
  if [[ -n $exe && $a == *"$exe" ]]; then
    out+=("$launcher")
    [ -n "$gamearg" ] && [ -n "$win" ] && out+=("$gamearg" "$win")
  else
    out+=("$a")
  fi
done
exec "${out[@]}"
"#;

fn check_safe(p: &str) -> Result<(), LaunchError> {
    if p.contains(['"', '\'', '`', '$', '\\', '\n', '\r', '=']) && !cfg!(windows) {
        return Err(LaunchError::UnsafePath(p.into()));
    }
    if p.contains(['"', '\n', '\r']) {
        return Err(LaunchError::UnsafePath(p.into()));
    }
    Ok(())
}

/// Writes the wrapper and this game's launch/<appid>.conf. Returns the
/// wrapper's path.
pub fn write_wrapper(data: &Path, game: &Game, install: &GameInstall, dir: &Path) -> Result<PathBuf, LaunchError> {
    let wrapper = data.join("steam-wrapper.sh");
    check_safe(&wrapper.to_string_lossy())?;
    let launcher = dir.join(&game.module.launcher);
    check_safe(&launcher.to_string_lossy())?;
    crate::install::write_atomic(&wrapper, WRAPPER.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755))?;
    }
    let app = game.steam.iter().find(|a| a.appid == install.appid).unwrap_or(&game.steam[0]);
    let exe = Path::new(&app.exe).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut conf = format!(
        "GAME_EXE={exe}\nLAUNCHER={}\nGAME_ARG={}\n",
        launcher.display(),
        game_arg(game, install).unwrap_or_default()
    );
    if install.shortcut.is_some() {
        check_safe(&install.dir.to_string_lossy())?;
        conf += &format!("GAME_DIR={}\n", install.dir.display());
    }
    crate::install::write_atomic(&data.join(format!("launch/{}.conf", install.steam_id())), conf.as_bytes())?;
    Ok(wrapper)
}

/// Where the wrapper is in a launch option, quoted or not, as a whole word: (start, end, quoted),
/// quotes included in the range.
fn wrapper_spans(opt: &str, wrapper: &str) -> Vec<(usize, usize, bool)> {
    if wrapper.is_empty() {
        return Vec::new();
    }
    opt.match_indices(wrapper)
        .filter_map(|(i, _)| {
            let end = i + wrapper.len();
            let quoted = opt[..i].ends_with('"') && opt[end..].starts_with('"');
            let (start, end) = if quoted { (i - 1, end + 1) } else { (i, end) };
            let before = opt[..start].chars().last();
            let after = opt[end..].chars().next();
            (before.is_none_or(char::is_whitespace) && after.is_none_or(char::is_whitespace))
                .then_some((start, end, quoted))
        })
        .collect()
}

/// Whether the launch option runs the wrapper, quoted or not.
pub fn has_wrapper(opt: &str, wrapper: &str) -> bool {
    !wrapper_spans(opt, wrapper).is_empty()
}

/// The launch option with every copy of the wrapper taken out, with the space after it.
fn strip_wrapper(opt: &str, wrapper: &str) -> String {
    let mut out = opt.to_string();
    for (start, end, _) in wrapper_spans(opt, wrapper).into_iter().rev() {
        let gap = out[end..].len() - out[end..].trim_start().len();
        let (start, end) =
            if gap > 0 || start == 0 { (start, end + gap) } else { (out[..start].trim_end().len(), end) };
        out.replace_range(start..end, "");
    }
    out
}

/// The launch option with the wrapper, quoted, in front of %command%. Kept as it was when the
/// quoted wrapper is there once; an unquoted or doubled wrapper becomes one quoted copy.
pub fn with_wrapper(old: &str, wrapper: &str) -> String {
    let quoted = format!("\"{wrapper}\"");
    if matches!(wrapper_spans(old, wrapper).as_slice(), [(_, _, true)]) {
        return old.to_string();
    }
    let old = strip_wrapper(old, wrapper);
    let old = old.trim();
    if old.is_empty() {
        format!("{quoted} %command%")
    } else if old.contains("%command%") {
        old.replacen("%command%", &format!("{quoted} %command%"), 1)
    } else {
        // Plain words without %command% are arguments for the game.
        format!("{quoted} %command% {old}")
    }
}

/// The launch option with the wrapper (quoted or not, every copy) taken out again.
pub fn without_wrapper(old: &str, wrapper: &str) -> String {
    let out = strip_wrapper(old, wrapper);
    if out.trim() == "%command%" {
        String::new()
    } else {
        out
    }
}

/// Puts the wrapper in (or takes it out of) the launch option of the game (an app or a non-Steam
/// entry) for every Steam user. Steam must be closed.
pub fn set_launch_option(steam_root: &Path, id: u32, wrapper: &Path, on: bool) -> Result<usize, LaunchError> {
    if steam::steam_running() {
        return Err(LaunchError::SteamRunning("launch options"));
    }
    let wrapper = wrapper.to_string_lossy();
    let edit = |old: &str| if on { with_wrapper(old, &wrapper) } else { without_wrapper(old, &wrapper) };
    if crate::shortcuts::is_shortcut(id) {
        return crate::shortcuts::edit_launch_options(steam_root, id, edit);
    }
    let mut changed = 0;
    for user in steam::users(steam_root) {
        let path = user.join("config/localconfig.vdf");
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let mut root = vdf::parse_text(&text).map_err(|e| LaunchError::Vdf(path.display().to_string(), e))?;
        let app = root.child_path(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps", &id.to_string()]);
        let old = app.str("LaunchOptions").unwrap_or("").to_string();
        let new = edit(&old);
        if new != old {
            app.set("LaunchOptions", &new);
            std::fs::copy(&path, path.with_extension("vdf.bak"))?;
            crate::install::write_atomic(&path, vdf::format_text(&root).as_bytes())?;
            changed += 1;
        }
    }
    Ok(changed)
}

/// Whether every user's launch option for the game has the wrapper.
pub fn launch_option_ready(steam_root: &Path, id: u32, wrapper: &Path) -> bool {
    let wrapper = wrapper.to_string_lossy();
    if crate::shortcuts::is_shortcut(id) {
        let options = crate::shortcuts::launch_options(steam_root, id);
        return !options.is_empty() && options.iter().all(|o| has_wrapper(o, &wrapper));
    }
    let users = steam::users(steam_root);
    !users.is_empty()
        && users.iter().all(|u| {
            std::fs::read_to_string(u.join("config/localconfig.vdf"))
                .ok()
                .and_then(|t| vdf::parse_text(&t).ok())
                .and_then(|r| {
                    r.path(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps", &id.to_string()])
                        .and_then(|a| a.str("LaunchOptions"))
                        .map(|o| has_wrapper(o, &wrapper))
                })
                .unwrap_or(false)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sfxt_gets_the_game_folder_only_when_the_player_picked_it() {
        let c = crate::catalog::Catalog::bundled();
        let install = |manual| GameInstall {
            appid: 209120,
            library: PathBuf::from("D:/Steam"),
            dir: PathBuf::from("D:/Steam/steamapps/common/Street Fighter X Tekken"),
            exe: PathBuf::from("D:/Steam/steamapps/common/Street Fighter X Tekken/SFTK.exe"),
            manual,
            shortcut: None,
        };
        let sfxt = c.game("sfxt").unwrap();
        // Found in a Steam library: SFxT Ember starts the copy chosen on its own folder page.
        assert!(windows_args(sfxt, &install(false)).is_empty());
        assert_eq!(windows_args(sfxt, &install(true)), ["--game", "D:/Steam/steamapps/common/Street Fighter X Tekken"]);
        // UMvC3 Ember looks for the game where it is told, found or picked.
        let umvc3 = c.game("umvc3").unwrap();
        assert_eq!(windows_args(umvc3, &install(false))[0], "--game");
    }

    #[test]
    fn wrapper_goes_in_front_of_command_and_comes_out_again() {
        let w = "/home/p/.local/share/ember-games/steam-wrapper.sh";
        let q = format!("\"{w}\"");
        assert_eq!(with_wrapper("", w), format!("{q} %command%"));
        assert_eq!(with_wrapper("PROTON_LOG=1 %command% -x", w), format!("PROTON_LOG=1 {q} %command% -x"));
        assert_eq!(with_wrapper("-windowed", w), format!("{q} %command% -windowed"));
        let once = with_wrapper("gamemoderun %command%", w);
        assert_eq!(with_wrapper(&once, w), once);
        assert_eq!(without_wrapper(&once, w), "gamemoderun %command%");
        assert_eq!(without_wrapper(&with_wrapper("", w), w), "");
    }

    #[test]
    fn wrapper_without_quotes_or_twice_is_one_quoted_copy() {
        let w = "/home/p/.local/share/ember-games/steam-wrapper.sh";
        let q = format!("\"{w}\"");
        let bare = format!("{w} %command%");
        assert!(has_wrapper(&bare, w));
        assert_eq!(with_wrapper(&bare, w), format!("{q} %command%"));
        // Seen on a laptop after an edit that missed the unquoted copy.
        let twice = format!("{w} {q} %command%");
        assert!(has_wrapper(&twice, w));
        assert_eq!(with_wrapper(&twice, w), format!("{q} %command%"));
        assert_eq!(without_wrapper(&bare, w), "");
        assert_eq!(without_wrapper(&twice, w), "");
        assert_eq!(without_wrapper(&format!("gamemoderun {w} %command% -x"), w), "gamemoderun %command% -x");
        assert_eq!(without_wrapper(&format!("%command% -x {q}"), w), "%command% -x");
        // Only the whole path counts.
        assert!(!has_wrapper(&format!("{w}.old %command%"), w));
        assert!(!has_wrapper(&format!("x{w} %command%"), w));
    }

    #[cfg(unix)]
    #[test]
    fn launch_option_edit_keeps_the_rest_of_localconfig() {
        let t = tempfile::tempdir().unwrap();
        let cfg = t.path().join("userdata/123/config");
        std::fs::create_dir_all(&cfg).unwrap();
        let text = "\"UserLocalConfigStore\"\n{\n\t\"friends\"\t\t\"x\"\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"apps\"\n\t\t\t\t{\n\t\t\t\t\t\"357190\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LastPlayed\"\t\t\"1\"\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n";
        std::fs::write(cfg.join("localconfig.vdf"), text).unwrap();
        let w = t.path().join("w.sh");
        if steam::steam_running() {
            return; // the dev box's own Steam; the edit is refused, as it should be
        }
        assert_eq!(set_launch_option(t.path(), 357190, &w, true).unwrap(), 1);
        assert!(launch_option_ready(t.path(), 357190, &w));
        let after = vdf::parse_text(&std::fs::read_to_string(cfg.join("localconfig.vdf")).unwrap()).unwrap();
        assert_eq!(after.map("UserLocalConfigStore").unwrap().str("friends"), Some("x"));
        let app = after.path(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps", "357190"]).unwrap();
        assert_eq!(app.str("LastPlayed"), Some("1"));
        assert!(cfg.join("localconfig.vdf.bak").exists());
        assert_eq!(set_launch_option(t.path(), 357190, &w, true).unwrap(), 0);
        set_launch_option(t.path(), 357190, &w, false).unwrap();
        assert!(!launch_option_ready(t.path(), 357190, &w));
    }

    #[cfg(unix)]
    #[test]
    fn wrapper_script_swaps_the_exe_only_with_ember() {
        let t = tempfile::tempdir().unwrap();
        let w = t.path().join("steam-wrapper.sh");
        std::fs::write(&w, WRAPPER).unwrap();
        std::fs::create_dir_all(t.path().join("launch")).unwrap();
        let launcher = t.path().join("pfx/umvc3-ember-launcher.exe");
        std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        std::fs::write(&launcher, "").unwrap();
        std::fs::write(
            t.path().join("launch/357190.conf"),
            format!("GAME_EXE=umvc3.exe\nLAUNCHER={}\nGAME_ARG=--game\n", launcher.display()),
        )
        .unwrap();
        let run = |args: &[&str]| {
            let o = std::process::Command::new("bash")
                .arg(&w)
                .args(["printf", "%s|"])
                .args(args)
                .env("SteamAppId", "357190")
                .env("STEAM_COMPAT_APP_ID", "357190")
                .env("STEAM_COMPAT_INSTALL_PATH", "/lib/common/UMVC3")
                .output()
                .unwrap();
            String::from_utf8(o.stdout).unwrap()
        };
        assert_eq!(
            run(&["proton", "waitforexitandrun", "/lib/common/UMVC3/umvc3.exe"]),
            "proton|waitforexitandrun|/lib/common/UMVC3/umvc3.exe|"
        );
        assert_eq!(
            run(&["proton", "waitforexitandrun", "/lib/common/UMVC3/umvc3.exe", "-ember"]),
            format!("proton|waitforexitandrun|{}|--game|Z:\\lib\\common\\UMVC3|", launcher.display())
        );
    }

    #[cfg(unix)]
    #[test]
    fn wrapper_script_starts_ember_once_for_a_non_steam_entry() {
        let t = tempfile::tempdir().unwrap();
        let w = t.path().join("steam-wrapper.sh");
        std::fs::write(&w, WRAPPER).unwrap();
        std::fs::create_dir_all(t.path().join("launch")).unwrap();
        let launcher = t.path().join("sfxt-ember-launcher.exe");
        std::fs::write(&launcher, "").unwrap();
        std::fs::write(
            t.path().join("launch/2415919106.conf"),
            format!("GAME_EXE=SFTK.exe\nLAUNCHER={}\nGAME_ARG=--game\nGAME_DIR=/g/SFxT 1.2\n", launcher.display()),
        )
        .unwrap();
        let run = || {
            let o = std::process::Command::new("bash")
                .arg(&w)
                .args(["printf", "%s|", "proton", "/g/SFxT 1.2/SFTK.exe"])
                // As Steam sets them for a copy with a steam_appid.txt.
                .env("SteamAppId", "480")
                .env("STEAM_COMPAT_APP_ID", "0")
                .env("STEAM_COMPAT_DATA_PATH", "/s/steamapps/compatdata/2415919106")
                .env("STEAM_COMPAT_INSTALL_PATH", "\"/g/SFxT 1.2/\"")
                .output()
                .unwrap();
            String::from_utf8(o.stdout).unwrap()
        };
        let plain = "proton|/g/SFxT 1.2/SFTK.exe|";
        assert_eq!(run(), plain);
        std::fs::write(ember_flag(t.path(), 2415919106), "").unwrap();
        assert_eq!(run(), format!("proton|{}|--game|Z:\\g\\SFxT 1.2|", launcher.display()));
        assert_eq!(run(), plain, "the flag counts once");
    }
}
