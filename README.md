# Ember Games Launcher

One app for the Ember netplay mods on Windows and Linux (Steam Deck included):

- finds the games in every Steam library (USF4, SFxT, UMvC3, SFV), or in a folder you pick;
- builds TvC Ember (Tatsunoko vs. Capcom, no store copy) on the PC from the player's own disc: only the mod's code and
  its build tools are downloaded, never the game (see "Games built from your own disc");
- downloads each mod from its GitHub releases, checks it against GitHub's sha256 and the published checksum file, and unpacks it into a folder of its own, never into the game's folder;
- updates in place and keeps the files the mod wrote there (settings, logs);
- finds copies installed without it (the mod's own setup, a zip added to Steam, a Steam Deck installer), and takes
  one over instead of installing a second copy; it can tell which release a copy is and check every file against it;
- adds a mod to Steam as its own entry, with its artwork, so it starts from Big Picture and Game Mode;
- starts the mod through the mod's own launcher;
- shows the public rooms open now in SF4, SFxT and SFV Ember, with Join (Windows) and Copy link (see "Rooms and
  friends");
- shows your SF4 Ember friends and what they are doing (Windows);
- zips the mods' logs per game or for all games, with only what is new since the last bundle that was sent.
- checks the PC for the known causes of lag, a stretched picture, crashes and connection trouble (ping, loss and
  jitter to the mods' relays), fixes what it can itself with an Undo, and adds that PC check to every log bundle
  (docs/PC_CHECK.md);
- asks once after a game crashed whether to send its logs;
- goes back to the release before the installed one (Game options, Previous version);
- changes SF4 Ember's own settings while the game is closed (Game options, Ember settings);
- changes SF4 Ember's Vulkan (DXVK) settings and the player's own dxvk.conf lines (Game options, Vulkan (DXVK)), and
  says when the last start could not use Vulkan; only shown when the installed Ember build has Vulkan;
- Windows: closing the window keeps it in the tray, where it uses almost no memory (Settings turns that off);
- Steam Deck: Settings, Steam Deck back buttons sets Steam's Gamepad layout with L4 = LB, L5 = LT, R4 = RB and
  R5 = RT for each Ember game found, except games the player already picked a layout for. The layout is made from
  Valve's own template in the player's Steam (`controller_base/templates/ember_neptune_gamepad_back_buttons.vdf`),
  chosen in `Steam Controller Configs/<account>/config/configset_controller_neptune.vdf` with a mark on each entry,
  so Remove takes out only those. Steam reads it when it starts, so Steam restarts after (in Game Mode the
  launcher closes with it);

It sits on top of each mod: the mods keep their own launchers and updaters.

## Catalog

`catalog/catalog.json` lists the games, their Steam apps (the version most players use first, so SFxT checks 55550
GFWL before 209120, unless Steam's own manifest says which one is installed), and per mod: its launcher, the option
that names the game folder, its release channels (repo, tag and asset patterns) and its log folders. The app reads the
copy on `main` of this repo, then the last copy it fetched, then the one built in. While the repo is private the
built-in copy is used.

Adding a mod or a channel is a catalog change, not a code change. To try a catalog edit before publishing it,
start the app with `EMBER_GAMES_CATALOG=<file>`; to try another release repo for a channel,
`EMBER_GAMES_REPO=<game>[/<channel>]=<owner>/<repo>` (see the TvC section).

## Copies installed without the launcher

The catalog's `existing` block per mod says where other copies live: the uninstall key the mod's own setup writes
(Inno `{AppId}_is1`, giving its folder and version), its usual folders (`{localappdata}/Programs/...`, or
`{prefix}/drive_c/...` in the game's Proton prefix for the Deck installers), the `ember:` link handler, and a marker
file that tells mods with the same launcher name apart. Steam entries that start a mod's launcher count too.

Taking a copy over records its folder; updates then go into that folder (player files kept, as always) and
"Stop managing" only forgets it, since its own uninstaller owns it. Which release a copy is comes from its
`BUILD_INFO.txt` (USF4, SFV), else from comparing its files with each release's package: the launcher reads only a
release zip's central directory (two range requests, cached in `packages/`), so it knows every file's size and
CRC-32 without downloading the zip. Check files compares every package file; settings, logs and an uninstaller are
not package files and are left alone. A copy whose launcher changed since the launcher last saw it (the mod's own
updater ran) shows "Changed outside the launcher".

## Rooms and friends

**Rooms** reads each game's public list, the one embernetplay.link/rooms shows. The catalog's `rooms` block names the
list and the game's link scheme. It refreshes every 20 seconds, only while the tab shows and the window has focus. Join
opens the mod's own room link, built from checked ids, when Windows has a handler for it; on Linux there is Copy link.

**Friends** (SF4 Ember, Windows) starts the mod's own `sf4-net.exe` and sends it one request. The Ember ID stays with
that helper: the launcher never reads its files, and it changes nothing in the friends list. The request also reports
the player, so:

- it always says `offline`, and is never sent while a game or mod launcher of the catalog runs on this PC;
- it moves the player's "last online", so it goes out only when the tab is opened without a list or Refresh is pressed,
  at least 30 seconds apart;
- the name, country and main sent are the ones in Ember's settings; without a name there nothing is sent.

## SFxT game data

SFxT Ember plays the Community Fix v1.2 data (the Ember SFxT Patch E2, from Beta 14; E1 was v1.1); rooms refuse a member whose gameplay files
differ. The mod's package carries `patch/manifest.json`: every data file's path, size and SHA-256, and what Steam
and Community patch 1.2 have there instead. The catalog's `edition` block points the launcher at it.

- **Check** (Game data row): names the exe, which version the data looks like (Steam, Community patch 1.2,
  Community Fix v1.1) and lists every missing or wrong file. Quick check hashes gameplay files and sizes the rest;
  "Check every file" hashes all of them. It also shows whether `XLiveLessNess\` and its DLC packs are there.
- **Patch** takes the files from a folder or one zip the player picks (their own Complete Edition copy, or a pack).
  Only manifest paths under `patch\`, `resource\` and `stream\` are read, and only bytes with the manifest's hash
  are used; files the player already has elsewhere are copied from their own install. Everything is staged and
  checked first, so a short or wrong pack changes nothing. The exe and `XLiveLessNess\` are never written.
- **Rollback** (Steam version only): before replacing a file the patch keeps a copy in
  `<data>/editions/<id>/backup`, and the journal there lists every file written. Rollback removes what was added,
  restores what was replaced, checks each hash, and leaves files changed since. A Community copy gets no backup:
  only missing or damaged files are written there.
- **Move DLC back**: SFxT Ember's drop-in up to beta 13 moved `XLiveLessNess\dlc` into its own folder and removed
  `XLiveLessNess\`. The launcher moves the packs back, so XLiveLessNess and Ember's xlive both find them.

The launcher ships no game files. `egl-check edition <manifest> <game folder> [full]` runs the check read-only.

## Games built from your own disc (TvC)

TvC Ember plays Tatsunoko vs. Capcom: Ultimate All-Stars, a Wii game with no store copy, through TvC Stars, a static
recompilation: the game's code is translated to C and compiled into `tvc.exe`. That exe is made from the game, so it is
never downloaded: the launcher builds it on the player's PC from their own disc. The catalog lists such games apart, in
`discGames` (launchers from before them read only `games`, where every game has a Steam app), with a `disc` block: the
disc IDs the mod plays (`STKP08`), what to say about the game's other discs, how the build is laid out, the game's
arguments and environment, and where installs of the plain game are.

- **Set up from your disc**: the player picks a disc image (ISO, RVZ, WIA, WBFS, GCZ or CISO; not NKit or a split WBFS), an extracted disc (the folder with `sys`
  and `files`) or an install of TvC Stars (found by its registry entry and usual folders, or picked; both the `game\`
  and the older `juego\` layouts). The launcher reads the disc ID first and refuses another disc before downloading
  anything. Then it downloads the mod's release package (TvC Stars' installer with a command line, the source to
  compile, the mod's own files) and the build tools (a separate asset of the release, kept by checksum in `tools/`),
  runs `installer --vcruntime --tools ...` (the Microsoft Visual C++ runtime the build tools and the mod's overlay
  need: installed from the build tools' `vcredist\vc_redist.x64.exe` when it is missing or older, with Windows'
  permission; on every setup and update, built or not; an older installer without it is skipped), then
  `installer --prepare <disc> <mod folder> --tools ... --source ...` and shows its `@step` / `@progress` lines,
  then copies the mod's files over the built game folder. A TvC Stars install is only read: its data is copied, and
  its save too when the mod has none yet. Cancel ends the installer and every compiler it started; so does closing the
  launcher (`--parent`).
- **Updates** build again only when the release's source, the build tools or its build options (`build.json`) differ
  from what built the folder; otherwise only the mod's files are copied. The disc data stays in the mod folder, so an
  update needs no disc.
- **Play** starts `TvC_Stars\tvc.exe <data>\sys` from the game folder with the catalog's environment
  (`TVC_EMBER_NET=1`).
- **Uninstall** copies the save (`nand`, `nand_online`) and `tvc.ini` to `<data>/saves/<id>/<time>` first.
- Windows only for now. Add to Steam and Check files are not offered for these games yet.

A TvC Ember release (tag `v<version>`, e.g. `v0.1.0-beta.1`) has three assets, none with anything of the game:

| Asset | Holds |
|---|---|
| `TvC_Ember_<version>_package.zip` | `setup/tvcs-setup.exe` (TvC Stars' installer stub with the command line, no payload), `source/` (the TvC-Ember-Netplay tree to compile, with `third_party/`), `ember/` (`tvc_ember.dll`, `assets/`, `tvc-net.exe`), optional `build.json` (`{"cmake": ["-DNAME=value"]}`, the build options every player's build uses); `README.txt`, `LICENSE.txt`, `THIRD_PARTY_NOTICES.txt` and `RELEASE_NOTES.md` at the root, which the launcher ignores |
| `TvC_Ember_<version>_tools.zip` | `toolchain/` (llvm-mingw, CMake, Ninja, Python), `dolphin/` (DolphinTool), as TvC Stars' installer bundles them, and `TOOLS_NOTICES.txt` |
| `SHA256SUMS` | `<sha256>  <asset>` lines for both zips, checked as well as GitHub's own digest |

The catalog's channel `asset` and `disc.build.tools` patterns pick the two zips. The release host is the channel's
`repo` (owner/name): to move TvC Ember to its public repo, edit `repo` in `catalog/catalog.json` on `main`. The
launcher fetches the catalog live, so no launcher release is needed; launchers from before `discGames` ignore the
entry. When the build tools are published in another repo, `disc.build.toolsRepo` names it: its release with the same
tag holds them. To try a repo before the catalog names it, start the launcher (or `egl-check`) with
`EMBER_GAMES_REPO=<game>[/<channel>]=<owner>/<repo>`, several separated by `;`, e.g.
`EMBER_GAMES_REPO=tvc=FRaccie/TvC-Ember-Netplay-Releases`. It applies to whichever catalog is read (built in, fetched
or `EMBER_GAMES_CATALOG`); a bad entry is logged and left out.

`egl-check disc <game> [path]` shows what the launcher reads from a disc or install; `egl-check disc-setup <game>
disc|install|kept [path]` runs the whole setup without the window. For tests, `EMBER_GAMES_DATA=<folder>` moves the
launcher's data folder and `EMBER_GAMES_RELEASES=<folder>` serves release lists (`<owner>@<repo>.json`, GitHub's format)
and `local:` assets from that folder instead of GitHub.

## How starting works

- **Windows:** the mod's launcher runs from the mod's folder, with `--game <folder>` when the mod takes it. A mod that keeps its own choice of game folder (SFxT Ember, `gameArgWhen: picked`) gets it only for a folder the player picked in the launcher; otherwise it starts the copy chosen in the mod.
- **Linux:** the mod goes inside the game's Proton prefix (`drive_c/EmberGames/<mod>`), as Ember's Steam Deck
  installers do. `steam-wrapper.sh` goes in front of the game's Steam launch option; when the game is started
  with `-ember` it swaps the game's exe for the mod's launcher inside the game's own Proton session. The game's
  own Play button still starts the plain game. The launcher (and the Steam entry) start
  `steam -applaunch <appid> -ember`.

Steam rewrites `shortcuts.vdf` and `localconfig.vdf` when it exits, so both are edited only while Steam is
closed. The app asks, closes Steam, edits (keeping a `.bak`), and starts Steam again.

## Logs

Log folders come from the catalog (`{appdata}` is the player's Roaming folder, inside the Proton prefix on
Linux). A bundle is a zip with `manifest.json` and one folder per game. `logs/sent.json` remembers how far each
file was sent; a log that only grew contributes just its new part, a replaced log goes in whole. A log never
sent goes in only when it changed in the last 7 days, newest first, at most 30 files and 32 MB per game. The
account name is taken out of paths. Bundles wait in `logs/outbox` and move to `logs/sent` after an upload.

**Upload target: not decided.** `reports.url` in the catalog is empty, so bundles are only saved. The intended
target is Ember's report intake (`ember-reports`, which forwards to Bugsink), once it accepts a `logs` kind with
a zip part; its schema 1 takes only SF4's four log names and no zip today.

## Layout

```
catalog/catalog.json         games, mods, channels, log folders
crates/egl-core              all the logic, tested without a window
  steam.rs                   Steam folders, libraries, manifests, users, Proton prefix
  vdf.rs                     text and binary VDF
  releases.rs                picking a channel's release, checksums
  install.rs                 download, verify, unpack, swap in, state
  existing.rs                copies installed without the launcher, which release a copy is
  package.rs                 a package's file list from its zip directory, checking a folder against it
  rooms.rs                   the public rooms lists, join and share links
  friends/                   SF4 Ember friends through the mod's own helper (Windows)
  launch.rs                  starting, Linux wrapper and launch options
  shortcuts.rs               Steam entries and artwork
  logs.rs                    log bundles and the sent ledger
  pccheck/                   PC check: facts per OS, rules, the text report
  edition.rs                 SFxT game data: version check, patch from a pack, rollback
  disc.rs                    games built from the player's disc (TvC): disc check, build, update, start
  examples/egl-check.rs      read-only checks against GitHub and this PC
app/src-tauri                Tauri 2 shell (commands only)
app/ui                       the page (plain HTML, CSS, JS)
```

## Build and test

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo run -p egl-core --example egl-check -- releases   # newest release per channel, live
cargo run -p egl-core --example egl-check -- scan       # games and logs on this PC, read-only
cargo build --release -p ember-games-launcher           # the app
```

Linux needs `libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libayatana-appindicator3-dev`. Installers
(`nsis`, `appimage`, `deb`) come from `cargo tauri build` in `app/src-tauri`. `tools/make-icons.py` redraws the
icons.

## What is checked and what is not

Checked: unit tests (VDF, detection, catalog patterns, release picking, checksums, unpacking with unsafe paths,
updates that keep player files, Steam entries, launch options, the wrapper script, log bundles); every catalog
channel against the live GitHub releases; all four real packages unpacked; detection and a real log bundle on a
Windows PC with all four games; the page rendered in a browser with a stand-in for the app.

SFxT game data: unit tests (version detection, patch from a zip and from a folder, refusal of a short or tampered
pack with nothing written, rollback to the exact Steam files, no rollback on a Community copy, unsafe manifest
paths, moving DLC packs back); the read-only check against a real Steam install (data = Steam, 2,619 files to fix)
and a real Community Fix v1.1 copy (3,083 of 3,083 right).

Not yet run for real: the game data Patch and Rollback from the app window against a real install, installing and
starting a mod from the app window, Add to Steam against a real Steam,
anything on Linux or a Steam Deck, controller navigation with a pad.
