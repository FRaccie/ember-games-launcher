//! What the library shows for each game.

use crate::catalog::{Catalog, Game};
use crate::install::{Installed, State};
use crate::steam::{self, GameInstall};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelInfo {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameStatus {
    pub id: String,
    pub name: String,
    pub short: String,
    pub mod_name: String,
    pub blurb: String,
    pub game: Option<GameInstall>,
    /// Which Steam version was found ("GFWL", "Steam"), when the game has several.
    pub version_label: Option<String>,
    pub installed: Option<Installed>,
    pub mod_dir: Option<PathBuf>,
    pub channel: String,
    pub channels: Vec<ChannelInfo>,
    pub steam_entry: bool,
    /// Linux: the game's launch option has the wrapper, so -ember works.
    pub launch_ready: bool,
    /// Linux: the game's Proton prefix exists (the game ran once).
    pub prefix_ready: bool,
    /// Copies of the mod the launcher does not manage (its own setup, a zip, a Deck installer).
    pub existing: Vec<crate::existing::Found>,
    /// The managed copy's launcher is not the one the launcher last saw: the
    /// mod's own updater or something else changed it.
    pub changed_outside: bool,
    /// The game data the mod lines up, when the launcher checks it (SFxT).
    pub edition: Option<String>,
    /// A game built from the player's own disc (TvC): what it needs and what is found.
    pub disc: Option<DiscStatus>,
    /// The mod starts the game folder chosen in the mod itself, not the one found here (SFxT,
    /// unless the player picked the folder in the launcher).
    pub mod_chooses_game: bool,
    /// The installed mod carries DXVK, so it has Vulkan settings to change (SF4 Ember).
    pub vulkan: bool,
    /// Ember's bridge lists the game's public rooms (the Rooms tab).
    pub rooms: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscStatus {
    /// The disc the player needs, in words.
    pub label: String,
    /// Disc IDs the mod plays.
    pub ids: Vec<String>,
    /// Installs of the plain game whose disc data can be used (only when the mod is not set up yet).
    pub installs: Vec<crate::disc::DiscCheck>,
    /// The built game folder.
    pub game_dir: Option<PathBuf>,
    /// The disc the built game is (from its data).
    pub built_disc: Option<String>,
    /// Installed and its game exe is there (false after a cancelled or failed rebuild).
    pub built: bool,
    /// This system can build it (Windows).
    pub supported: bool,
}

pub fn channel_for(game: &Game, state: &State) -> String {
    let wanted = state.mods.get(&game.id).map(|m| m.channel.clone()).or_else(|| state.channels.get(&game.id).cloned());
    match wanted {
        Some(c) if game.module.channel(&c).is_some() => c,
        _ => game.module.channels[0].id.clone(),
    }
}

pub fn locate(game: &Game, state: &State, roots: &[PathBuf]) -> Option<GameInstall> {
    if game.steam.is_empty() {
        return None; // built from the player's disc: there is no store copy to find
    }
    let picked = state.manual_folders.get(&game.id).and_then(|dir| steam::from_folder(dir, &game.steam));
    let found = picked.or_else(|| steam::find_game(roots, &game.steam))?;
    Some(if cfg!(windows) { found } else { found.through_shortcut(roots) })
}

pub fn scan(catalog: &Catalog, state: &State, data: &Path) -> Vec<GameStatus> {
    let roots = steam::steam_roots();
    let steam_root = roots.first();
    let wrapper = data.join("steam-wrapper.sh");
    catalog
        .games
        .iter()
        .map(|g| {
            let found = locate(g, state, &roots);
            // A disc game stays installed while its folder is there, built or not: a cancelled or
            // failed rebuild leaves no exe, and the card must still offer Build again and Uninstall.
            let mut installed = state
                .mods
                .get(&g.id)
                .filter(|m| m.dir.join(&g.module.launcher).is_file() || (g.disc.is_some() && m.dir.is_dir()))
                .cloned();
            let mut changed_outside = false;
            if let Some(m) = installed.as_mut().filter(|m| m.dir.join(&g.module.launcher).is_file()) {
                let now = crate::package::crc_of(&m.dir.join(&g.module.launcher)).ok();
                changed_outside = m.launcher_crc.is_some() && now != m.launcher_crc;
                // The files' own version beats the record (the mod's updater may have run).
                if let Some(v) = crate::existing::version_from_files(&m.dir) {
                    let tag = if m.tag.starts_with('v') { format!("v{v}") } else { v };
                    if tag != m.tag {
                        m.tag = tag;
                        changed_outside = false;
                    }
                }
            }
            let existing = crate::existing::find(
                g,
                found.as_ref(),
                steam_root.map(PathBuf::as_path),
                installed.as_ref().map(|m| m.dir.as_path()),
            );
            let version_label = found.as_ref().and_then(|f| {
                (g.steam.len() > 1)
                    .then(|| g.steam.iter().find(|a| a.appid == f.appid).and_then(|a| a.label.clone()))
                    .flatten()
            });
            let prefix_ready =
                cfg!(windows) || found.as_ref().is_some_and(|f| steam::proton_prefix(f).join("drive_c").is_dir());
            let launch_ready = cfg!(windows)
                || match (steam_root, &found) {
                    (Some(root), Some(f)) => crate::launch::launch_option_ready(root, f.steam_id(), &wrapper),
                    _ => false,
                };
            let disc = g.disc.as_ref().map(|d| {
                let game_dir = installed.as_ref().map(|m| m.dir.join(&d.build.game));
                DiscStatus {
                    label: d.label.clone(),
                    ids: d.ids.clone(),
                    installs: if installed.is_none() { crate::disc::find_installs(d) } else { Vec::new() },
                    built_disc: game_dir
                        .as_ref()
                        .and_then(|gd| crate::disc::game_data(gd, &d.build.data_dirs))
                        .and_then(|(_, data)| crate::disc::data_id(&data)),
                    game_dir,
                    built: installed.as_ref().is_some_and(|m| m.dir.join(&g.module.launcher).is_file()),
                    supported: cfg!(windows),
                }
            });
            GameStatus {
                disc,
                id: g.id.clone(),
                name: g.name.clone(),
                short: g.short.clone(),
                mod_name: g.module.name.clone(),
                blurb: g.module.blurb.clone(),
                edition: g.module.edition.as_ref().map(|e| {
                    // The installed mod's manifest names its target; the catalog's label only stands in.
                    installed
                        .as_ref()
                        .and_then(|m| crate::edition::Manifest::load(&m.dir.join(&e.manifest)).ok())
                        .and_then(|m| m.target_label())
                        .unwrap_or_else(|| e.label.clone())
                }),
                mod_dir: match &g.disc {
                    Some(_) => Some(crate::disc::mod_dir(data, g)),
                    None => found.as_ref().map(|f| crate::launch::mod_dir(data, g, f)),
                },
                version_label,
                steam_entry: steam_root.is_some_and(|r| crate::shortcuts::present(r, &g.module.name)),
                channel: channel_for(g, state),
                channels: g
                    .module
                    .channels
                    .iter()
                    .map(|c| ChannelInfo { id: c.id.clone(), label: c.label.clone() })
                    .collect(),
                vulkan: crate::embercfg::supported(&g.id)
                    && installed.as_ref().is_some_and(|m| crate::dxvk::carried(&m.dir)),
                installed,
                launch_ready,
                prefix_ready,
                existing,
                changed_outside,
                mod_chooses_game: g.module.game_arg.is_some()
                    && found.as_ref().is_some_and(|f| crate::launch::game_arg(g, f).is_none()),
                rooms: g.rooms.is_some(),
                game: found,
            }
        })
        .collect()
}
