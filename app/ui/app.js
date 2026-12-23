// Ember Games Launcher page. Talks to the Rust side through invoke(); every
// string from outside (paths, release titles) goes through esc().
"use strict";

const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args);
const $ = (s) => document.querySelector(s);
const esc = (v) => String(v ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

let ov = null;          // overview from Rust
let sel = null;         // selected game id
const latest = {};      // id -> { release, held } | { error }; release is null when held and nothing was kept
let installing = null;  // id being installed

function toast(text) {
  const t = $("#toast");
  t.textContent = text;
  t.classList.add("on");
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => t.classList.remove("on"), 5000);
}

function errText(e) {
  return typeof e === "string" ? e : (e && e.message) || String(e);
}

// ---- status of one game ----

// A game built on this PC from the player's own disc (TvC): no Steam copy to find.
function discState(g) {
  if (!g.disc.supported)
    return { tone: "bad", chip: "Windows only for now", primary: "Set up from your disc", act: "none" };
  if (!g.installed && g.disc.installs.some((c) => c.verdict === "ok"))
    return { tone: "wait", chip: "TvC Stars found · set up from its disc", primary: "Set up from your disc", act: "disc" };
  if (!g.installed) return { tone: "", chip: "Needs your own disc", primary: "Set up from your disc", act: "disc" };
  if (!g.disc.built) return { tone: "bad", chip: "Not built · the last build did not finish", primary: "Build again", act: "rebuild" };
  const l = latest[g.id];
  if (l && l.release && l.release.tag !== g.installed.tag)
    return { tone: "wait", chip: "Update ready · " + l.release.tag, primary: "Update and play", act: "update" };
  return { tone: "ok", chip: "Ready · " + g.installed.tag, primary: "Play", act: "play" };
}

function gameState(g) {
  if (g.disc) return discState(g);
  if (!g.game) return { tone: "bad", chip: "Game not found", primary: "Find game folder", act: "find" };
  if (ov.platform === "linux" && !g.prefixReady)
    return { tone: "wait", chip: "Start the game once from Steam", primary: "Find game folder", act: "prefix" };
  if (!g.installed && g.existing.length)
    return { tone: "wait", chip: "Found a copy installed outside the launcher", primary: "Use this copy", act: "adopt" };
  if (!g.installed) return { tone: "", chip: "Game found · mod not installed", primary: "Install mod", act: "install" };
  if (g.changedOutside)
    return { tone: "wait", chip: "Changed outside the launcher", primary: "Check files", act: "check" };
  const l = latest[g.id];
  if (l && l.release && l.release.tag !== g.installed.tag)
    return { tone: "wait", chip: "Update ready · " + l.release.tag, primary: "Update and play", act: "update" };
  if (ov.platform === "linux" && !g.launchReady)
    return { tone: "wait", chip: "Needs Steam setup", primary: "Finish Steam setup", act: "setup" };
  return { tone: "ok", chip: "Ready · " + g.installed.tag, primary: "Play", act: "play" };
}

const SOURCES = {
  setup: "Installed by its own setup",
  steamEntry: "Started by a Steam entry",
  linkHandler: "Opens Ember links",
  usualFolder: "In the usual folder",
};
function copyVersion(c) {
  return c.version || c.setupVersion || "version unknown";
}

function channelLabel(g) {
  const c = g.channels.find((c) => c.id === g.channel);
  return c ? c.label : g.channel;
}

// ---- rendering ----

function renderList() {
  $("#game-list").innerHTML = ov.games.map((g) => {
    const s = gameState(g);
    return `<button class="game ${g.id === sel ? "on" : ""}" data-game="${esc(g.id)}">
      <span class="tile"><img class="art" src="brand/${esc(g.id)}/${esc(g.id)}-ember-icon.png" alt="" data-fallback="${esc(g.short)}"></span>
      <span class="txt"><span class="nm">${esc(g.name)}</span><span class="chip ${s.tone}">${esc(s.chip)}</span></span>
    </button>`;
  }).join("");
}

const clock = (t) => new Date(t * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

// GitHub's hourly limit of release checks for this connection is used up (checkLatest looks again when it opens).
const limitText = (h) => (h.until ? `GitHub limit until ${clock(h.until)}` : "GitHub limit, checking again later");

// The newest release shown comes from the list the launcher kept.
const heldNote = (h) => (h ? ` · checked ${clock(h.since)}, ${limitText(h)}` : "");

function row(k, v, action, data) {
  const btn = action ? `<button class="link" ${data}>${esc(action)}</button>` : "";
  return `<div class="row"><span class="k">${esc(k)}</span><span class="v" title="${esc(v)}">${esc(v)}</span>${btn}</div>`;
}

// The selected game's own colours while the Library shows it (TvC has its own palette; the rest Ember's).
function applyTheme() {
  const lib = $("#view-library").classList.contains("on");
  document.body.dataset.game = lib && sel ? sel : "";
}

function renderDiscDetail(g, s) {
  const l = latest[g.id];
  const d = g.disc;
  const rows = [];
  rows.push(row("Your disc", d.builtDisc ? d.builtDisc + " · its data is in the game folder" : d.label,
    g.installed ? "Use another disc…" : "", 'data-do="disc"'));
  if (d.gameDir) rows.push(row("Game folder", d.gameDir, "Open", 'data-folder="game"'));
  const avail = !l ? "Checking…"
    : l.release ? l.release.tag + heldNote(l.held)
    : "Could not check: " + (l.held ? limitText(l.held) : l.error);
  const have = g.installed ? g.installed.tag : "Not set up";
  rows.push(row("Mod version", g.installed ? `${have} installed · newest ${avail}` : `${have} · newest ${avail}`, l && l.release ? "What changed" : "", 'data-do="notes"'));
  rows.push(row("Channel", channelLabel(g), g.channels.length > 1 ? "‹ " + channelLabel(g) + " ›" : "", 'data-do="channel"'));
  if (g.installed) rows.push(row("Mod folder", g.installed.dir, "Open", 'data-folder="mod"'));
  if (g.installed && g.installed.build) rows.push(row("Graphics", gfxText(g.id), "Change…", 'data-do="graphics"'));
  rows.push(row("Runs with", d.supported ? "Windows, built on this PC from your disc" : "Windows (Linux is not supported yet)"));
  let note = "";
  if (!g.installed) note = `<div class="note">The game is not downloaded. ${esc(g.modName)} is built on this PC from your own disc: the launcher downloads only the mod and its build tools, then reads your disc and compiles the game. It needs: ${esc(d.label)}.</div>`;
  const busy = installing || !d.supported;
  $("#detail").innerHTML = `
    <div class="hero"><img class="hero-art art" src="brand/${esc(g.id)}/${esc(g.id)}-ember-hero.png" alt=""><div>
      <span class="chip ${s.tone}">${esc(s.chip)}</span>
      <h1>${esc(g.name)}</h1><div class="rule"></div>
      <p>${esc(g.modName)}${g.blurb ? " · " + esc(g.blurb) : ""}</p>
    </div></div>
    <div class="actions">
      <button class="btn primary" data-do="${s.act}" ${busy ? "disabled" : ""}><span class="glyph">A</span>${esc(s.primary)}</button>
      ${g.installed ? `<button class="btn" data-do="rebuild" ${installing ? "disabled" : ""}>Build again</button>` : ""}
      <button class="btn ghost" data-do="options"><span class="glyph">Y</span>Game options</button>
    </div>
    ${note}
    <div class="rows">${rows.join("")}</div>`;
}

function renderDetail() {
  applyTheme();
  const g = ov.games.find((g) => g.id === sel);
  if (!g) { $("#detail").innerHTML = ""; return; }
  const s = gameState(g);
  if (g.disc) return renderDiscDetail(g, s);
  const l = latest[g.id];
  const rows = [];
  rows.push(row("Game folder", !g.game ? "Not found in any Steam library"
    : g.modChoosesGame ? `${g.modName} starts the copy chosen in it (found here: ${g.game.dir})` : g.game.dir,
    g.game ? "Change" : "Pick folder", 'data-do="find"'));
  if (g.versionLabel) rows.push(row("Version found", g.game.shortcut ? "Your own copy, through its non-Steam entry in Steam" : g.versionLabel + " (app " + g.game.appid + ")"));
  const have = g.installed ? g.installed.tag : "Not installed";
  const avail = !l ? "Checking…"
    : l.release ? l.release.tag + heldNote(l.held)
    : "Could not check: " + (l.held ? limitText(l.held) : l.error);
  rows.push(row("Mod version", g.installed ? `${have} installed · newest ${avail}` : `${have} · newest ${avail}`, l && l.release ? "What changed" : "", 'data-do="notes"'));
  rows.push(row("Channel", channelLabel(g), g.channels.length > 1 ? "‹ " + channelLabel(g) + " ›" : "", 'data-do="channel"'));
  if (g.installed) rows.push(row("Mod folder", g.installed.dir + (g.installed.adopted ? " (taken over)" : ""), "Open", 'data-folder="mod"'));
  if (g.installed && g.existing.length) rows.push(row("Other copies", g.existing.map((c) => c.dir).join(" · ")));
  if (g.installed) rows.push(row("Steam entry", g.steamEntry ? `Added as "${g.modName}"` : "Not added", g.steamEntry ? "Remove" : "Add", g.steamEntry ? 'data-do="unsteam"' : 'data-do="steam"'));
  if (g.edition && g.game) rows.push(row("Game data needed", g.edition, "Check", 'data-do="data"'));
  rows.push(row("Runs with", ov.platform === "linux" ? "Proton, in the game's own prefix" : "Windows, direct"));

  let note = "";
  if (s.act === "prefix") note = `<div class="note warn">Proton has not made this game's folder yet. Start ${esc(g.name)} once from Steam, quit it, then come back.${g.game.shortcut ? "" : " If this copy was not installed by Steam: add the game's exe in this folder to Steam as a non-Steam game, turn on Proton for it (Properties, Compatibility), then start it once."}</div>`;
  if (s.act === "adopt") note = `<div class="note stacked">
      <p>${esc(g.modName)} is already on this PC. The launcher can take that copy over: it updates and checks it in place, keeps your settings, and adds no second copy.</p>
      <div class="rows">${g.existing.map((c, i) => `<div class="row"><span class="k">${esc(SOURCES[c.source] || c.source)}</span>
        <span class="v" title="${esc(c.dir)}">${esc(copyVersion(c))} · ${esc(c.dir)}</span>
        <button class="link" data-adopt="${i}">Use this one</button></div>`).join("")}</div>
      <div class="buttons"><button class="btn ghost" data-do="install">Install a separate copy</button></div></div>`;
  if (s.act === "check") note = `<div class="note warn">The mod's files changed since the launcher last saw them, maybe by the mod's own updater. Check files finds out which release this copy is and whether any file is damaged.</div>`;
  if (s.act === "setup") note = `<div class="note warn">Steam needs one change so it can start the mod: the game's launch option gets Ember's wrapper. The game's own Play button still starts the plain game. Steam closes for a moment and opens again.</div>`;

  $("#detail").innerHTML = `
    <div class="hero"><img class="hero-art art" src="brand/${esc(g.id)}/${esc(g.id)}-ember-hero.png" alt=""><div>
      <span class="chip ${s.tone}">${esc(s.chip)}</span>
      <h1>${esc(g.name)}</h1><div class="rule"></div>
      <p>${esc(g.modName)}${g.blurb ? " · " + esc(g.blurb) : ""}</p>
    </div></div>
    <div class="actions">
      <button class="btn primary" data-do="${s.act}" ${installing ? "disabled" : ""}><span class="glyph">A</span>${esc(s.primary)}</button>
      ${g.installed && !g.steamEntry ? `<button class="btn" data-do="steam">Add to Steam</button>` : ""}
      ${g.installed && s.act !== "check" ? `<button class="btn" data-do="check">Check files</button>` : ""}
      ${g.installed ? `<button class="btn" data-do="install">Reinstall</button>` : ""}
      <button class="btn ghost" data-do="options"><span class="glyph">Y</span>Game options</button>
    </div>
    ${note}
    <div class="rows">${rows.join("")}</div>`;
}

function renderHeader() {
  const dot = $("#steam-dot");
  dot.className = "dot " + (ov.steam ? "ok" : "bad");
  $("#steam-text").textContent = (ov.steam ? "Steam found" : "Steam not found") + " · " + (ov.platform === "linux" ? "Linux" : "Windows");
}

async function refresh() {
  ov = await invoke("overview");
  for (const e of ov.steamEditErrors || []) toast("Steam was not changed: " + e);
  if (!sel || !ov.games.some((g) => g.id === sel)) sel = (ov.games.find((g) => g.installed) || ov.games.find((g) => g.game) || ov.games[0] || {}).id;
  renderHeader();
  renderList();
  renderDetail();
  renderSettings();
  if (roomsOn()) { roomsPickGame(); renderRooms(); }
}

const recheck = {};      // id -> timer that looks again when GitHub's limit opens

// again: ask GitHub even when the list the launcher kept is less than an hour old (Scan again).
async function checkLatest(id, again = false) {
  clearTimeout(recheck[id]);
  try { latest[id] = await invoke("latest", { id, again }); }
  catch (e) { latest[id] = { error: errText(e) }; }
  const h = latest[id].held;
  // A minute at least, in case the clock is behind GitHub's; ten when GitHub gave no time.
  if (h) recheck[id] = setTimeout(() => checkLatest(id), (h.until ? Math.max(h.until * 1000 - Date.now(), 60_000) : 600_000) + 5_000);
  if (ov) { renderList(); renderDetail(); }
}

function checkAll(again = false) {
  ov.games.forEach((g) => checkLatest(g.id, again));
}

// A game the launcher has no artwork for keeps a text tile (and a plain hero).
document.addEventListener("error", (ev) => {
  const img = ev.target;
  if (!(img instanceof HTMLImageElement) || !img.classList.contains("art")) return;
  if (img.dataset.fallback) img.replaceWith(document.createTextNode(img.dataset.fallback));
  else img.remove();
}, true);

// ---- dialogs ----

let dialogBack = null;
function openDialog(html, onBack) {
  $("#dialog").innerHTML = html;
  $("#scrim").classList.add("on");
  dialogBack = onBack || closeDialog;
  const first = $("#dialog [data-primary]") || $("#dialog button");
  if (first) first.focus();
}
function closeDialog() {
  $("#scrim").classList.remove("on");
  $("#dialog").innerHTML = "";
  dialogBack = null;
  focusSelected();
}

const STEPS = ["Read the catalog and pick the release", "Download the package", "Check the file against its checksum", "Unpack it into its own folder", "Done"];

async function install(id, thenPlay, tag) {
  const g = ov.games.find((g) => g.id === id);
  if (g.disc) return discRun(id, "kept", null, thenPlay, tag);
  installing = id;
  renderDetail();
  openDialog(`
    <span class="eyebrow">${esc(g.name)}</span>
    <h1>Installing ${esc(g.modName)}</h1><div class="rule"></div>
    <div><div class="muted" id="dl-text">Starting…</div></div>
    <div class="bar" role="progressbar" aria-label="Download progress"><div id="dl-bar"></div></div>
    <ol class="steps">${STEPS.map((s, i) => `<li data-step="${i}"><span class="d"></span>${esc(s)}</li>`).join("")}</ol>
    <p class="muted">${g.installed && g.installed.adopted
      ? "This updates the copy the launcher took over, in its own folder."
      : "The mod goes in a folder of its own, never into the game's folder."} Updating keeps the files the mod wrote there (settings, logs).</p>
    <div class="buttons"><button class="btn" data-close>Run in background</button></div>`);
  try {
    await invoke("install_mod", { id, tag: tag || null });
    closeDialog();
    toast(tag ? `${g.modName} ${tag} is installed. Update brings the newest back.` : g.modName + " is installed.");
    await refresh();
    const now = ov.games.find((x) => x.id === id);
    if (thenPlay && now) await play(id);
    else if (ov.platform === "linux" && now && !now.launchReady) steamSetup(id);
  } catch (e) {
    $("#dialog").innerHTML = `<span class="eyebrow">${esc(g.name)}</span><h1>Install did not finish</h1><div class="rule"></div>
      <div class="note err">${esc(errText(e))}</div><p class="muted">Nothing in the game's folder was changed, and a mod that was already installed is still there.</p>
      <div class="buttons"><button class="btn" data-close>Close</button><button class="btn primary" data-primary data-retry="${esc(id)}" data-retrytag="${esc(tag || "")}">Try again</button></div>`;
  } finally {
    installing = null;
    renderDetail();
  }
}

function onProgress(p) {
  if (!$("#dl-bar")) return;
  document.querySelectorAll("ol.steps li").forEach((li) => {
    const i = +li.dataset.step;
    li.className = i < p.step ? "done" : i === p.step ? "now" : "";
    li.querySelector(".d").textContent = i < p.step ? "✓" : i === p.step ? "•" : "";
  });
  if (p.step === 1 && p.total) {
    const pct = Math.floor((p.done / p.total) * 100);
    $("#dl-bar").style.width = pct + "%";
    $("#dl-text").textContent = `Downloading · ${pct}% · ${(p.done / 1048576).toFixed(1)} of ${(p.total / 1048576).toFixed(1)} MB`;
  } else if (p.step > 1) {
    $("#dl-bar").style.width = "100%";
    $("#dl-text").textContent = STEPS[p.step];
  }
}

// ---- a game built from the player's own disc (TvC) ----

const DISC_STEPS = ["Check your disc", "Download the mod", "Download the build tools", "Visual C++ runtime", "Build the game from your disc", "Add the mod's files", "Done"];
const KIND = { image: "Disc image", folder: "Extracted disc", install: "TvC Stars install" };
let discPick = null;   // { id, from: "disc" | "install", path, check }

function discSetup(id) {
  discPick = { id, from: null, path: null, check: null };
  discDraw();
}

function discDraw() {
  const g = ov.games.find((x) => x.id === discPick.id);
  const p = discPick;
  const installs = g.installed ? [] : g.disc.installs;
  const picked = (path) => p.path && p.path === path;
  const found = installs.length ? `<span class="eyebrow">Found on this PC</span><div class="stack">${installs.map((c, i) => `
      <button class="pick ${picked(c.path) ? "on" : ""}" data-discinstall="${i}" ${c.verdict === "ok" ? "" : "disabled"}>
        <span class="box" aria-hidden="true">${picked(c.path) ? "✓" : ""}</span>
        <span class="txt"><span>TvC Stars · ${esc(c.id || "?")}${c.save ? " · with a save" : ""}</span><span class="where">${esc(c.path)}</span></span>
        <span class="chip ${c.verdict === "ok" ? "ok" : "bad"}">${c.verdict === "ok" ? "Use its disc data" : "Other disc"}</span></button>`).join("")}</div>
      <p class="muted">Its game data is copied (and its save, as a start); that install is only read, never changed.</p>` : "";
  let result = "";
  if (p.check) {
    const c = p.check;
    const what = `${KIND[c.kind] || "Disc"}${c.id ? " · " + c.id : ""}${c.size ? " · " + (c.size / 1073741824).toFixed(1) + " GB" : ""}`;
    result = `<div class="note ${c.verdict === "ok" ? "ok" : "err"} stacked"><p><b>${esc(what)}</b></p><p class="muted">${esc(c.text)}</p><p class="muted">${esc(c.path)}</p></div>`;
  }
  const ok = p.check && p.check.verdict === "ok";
  openDialog(`<span class="eyebrow">${esc(g.name)}</span>
    <h1>${g.installed ? "Use another disc" : "Set up " + esc(g.modName)}</h1><div class="rule"></div>
    <p class="muted">The game is not downloaded: it is built on this PC from your own disc. The launcher downloads only ${esc(g.modName)} and its build tools, then reads your disc and compiles the game into a folder of its own. It takes 10 to 20 minutes and about 6 GB of free space.</p>
    <p>It needs: ${esc(g.disc.label)}.</p>
    ${found}
    <div class="actions"><button class="btn" data-discpick="image">Disc image…</button>
      <button class="btn" data-discpick="folder">Folder…</button>
      <span class="muted">A folder is an extracted disc (sys and files) or a TvC Stars install.</span></div>
    ${result}
    <div class="buttons"><button class="btn" data-close>Cancel</button>
    <button class="btn primary" data-primary data-discgo ${ok ? "" : "disabled"}>Build</button></div>`);
}

// ---- graphics presets (tvc.ini), changed while the game is closed ----
const gfx = {};
function gfxText(id) {
  const x = gfx[id];
  if (x === undefined) { gfxLoad(id); return "…"; }
  if (!x) return "Not known";
  const p = x.presets.find((q) => q.id === x.preset);
  return p ? `${p.label} · ${p.detail}` : `Custom · resolution ${x.values.scale}x, antialiasing ${x.values.msaa}x, texture filtering ${x.values.aniso}x`;
}
async function gfxLoad(id) {
  gfx[id] = null;
  try { gfx[id] = await invoke("tvc_graphics", { id }); } catch (e) { gfx[id] = null; }
  if (sel === id) renderDetail();
}
function gfxOpen(id) {
  const g = ov.games.find((x) => x.id === id);
  const x = gfx[id];
  if (!x) return toast("The game's settings cannot be read yet.");
  const renderer = { 0: "OpenGL", 1: "Vulkan", 2: "DirectX 11" }[x.renderer] || "renderer " + x.renderer;
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Graphics</h1><div class="rule"></div>
    <p class="muted">Sets the game's resolution, antialiasing and texture filtering in tvc.ini. The renderer (${esc(renderer)}), controls and other settings stay. It applies the next time the game starts; the game's F1 menu changes the same settings.</p>
    <div class="stack">${x.presets.map((p) => `<button class="pick ${x.preset === p.id ? "on" : ""}" data-gfx="${esc(p.id)}">
      <span class="box" aria-hidden="true">${x.preset === p.id ? "✓" : ""}</span>
      <span class="txt"><span>${esc(p.label)}</span><span class="where">${esc(p.detail)}</span></span></button>`).join("")}</div>
    ${x.preset ? "" : `<div class="note">Now: Custom (resolution ${x.values.scale}x, antialiasing ${x.values.msaa}x, texture filtering ${x.values.aniso}x, set in the F1 menu or tvc.ini). A preset replaces these three.</div>`}
    <div class="buttons"><button class="btn" data-close data-primary>Done</button></div>`);
}
async function gfxSet(preset) {
  try { gfx[sel] = await invoke("tvc_graphics_set", { id: sel, preset }); } catch (e) { return toast(errText(e)); }
  gfxOpen(sel);
  renderDetail();
  toast("Saved. It applies the next time the game starts.");
}

async function discCheck(path, from) {
  discPick.path = path;
  discPick.from = from;
  try { discPick.check = await invoke("disc_check", { id: discPick.id, path }); }
  catch (e) { discPick.check = { verdict: "error", text: errText(e), path, kind: "image" }; }
  // A folder that holds an install of the plain game is used as one (its data, and its save as a start).
  if (discPick.check.kind === "install") discPick.from = "install";
  discDraw();
}

async function discPickPath(kind) {
  const path = await T.dialog.open(kind === "image"
    ? { title: "Pick your disc image", filters: [{ name: "Wii disc", extensions: ["iso", "rvz", "wia", "wbfs", "gcz", "ciso"] }, { name: "All files", extensions: ["*"] }] }
    : { directory: true, title: "Pick the extracted disc (sys and files) or a TvC Stars install" });
  if (path) await discCheck(path, "disc");
}

// from: "disc" or "install" (with path), "kept" (an update from the data the folder has, built only when
// something changed) or "rebuild" (Build again: from that data, always built).
async function discRun(id, from, path, thenPlay, tag) {
  const g = ov.games.find((x) => x.id === id);
  installing = id;
  renderDetail();
  openDialog(`<span class="eyebrow">${esc(g.name)}</span>
    <h1>${from === "kept" ? "Updating" : from === "rebuild" ? "Building" : "Setting up"} ${esc(g.modName)}${from === "rebuild" ? " again" : ""}</h1><div class="rule"></div>
    <div><div class="muted" id="disc-text">Starting…</div><div class="disc-detail" id="disc-detail"></div><div class="disc-detail" id="disc-time"></div></div>
    <div class="bar" role="progressbar" aria-label="Progress"><div id="disc-bar"></div></div>
    <ol class="steps">${DISC_STEPS.map((s, i) => `<li data-step="${i}"><span class="d"></span>${esc(s)}</li>`).join("")}</ol>
    <p class="muted">Your disc${from === "install" ? " and the TvC Stars install are" : " is"} only read. ${from === "rebuild" ? "The game is built again from the data it has" : "Building again happens only when the mod's source or tools changed"}; your save and settings stay.</p>
    <div class="buttons"><button class="btn ghost" data-disccancel="${esc(id)}">Cancel</button><button class="btn" data-close>Run in background</button></div>`);
  try {
    if (from === "kept") await invoke("install_mod", { id, tag: tag || null });
    else await invoke("disc_setup", { id, from: from === "rebuild" ? "kept" : from, path });
    closeDialog();
    toast(tag ? `${g.modName} ${tag} is ready. Update brings the newest back.` : g.modName + " is ready.");
    delete gfx[id];
    await refresh();
    if (thenPlay) await play(id);
  } catch (e) {
    const cancelled = errText(e) === "cancelled";
    openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>${cancelled ? "Cancelled" : "Setup did not finish"}</h1><div class="rule"></div>
      ${cancelled ? "" : `<div class="note err">${esc(errText(e))}</div>`}
      <p class="muted">Only the launcher's own folder was written; your disc${from === "install" ? " and TvC Stars install" : ""} were only read. A version that was already set up is still there${from === "kept" ? "" : " unless the build replaced it"}.</p>
      <div class="buttons"><button class="btn" data-close>Close</button>
      ${from === "rebuild" ? `<button class="btn primary" data-primary data-do="rebuild">Build again</button>`
        : from === "kept" ? `<button class="btn primary" data-primary data-retry="${esc(id)}" data-retrytag="${esc(tag || "")}">Try again</button>`
        : `<button class="btn primary" data-primary data-do="disc">Pick the disc again</button>`}</div>`);
  } finally {
    installing = null;
    renderDetail();
  }
}

function onDiscProgress(p) {
  if (!$("#disc-bar") || p.id !== installing) return;
  document.querySelectorAll("ol.steps li").forEach((li) => {
    const i = +li.dataset.step;
    li.className = i < p.step ? "done" : i === p.step ? "now" : "";
    li.querySelector(".d").textContent = i < p.step ? "✓" : i === p.step ? "•" : "";
  });
  const known = p.fraction >= 0;
  $("#disc-bar").style.width = known ? Math.floor(Math.min(1, p.fraction) * 100) + "%" : "100%";
  $("#disc-bar").style.opacity = known ? "1" : ".35";
  $("#disc-text").textContent = (p.text || DISC_STEPS[p.step]) + (known && p.step !== 6 ? ` · ${Math.floor(p.fraction * 100)}%` : "");
  if (p.detail || (p.step !== 3 && p.step !== 4)) $("#disc-detail").textContent = p.detail || "";
  // The build's elapsed time and what is left (installers with build progress).
  const mmss = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
  $("#disc-time").textContent = p.step === 4 && p.elapsed != null
    ? `Elapsed ${mmss(p.elapsed)} · ${p.eta == null ? "estimating…" : `about ${Math.max(1, Math.ceil(p.eta / 60))} min left`}` : "";
}

async function play(id) {
  try {
    await invoke("play", { id });
    toast("Starting " + ov.games.find((g) => g.id === id).modName + "…");
  } catch (e) {
    if (errText(e) === "steam-setup") steamSetup(id);
    else toast(errText(e));
  }
}

function steamWarn() {
  return ov.steamRunning
    ? `<div class="note warn">Steam is running. It must close for a moment to save this, then it opens again by itself.${ov.gameMode ? " The launcher closes with it; start it again from your library." : ""}</div>`
    : "";
}

function steamSetup(id) {
  const g = ov.games.find((g) => g.id === id);
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Finish Steam setup</h1><div class="rule"></div>
    <p class="muted">On Linux the mod runs in the game's own Proton session. Ember's wrapper goes in front of ${esc(g.name)}'s launch option; it starts the mod only when the launcher asks, so the game's own Play button still starts the plain game.</p>
    ${steamWarn()}
    <div class="buttons"><button class="btn" data-close>Not now</button>
    <button class="btn primary" data-primary data-setup="${esc(id)}">${ov.steamRunning ? "Restart Steam and set up" : "Set up"}</button></div>`);
}

async function doSetup(id) {
  $("#dialog .buttons").innerHTML = `<span class="muted">Working… Steam may close and open again.</span>`;
  try {
    await invoke("steam_setup", { id, restart: true });
    closeDialog();
    toast("Steam is set up for " + ov.games.find((g) => g.id === id).modName + ".");
    await refresh();
  } catch (e) {
    closeDialog();
    toast(errText(e));
  }
}

async function addToSteam(id) {
  const g = ov.games.find((g) => g.id === id);
  let entry;
  try { entry = await invoke("steam_entry_preview", { id }); } catch (e) { toast(errText(e)); return; }
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Add ${esc(g.modName)} to Steam</h1><div class="rule"></div>
    <p class="muted">Adds its own entry to your Steam library, so it starts from Big Picture, Steam Deck Game Mode and Steam Input layouts. The normal game entry stays as it is.</p>
    <div class="rows">
      ${row("Name in Steam", entry.name)}
      ${row("Starts", entry.exe.replace(/"/g, "") + (entry.launchOptions ? " " + entry.launchOptions : ""))}
      ${row("Collection", "Ember")}
      ${row("Pictures", entry.icon ? "From the mod's own artwork" : "Steam's default (the mod has no artwork yet)")}
    </div>
    ${steamWarn()}
    <div class="buttons"><button class="btn" data-close>Not now</button>
    <button class="btn primary" data-primary data-addsteam="${esc(id)}">${ov.steamRunning ? "Restart Steam and add" : "Add"}</button></div>`);
}

function removeFromSteam(id) {
  const g = ov.games.find((g) => g.id === id);
  if (!ov.steamRunning) return doAddSteam(id, true);
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Remove ${esc(g.modName)} from Steam</h1><div class="rule"></div>
    <p class="muted">Takes its entry out of your Steam library. The game and the mod stay installed.</p>
    ${steamWarn()}
    <div class="buttons"><button class="btn" data-close>Not now</button>
    <button class="btn primary" data-primary data-unsteamyes="${esc(id)}">Restart Steam and remove</button></div>`);
}

async function doAddSteam(id, remove) {
  $("#dialog .buttons") && ($("#dialog .buttons").innerHTML = `<span class="muted">Working… Steam may close and open again.</span>`);
  try {
    await invoke(remove ? "remove_from_steam" : "add_to_steam", { id, restart: true });
    closeDialog();
    toast(remove ? "Removed from Steam." : "Added to Steam.");
    await refresh();
  } catch (e) {
    closeDialog();
    toast(errText(e));
  }
}

async function findFolder(id) {
  const dir = await T.dialog.open({ directory: true, title: "Pick the game's folder" });
  if (!dir) return;
  try { await invoke("set_folder", { id, folder: dir }); await refresh(); toast("Game folder saved."); }
  catch (e) { toast(errText(e)); }
}

async function cycleChannel(id) {
  const g = ov.games.find((g) => g.id === id);
  const i = g.channels.findIndex((c) => c.id === g.channel);
  const next = g.channels[(i + 1) % g.channels.length];
  await invoke("set_channel", { id, channel: next.id });
  delete latest[id];
  await refresh();
  checkLatest(id);
  if (g.installed) toast(`Channel is ${next.label}. Update to switch the installed build.`);
}

function options(id) {
  const g = ov.games.find((g) => g.id === id);
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Game options</h1><div class="rule"></div>
    <div class="grid">
      ${g.installed ? `<button class="btn" data-folder="mod">Open mod folder</button>` : ""}
      ${g.game || (g.disc && g.disc.gameDir) ? `<button class="btn" data-folder="game">Open game folder</button>` : ""}
      ${g.disc ? (g.installed ? `<button class="btn" data-do-dialog="disc">Use another disc…</button>` : "") : `<button class="btn" data-do-dialog="find">Change game folder</button>`}
      ${g.installed ? `<button class="btn" data-bundle="${esc(id)}">Zip new logs</button>` : ""}
      ${g.installed ? `<button class="btn" data-back="${esc(id)}">Previous version…</button>` : ""}
      ${g.installed && id === "usf4" ? `<button class="btn" data-ecfg-open="${esc(id)}">Ember settings…</button>` : ""}
      ${g.vulkan ? `<button class="btn" data-dxvk-open="${esc(id)}">Vulkan (DXVK)…</button>` : ""}
      ${g.installed ? `<button class="btn ghost" data-uninstall="${esc(id)}">${g.installed.adopted ? "Stop managing" : "Uninstall mod"}</button>` : ""}
    </div>
    <div class="buttons"><button class="btn" data-close>Back</button></div>`);
}

// Ember's own settings, changed while the game is closed. Rows come from the launcher (embercfg.rs).
let ecfg = { id: null, rows: [] };
function ecfgValue(r, v) {
  const k = r.kind;
  if (k.type === "toggle") return v ? "On" : "Off";
  if (k.type === "choice") return (k.options.find((o) => o[0] === v) || [v, String(v)])[1];
  if (k.type === "number") return k.unit === "x" ? Number(v).toFixed(2) + "x" : v + k.unit;
  return String(v);
}
function ecfgControls(r) {
  const k = r.kind, key = esc(r.key);
  const btn = (val, text, dir, off) => `<button class="link" data-ecfg="${key}" data-ecfgdir="${dir}" data-ecfgval='${esc(JSON.stringify(val))}'${off ? " disabled" : ""}>${text}</button>`;
  if (k.type === "toggle") return btn(!r.value, r.value ? "Turn off" : "Turn on", "t");
  if (k.type === "text") return `<input class="ecfg-name" maxlength="31" value="${esc(r.value)}" aria-label="${esc(r.label)}"><button class="link" data-ecfg-name="${key}">Save</button>`;
  let prev, next;
  if (k.type === "choice") {
    const i = k.options.findIndex((o) => o[0] === r.value);
    prev = i > 0 ? k.options[i - 1][0] : null;
    next = i >= 0 && i < k.options.length - 1 ? k.options[i + 1][0] : null;
  } else {
    prev = r.value - k.step >= k.min - 1e-9 ? r.value - k.step : null;
    next = r.value + k.step <= k.max + 1e-9 ? r.value + k.step : null;
  }
  return btn(prev, "‹", "p", prev === null) + btn(next, "›", "n", next === null);
}
function ecfgRender(focusKey, focusDir) {
  const g = ov.games.find((g) => g.id === ecfg.id);
  let group = "";
  const rows = ecfg.rows.map((r) => {
    const head = r.group !== group ? `<div class="row ecfg-group"><span class="k">${esc((group = r.group))}</span></div>` : "";
    return head + `<div class="row" title="${esc(r.help)}"><span class="k">${esc(r.label)}</span>${r.kind.type === "text" ? "" : `<span class="v">${esc(ecfgValue(r, r.value))}</span>`}${ecfgControls(r)}</div>`;
  }).join("");
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Ember settings</h1><div class="rule"></div>
    <p class="muted">The same settings as in the game's Ember menu. Change them with the game closed; they apply the next time it starts.</p>
    <div class="rows ecfg">${rows}</div>
    <div class="buttons"><button class="btn" data-close data-primary>Done</button></div>`);
  const f = focusKey && document.querySelector(`[data-ecfg="${CSS.escape(focusKey)}"][data-ecfgdir="${focusDir}"]:not(:disabled)`);
  if (f) f.focus();
}
async function ecfgOpen(id) {
  try { ecfg = { id, rows: await invoke("ember_settings", { id }) }; } catch (e) { return toast(errText(e)); }
  ecfgRender();
}
// One change at a time: a press while one is saving waits, and only the newest waiting one is sent.
let ecfgBusy = false, ecfgNext = null;
async function ecfgSet(key, value, dir) {
  if (ecfgBusy) { ecfgNext = [key, value, dir]; return; }
  ecfgBusy = true;
  try {
    ecfg.rows = await invoke("ember_setting_set", { id: ecfg.id, key, value });
    ecfgRender(key, dir);
  } catch (e) { toast(errText(e)); }
  ecfgBusy = false;
  if (ecfgNext) { const n = ecfgNext; ecfgNext = null; ecfgSet(...n); }
}

// SF4 Ember's Vulkan (DXVK) settings (dxvk.rs). Ember reads them when the game starts.
// waiting: what was changed here while the game ran. draft: the extra lines as typed, not saved yet.
let dxvk = { id: null, view: null, waiting: new Set(), draft: null };
let dxvkBusy = false;
const dxvkSame = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const DXVK_NEXT = `<span class="chip wait">Applies at next start</span>`;
function dxvkRow(r) {
  const v = dxvk.view;
  const off = r.key !== "enabled" && !v.enabled;
  const why = [...new Set(r.choices.map((c) => c.refused).filter(Boolean))];
  if (r.unused && !off) why.push(r.unused);
  const buttons = r.choices.map((c, i) => {
    const on = dxvkSame(c.value, r.value);
    return `<button class="opt${on ? " on" : ""}" aria-pressed="${on}" data-dxvk="${esc(r.key)}" data-dxvkval="${i}"${off || c.refused || r.unused ? " disabled" : ""}${c.refused ? ` title="${esc(c.refused)}"` : ""}>${esc(c.label)}</button>`;
  }).join("");
  return `<div class="dxvk-row${off ? " off" : ""}"><div class="dxvk-head"><span class="k">${esc(r.label)}</span>${dxvk.waiting.has(r.key) ? DXVK_NEXT : ""}</div>
    <div class="opts" role="group" aria-label="${esc(r.label)}">${buttons}</div>
    <div class="help">${esc(r.help)}</div>${why.map((w) => `<div class="help why">${esc(w)}</div>`).join("")}</div>`;
}
function dxvkRender(focus) {
  const g = ov.games.find((g) => g.id === dxvk.id), v = dxvk.view, x = v.extra;
  const scroll = $("#dialog").scrollTop;
  const groups = [];
  for (const r of v.rows) {
    if (!groups.length || groups[groups.length - 1].name !== r.group) groups.push({ name: r.group, rows: [] });
    groups[groups.length - 1].rows.push(r);
  }
  const notes = [];
  if (v.enabled && v.last) notes.push(v.last.inUse
    ? `<div class="note">Last start (${esc(v.last.at)}): drawn with ${esc(v.last.text)}.</div>`
    : `<div class="note warn">Last start (${esc(v.last.at)}): ${esc(v.last.text)}</div>`);
  if (v.running) notes.push(`<div class="note warn">The game is running. Changes are saved and apply at the next start. Do not change settings in the game's own menu before you close it: Ember then saves its own copy over these.</div>`);
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Vulkan (DXVK)</h1><div class="rule"></div>
    <p class="muted">The same settings as in Ember's menu under Settings, System. Changes apply the next time the game starts.</p>
    ${notes.join("")}
    ${groups.map((gr) => `${gr.name ? `<div class="dxvk-group">${esc(gr.name)}</div>` : ""}<div class="rows">${gr.rows.map(dxvkRow).join("")}</div>
      ${gr.name || v.enabled ? "" : `<p class="muted">Turn on DXVK to change the settings below.</p>`}`).join("")}
    <div class="dxvk-group">Advanced extra lines</div>
    <div class="dxvk-extra"><label class="help" for="dxvk-extra">Your own dxvk.conf lines, one option per line. They win over everything above, also over what Ember does not keep. Leave empty unless a guide tells you an option you need.</label>
      ${x.error ? `<div class="note warn">${esc(x.error)}</div>` : `<textarea id="dxvk-extra" rows="5" spellcheck="false">${esc(dxvk.draft ?? x.text)}</textarea>
      <div class="dxvk-head"><button class="btn small" data-dxvk-extra>Save lines</button>${dxvk.waiting.has("extra") ? DXVK_NEXT : ""}</div>`}
      <div class="help">${esc(x.path)}</div></div>
    <div class="buttons"><button class="btn" data-dxvk-done data-primary>Done</button></div>`, dxvkClose);
  $("#dialog").scrollTop = scroll;
  const area = $("#dxvk-extra");
  if (area) area.addEventListener("input", () => { dxvk.draft = area.value; });
  const f = focus && $(`#dialog ${focus}`);
  if (f) f.focus({ preventScroll: true });
  else if (!focus) { $("#dialog").scrollTop = 0; $("#dialog [data-dxvk]").focus({ preventScroll: true }); }
}
// Lines typed and not saved are not dropped without asking.
function dxvkClose() {
  if (dxvk.draft === null || dxvk.draft === dxvk.view.extra.text) return closeDialog();
  openDialog(`<h1>Save your extra lines?</h1><div class="rule"></div><p class="muted">You changed the extra DXVK lines and did not save them.</p>
    <div class="buttons"><button class="btn ghost" data-dxvk-drop>Do not save</button><button class="btn primary" data-primary data-dxvk-extra="close">Save lines</button></div>`, () => dxvkRender());
}
async function dxvkOpen(id) {
  let view;
  try { view = await invoke("dxvk_settings", { id }); } catch (e) { return toast(errText(e)); }
  dxvk = { id, view, waiting: view.running && dxvk.id === id ? dxvk.waiting : new Set(), draft: null };
  dxvkRender();
}
// One save at a time; what it returns is what the file holds now.
async function dxvkSave(what, focus, cmd, args) {
  if (dxvkBusy) return false;
  dxvkBusy = true;
  const id = dxvk.id;
  try {
    const view = await invoke(cmd, { id, ...args });
    if (what === "extra") dxvk.draft = null;
    dxvk.view = view;
    if (view.running) dxvk.waiting.add(what); else dxvk.waiting.clear();
    if ($("#dialog [data-dxvk]")) dxvkRender(focus);  // not when it was closed meanwhile
    return true;
  } catch (e) { toast(errText(e)); return false; } finally { dxvkBusy = false; }
}
function dxvkSet(key, i) {
  const c = dxvk.view.rows.find((r) => r.key === key).choices[i];
  return dxvkSave(key, `[data-dxvk="${key}"][data-dxvkval="${i}"]`, "dxvk_setting_set", { key, value: c.value });
}
async function dxvkSaveExtra(close) {
  const ok = await dxvkSave("extra", "[data-dxvk-extra]", "dxvk_extra_set", { text: dxvk.draft ?? dxvk.view.extra.text, was: dxvk.view.extra.text });
  if (ok) { toast(dxvk.view.running ? "Lines saved. They apply at the next start." : "Lines saved."); if (close) closeDialog(); }
}

// Back to the release before the installed one, same channel: for an update that broke something.
async function goBack(id) {
  const g = ov.games.find((g) => g.id === id);
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Previous version</h1><div class="rule"></div><p class="muted">Looking on GitHub…</p>`);
  let r;
  try { r = await invoke("previous_release", { id }); } catch (e) { closeDialog(); return toast(errText(e)); }
  if (!r) return openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Previous version</h1><div class="rule"></div>
    <p class="muted">GitHub lists no ${esc(channelLabel(g))} release before ${esc(g.installed.tag)}.</p>
    <div class="buttons"><button class="btn" data-close data-primary>Back</button></div>`);
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Go back to ${esc(r.tag)}?</h1><div class="rule"></div>
    <p>You have ${esc(g.installed.tag)}. ${esc(r.tag)} is the ${esc(channelLabel(g))} release before it${r.published ? `, from ${esc(r.published.slice(0, 10))}` : ""}.</p>
    <p class="muted">Its files replace the mod's; your settings, replays and logs stay. Update brings the newest back.</p>
    <div class="note notes-box">${esc(r.notes || "No notes on this release.")}</div>
    <div class="buttons"><button class="btn" data-close>Keep ${esc(g.installed.tag)}</button>
    <button class="btn primary" data-primary data-back-yes="${esc(id)}" data-backtag="${esc(r.tag)}">Install ${esc(r.tag)}</button></div>`);
}

function notes(id) {
  const l = latest[id];
  if (!l || !l.release) return;
  const r = l.release;
  openDialog(`<span class="eyebrow">${esc(r.tag)}</span><h1>${esc(r.title)}</h1><div class="rule"></div>
    <div class="note notes-box">${esc(r.notes || "No notes on this release.")}</div>
    <div class="buttons"><button class="btn ghost" data-page="${esc(r.page)}">Open release page</button><button class="btn" data-close>Back</button></div>`);
}

async function uninstall(id) {
  const g = ov.games.find((g) => g.id === id);
  if (g.installed && g.installed.adopted) return openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Stop managing ${esc(g.modName)}?</h1><div class="rule"></div>
    <p class="muted">The launcher forgets this copy and stops updating it. The folder stays as it is; remove it with its own uninstaller if you want it gone.</p>
    <div class="buttons"><button class="btn" data-close data-primary>Keep managing</button><button class="btn ghost" data-uninstall-yes="${esc(id)}">Stop managing</button></div>`);
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Uninstall ${esc(g.modName)}?</h1><div class="rule"></div>
    <p class="muted">${g.disc
      ? "Its folder is removed: the game built from your disc and the copy of your disc's data in it. Your save and the game's settings are kept in the launcher's saves folder first. Your disc is not touched."
      : "Its folder is removed. The game itself and the mod's settings in your user folder stay."}</p>
    <div class="buttons"><button class="btn" data-close data-primary>Keep it</button><button class="btn ghost" data-uninstall-yes="${esc(id)}">Uninstall</button></div>`);
}

async function adopt(id, index, quiet) {
  const g = ov.games.find((g) => g.id === id);
  const c = g.existing[index];
  if (!c) return;
  try {
    const rec = await invoke("adopt_mod", { id, dir: c.dir });
    if (!quiet) toast(`${g.modName} ${rec.tag === "unknown" ? "" : rec.tag + " "}is now managed by the launcher.`);
  } catch (e) { toast(errText(e)); }
  await refresh();
  checkLatest(id);
}

async function checkFiles(id) {
  const g = ov.games.find((g) => g.id === id);
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Checking ${esc(g.modName)}</h1><div class="rule"></div>
    <div class="muted">Finding which release this copy is, then comparing every file with it…</div>
    <div class="buttons"><button class="btn" data-close>Close</button></div>`);
  let r;
  try { r = await invoke("check_mod", { id }); }
  catch (e) {
    openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Could not check</h1><div class="rule"></div>
      <div class="note err">${esc(errText(e))}</div><div class="buttons"><button class="btn" data-close data-primary>Close</button></div>`);
    return;
  }
  await refresh();
  const repair = `<button class="btn primary" data-primary data-repair="${esc(id)}">Repair</button>`;
  if (!r.check) {
    openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>No release matches this copy</h1><div class="rule"></div>
      <p class="muted">It may be a test build or changed by hand. Repair installs the newest ${esc(channelLabel(g))} release over it and keeps your settings and logs.</p>
      <div class="buttons"><button class="btn" data-close>Leave it</button>${repair}</div>`);
    return;
  }
  const c = r.check;
  if (!c.missing.length && !c.changed.length) {
    openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>All files are fine</h1><div class="rule"></div>
      <p class="muted">All ${c.files} files are the ones in ${esc(r.tag)}.</p>
      <div class="buttons"><button class="btn primary" data-primary data-close>Done</button></div>`);
    return;
  }
  const list = [...c.missing.map((f) => "Missing · " + f), ...c.changed.map((f) => "Changed · " + f)];
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>${list.length} of ${c.files} files differ from ${esc(r.tag)}</h1><div class="rule"></div>
    <div class="note notes-box">${list.slice(0, 12).map(esc).join("<br>")}${list.length > 12 ? "<br>… and " + (list.length - 12) + " more" : ""}</div>
    <p class="muted">Repair installs the newest ${esc(channelLabel(g))} release over this copy. Your settings and logs stay.</p>
    <div class="buttons"><button class="btn" data-close>Leave it</button>${repair}</div>`);
}

async function firstRun() {
  const found = ov.games.filter((g) => g.game);
  const picks = new Set(found.filter((g) => !g.installed && (g.existing.length || ov.platform !== "linux" || g.prefixReady)).map((g) => g.id));
  const label = () => {
    const take = [...picks].filter((id) => ov.games.find((g) => g.id === id).existing.length).length;
    const add = picks.size - take;
    const parts = [];
    if (add) parts.push(`Install ${add} mod${add === 1 ? "" : "s"}`);
    if (take) parts.push(`${add ? "take over" : "Take over"} ${take}`);
    return parts.join(", ") || "Install";
  };
  const draw = () => openDialog(`
    <span class="eyebrow">Welcome</span>
    <h1>We found ${found.length} of your ${ov.games.filter((g) => !g.disc).length} games</h1><div class="rule"></div>
    <p class="muted">Pick which Ember mods to set up. A mod that is already on this PC is taken over: the launcher updates that copy instead of installing a second one. You can change this later in the Library.</p>
    <div class="stack">
    ${ov.games.map((g) => {
      const can = g.game && !g.installed;
      const chip = g.disc ? `<span class="chip">${g.installed ? "Already set up" : "From your own disc · in the Library"}</span>`
        : !g.game ? `<span class="chip bad">Not found</span>` : g.installed ? `<span class="chip wait">Already set up</span>`
        : g.existing.length ? `<span class="chip wait">Installed · ${esc(copyVersion(g.existing[0]))}</span>`
        : `<span class="chip ok">Found${g.versionLabel ? " · " + esc(g.versionLabel) : ""}</span>`;
      const where = g.disc ? "Built on this PC from your disc" : g.existing.length && !g.installed ? "Mod in " + g.existing[0].dir : g.game ? g.game.dir : "Not in any Steam library";
      return `<button class="pick ${picks.has(g.id) ? "on" : ""}" data-pick="${esc(g.id)}" ${can ? "" : "disabled"}>
        <span class="box" aria-hidden="true">${picks.has(g.id) ? "✓" : ""}</span>
        <span class="txt"><span>${esc(g.name)}</span><span class="where">${esc(where)}</span></span>${chip}</button>`;
    }).join("")}</div>
    <div class="buttons"><button class="btn" data-close>Skip for now</button>
    <button class="btn primary" data-primary data-installpicks ${picks.size ? "" : "disabled"}>${esc(label())}</button></div>`);
  firstRun.picks = picks;
  firstRun.draw = draw;
  draw();
}

// ---- logs page ----

let logsView = {};

async function renderLogs() {
  const v = await invoke("logs_view");
  logsView = v;
  const counts = Object.fromEntries(v.found);
  $("#logs-games").innerHTML = ov.games.map((g) => `<div class="card"><span class="nm">${esc(g.name)}</span>
    <span class="muted">${counts[g.id] ? counts[g.id] + " log file" + (counts[g.id] === 1 ? "" : "s") : "No logs yet"}</span>
    <button class="btn small" data-pccheck="${esc(g.id)}">PC check</button>
    <button class="btn small" data-bundle="${esc(g.id)}" ${counts[g.id] ? "" : "disabled"}>Zip new logs</button></div>`).join("");
  const line = (b) => `<div class="row"><span class="k">${esc(b.games.join(", "))}</span>
    <span class="v">${esc(b.file)} · ${b.parts} file${b.parts === 1 ? "" : "s"} · ${(b.size / 1024).toFixed(0)} KB</span>
    ${b.sent ? (b.code ? `<span class="code">${esc(b.code)}</span>` : "") : `<button class="link" data-send="${esc(b.file)}" ${ov.reportsConfigured ? "" : "disabled"}>Send</button>`}</div>`;
  $("#outbox").innerHTML = v.outbox.length ? v.outbox.map(line).join("") : `<div class="row"><span class="v muted">Nothing waiting.</span></div>`;
  $("#sent").innerHTML = v.sent.length ? v.sent.slice(0, 20).map(line).join("") : `<div class="row"><span class="v muted">Nothing sent yet.</span></div>`;
  $("#logs-note").innerHTML = ov.reportsConfigured ? "" :
    `<div class="note warn">Sending is not set up yet. Bundles are saved in the logs folder; attach one to a bug report by hand for now.</div>`;
}

async function bundle(ids) {
  try {
    const b = await invoke("make_log_bundle", { ids });
    toast(b ? `Zipped ${b.parts} new log file${b.parts === 1 ? "" : "s"}: ${b.file}` : "No new logs since the last bundle you sent.");
  } catch (e) { toast(errText(e)); }
  if ($("#view-logs").classList.contains("on")) renderLogs();
}

// Crash notice: a game wrote a new crash dump since the player was last asked. Asked once per crash.
let crashAsking = false;
async function crashCheck() {
  if (crashAsking || dialogBack) return;
  let list = [];
  try { list = await invoke("crash_check"); } catch (_) { return; }
  const c = list[0];
  if (!c) return;
  crashAsking = true;
  const when = new Date(c.at * 1000).toLocaleString([], { weekday: "short", hour: "2-digit", minute: "2-digit" });
  openDialog(`
    <span class="eyebrow">${esc(c.name)}</span>
    <h1>The game crashed</h1><div class="rule"></div>
    <p>${esc(c.name)} crashed (${esc(when)}). Its logs and the small crash report help the Ember developers find out why.</p>
    <p class="muted">You see what goes before anything is sent. No names or addresses are in it.</p>
    <div class="buttons"><button class="btn" data-crash="later" data-crashid="${esc(c.id)}" data-crashat="${c.at}">Not now</button>
    <button class="btn primary" data-primary data-crash="send" data-crashid="${esc(c.id)}" data-crashat="${c.at}">Send the logs…</button></div>`,
    () => crashAnswer(c.id, c.at, false));
}

async function crashAnswer(id, at, sendIt) {
  try { await invoke("crash_ack", { id, at }); } catch (_) { /* asked again next time */ }
  crashAsking = false;
  closeDialog();
  if (!sendIt) return;
  let b = null;
  try { b = await invoke("make_log_bundle", { ids: [id] }); } catch (e) { return toast(errText(e)); }
  if (!b) return toast("No new logs since the last bundle you sent.");
  await renderLogs();
  send(b.file);
}
setInterval(crashCheck, 15000);
window.addEventListener("focus", crashCheck);

// PC check: what is found on this PC for a game, shown in full before anything is sent.
async function pcCheck(id) {
  openDialog(`<span class="eyebrow">PC check</span><h1>Checking this PC…</h1><div class="rule"></div>`);
  let v;
  try { v = await invoke("pc_check", { id }); } catch (e) { closeDialog(); return toast(errText(e)); }
  const tag = { Problem: "Problem", Check: "Check", Ok: "OK" };
  const items = v.findings.filter((f) => f.level !== "Ok");
  const game = id ? ` data-pcgame="${esc(id)}"` : "";
  const fixBtn = (f) => f.action
    ? `<div class="buttons"><button class="btn small" data-pcfix="${esc(f.action)}"${game}>${f.action === "check-files" ? "Check files" : "Fix"}</button></div>` : "";
  const list = items.length ? items.map((f) => `<div class="note ${f.level === "Problem" ? "err" : "warn"} stacked">
      <p><b>${tag[f.level]}</b> · ${esc(f.area)}: ${esc(f.text)}</p>${f.fix ? `<p class="muted">${esc(f.fix)}</p>` : ""}${fixBtn(f)}</div>`).join("")
    : `<div class="note">Nothing to fix was found.</div>`;
  // Fix all leaves out what a player may use on purpose: those are fixed one at a time.
  const optional = new Set(["gamebar-history-off", "gamebar-capture-off"]);
  const fixable = items.filter((f) => f.action && f.action !== "check-files" && !optional.has(f.action));
  const undo = (v.undo || []).length ? `<span class="eyebrow">Changed by the launcher</span><div class="rows">${v.undo.map((a) => `
      <div class="row"><span class="v">${esc(a.label)}</span><button class="btn small" data-pcundo="${esc(a.id)}"${game}>Undo</button></div>`).join("")}</div>` : "";
  openDialog(`
    <span class="eyebrow">PC check</span>
    <h1>${items.length ? items.length + " thing" + (items.length === 1 ? "" : "s") + " to look at" : "All clear"}</h1><div class="rule"></div>
    ${list}
    ${undo}
    <details><summary class="muted">Everything it read (this text goes with your logs)</summary><pre class="notes-box">${esc(v.text)}</pre></details>
    <div class="buttons"><button class="btn" data-copy="${esc(v.text)}">Copy</button>
    ${fixable.length > 1 ? `<button class="btn" data-pcfixall="${esc(fixable.map((f) => f.action).join("|"))}"${game}>Fix all ${fixable.length}</button>` : ""}
    <button class="btn primary" data-primary data-close>Done</button></div>`);
}

// Fix buttons: each change is made by the launcher and can be undone from the same dialog.
async function pcFix(id, fixes) {
  const done = [], failed = [];
  for (const fix of fixes) {
    try { done.push(await invoke("pc_fix", { id, fix })); } catch (e) { failed.push(errText(e)); }
  }
  toast([...done, ...failed].join(" ") || "Nothing to change.");
  await pcCheck(id);
}

async function pcUndo(id, fix) {
  try { toast(await invoke("pc_undo", { id, fix })); } catch (e) { toast(errText(e)); }
  await pcCheck(id);
}

// Send asks first: what goes, an optional note, and who reads it. Then it shows the report code.
function send(file) {
  const b = (logsView.outbox || []).find((x) => x.file === file);
  if (!b) return;
  openDialog(`
    <span class="eyebrow">Send logs</span>
    <h1>Send to the Ember developers</h1><div class="rule"></div>
    <div class="rows"><div class="row"><span class="k">Games</span><span class="v">${esc(b.games.join(", "))}</span></div>
    <div class="row"><span class="k">Files</span><span class="v">${b.parts} file${b.parts === 1 ? "" : "s"} · ${(b.size / 1024).toFixed(0)} KB</span></div>
    ${b.pcCheck ? `<div class="row"><span class="k">PC check</span><span class="v">included: PC, monitors, game settings (no names or addresses)</span></div>` : ""}</div>
    <label class="field"><span>What went wrong? (optional)</span>
    <textarea id="send-note" maxlength="1000" rows="4" placeholder="For example: the game froze on stage select after a rematch."></textarea></label>
    <div class="muted">Your account name is taken out of file paths. Logs are kept 90 days and read only by the Ember developers.</div>
    <div class="buttons"><button class="btn" data-close>Cancel</button>
    <button class="btn primary" data-primary data-sendyes="${esc(file)}">Send</button></div>`);
}

async function sendNow(file) {
  const note = ($("#send-note") || {}).value || "";
  const btn = $("#dialog [data-sendyes]");
  if (btn) { btn.disabled = true; btn.textContent = "Sending…"; }
  try {
    const code = await invoke("send_log_bundle", { file, note });
    openDialog(`
      <span class="eyebrow">Sent</span>
      <h1>Your report code</h1><div class="rule"></div>
      <div class="report-code">${esc(code || "sent")}</div>
      <div class="muted">Paste this code in the Ember Discord's #support channel so the developers can find your logs.</div>
      <div class="buttons"><button class="btn" data-copy="${esc(code)}">Copy code</button>
      <button class="btn primary" data-primary data-close>Done</button></div>`);
  } catch (e) {
    closeDialog();
    toast(errText(e));
  }
  renderLogs();
}

// ---- settings page ----

let appVersion = "";
if (T.app) T.app.getVersion().then((v) => { appVersion = v; }, () => {});

function renderSettings() {
  $("#settings-rows").innerHTML = [
    row("Steam", ov.steam || "Not found"),
    row("Catalog", ov.catalogSource === "online" ? "Newest, from the launcher's repo" : ov.catalogSource === "saved" ? "Last one fetched (offline)" : ov.catalogSource === "file" ? "A local file (EMBER_GAMES_CATALOG)" : "The copy built into this launcher"),
    row("Launcher data", "Mods, downloads and logs", "Open", 'data-folder-global="data"'),
    ...(ov.keepInTray == null ? [] : [row("Closing the window",
      ov.keepInTray ? "Keeps the launcher in the tray (it uses almost no memory there)" : "Quits the launcher",
      ov.keepInTray ? "Quit instead" : "Keep in the tray", `data-tray="${ov.keepInTray ? "off" : "on"}"`)]),
    ...(ov.deckLayout == null ? [] : [row("Steam Deck back buttons",
      ov.deckLayout.length
        ? "L4 = LB, L5 = LT, R4 = RB, R5 = RT in " + ov.deckLayout.map((id) => ov.games.find((g) => g.id === id)?.name || id).join(", ")
        : "Not set: L4, L5, R4 and R5 do nothing in Steam's default layout",
      ov.deckLayout.length ? "Remove…" : "Set up…", `data-deck="${ov.deckLayout.length ? "off" : "on"}"`)]),
    row("Version", "Ember Games Launcher " + (appVersion || "")),
  ].join("");
}

// Steam Deck: Ember's back-button layout in Steam, for every Ember game found.
function deckLayout(on) {
  openDialog(`<span class="eyebrow">Steam Deck</span><h1>${on ? "Set up the back buttons" : "Remove the back buttons"}</h1><div class="rule"></div>
    ${on
      ? `<p class="muted">Steam's Gamepad layout with the back buttons added: L4 = LB, L5 = LT, R4 = RB, R5 = RT. In USF4's default buttons that is 3P, 3K, HP and HK; change what the buttons do in each game's own button settings.</p>
         <p class="muted">It is set for each Ember game found, except games where you already picked a layout in Steam. You can change it any time in Steam: the game → Controller settings.</p>`
      : `<p class="muted">The games go back to Steam's default layout. Layouts you picked yourself are not touched.</p>`}
    ${ov.steamRunning ? `<div class="note warn">Steam reads controller layouts when it starts, so it restarts after this.${ov.gameMode ? " In Game Mode the launcher closes with it; start it again from your library." : ""}</div>` : ""}
    <div class="buttons"><button class="btn" data-close>Not now</button>
    <button class="btn primary" data-primary data-deckyes="${on ? "on" : "off"}">${ov.steamRunning ? "Restart Steam and " + (on ? "set up" : "remove") : on ? "Set up" : "Remove"}</button></div>`);
}

async function deckLayoutDo(on) {
  $("#dialog .buttons").innerHTML = `<span class="muted">Working… Steam closes and opens again.</span>`;
  try {
    const n = await invoke("deck_layout", { on });
    closeDialog();
    toast(on ? (n ? "Back buttons set." : "Every game already had a layout you picked; nothing changed.") : "Back buttons removed.");
  } catch (e) {
    closeDialog();
    toast(errText(e));
  }
  await refresh();
  renderSettings();
}

// ---- public rooms ----
// The rooms Ember's bridge lists for one game (rooms.rs), refreshed every 20 s while the tab is shown
// and the window has focus. Room and host names are players' own words: they only go in as text.

const ROOMS_EVERY = 20_000;
const AREA_ORDER = ["naw", "nac", "nae", "cam", "sam", "euw", "eue", "mea", "sas", "eas", "sea", "oce"];
const rooms = {
  game: null,       // the game shown
  view: null,       // the last answer for that game: { list, error, handler }
  list: null,       // the last list that came (kept when a refresh fails)
  listGame: null,   // the game that list is of
  gotAt: 0,         // Date.now() when that list came
  skew: 0,          // bridge clock minus this PC's clock, in seconds
  triedAt: 0,       // Date.now() when the last look finished
  loading: false,
  area: "",         // "" = all areas
  openOnly: false,
  drawn: null,      // what the cards on screen were drawn from (unchanged: only the ages change)
};

function el(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}
function elButton(cls, text, data) {
  const b = el("button", cls, text);
  b.type = "button";
  for (const [k, v] of Object.entries(data || {})) b.dataset[k] = v;
  return b;
}

const roomsOn = () => $("#view-rooms").classList.contains("on");
const roomGames = () => (ov ? ov.games.filter((g) => g.rooms) : []);
// The mod is on this PC: installed by the launcher, or a copy it found.
const hasMod = (g) => !!(g.installed || (g.existing && g.existing.length));
const roomsGame = () => roomGames().find((g) => g.id === rooms.game);

function roomAge(seconds) {
  const minutes = Math.max(1, Math.floor(seconds / 60));
  return minutes < 60 ? minutes + " min" : Math.floor(minutes / 60) + " h";
}
const bridgeNow = () => Math.floor(Date.now() / 1000) + rooms.skew;

// The game shown stays while it lists rooms; else the Library's, an installed one, or the first.
function roomsPickGame() {
  const list = roomGames();
  if (list.some((g) => g.id === rooms.game)) return;
  const lib = list.find((g) => g.id === sel);
  const id = (lib || list.find(hasMod) || list[0] || {}).id || null;
  if (rooms.game === null) rooms.game = id;
  else roomsSetGame(id);  // the shown game left the list: nothing of its list may stay on screen
}

function roomsGameButtons() {
  const box = $("#rooms-games");
  box.replaceChildren(...roomGames().map((g) => {
    const b = elButton("btn small room-filter", g.name, { roomsGame: g.id });
    b.setAttribute("aria-pressed", String(g.id === rooms.game));
    b.append(el("span", "chip " + (hasMod(g) ? "ok" : ""), hasMod(g) ? "Installed" : "Not installed"));
    return b;
  }));
}

function roomsAreaButtons(list) {
  const seen = new Set(list.map((r) => r.area).filter(Boolean));
  if (rooms.area) seen.add(rooms.area);
  const names = Object.fromEntries(list.filter((r) => r.area).map((r) => [r.area, r.place]));
  const all = elButton("btn small room-filter", "All areas", { roomsArea: "" });
  const buttons = [all, ...AREA_ORDER.filter((a) => seen.has(a)).map((a) => elButton("btn small room-filter", names[a] || a, { roomsArea: a }))];
  buttons.forEach((b) => b.setAttribute("aria-pressed", String(b.dataset.roomsArea === rooms.area)));
  $("#rooms-areas").replaceChildren(...buttons);
  $("#rooms-open-only").setAttribute("aria-pressed", String(rooms.openOnly));
}

// What Join can do for this game here, said once above the cards. "unknown" until the first answer
// says whether Windows knows the game's room links: no note then, and no Join yet.
function roomsJoinMode(g) {
  if (!hasMod(g)) return "missing";
  if (ov.platform === "linux") return "linux";
  if (!rooms.view || rooms.view.handler == null) return "unknown";
  return rooms.view.handler ? "open" : "nohandler";
}

function roomsNote(g) {
  const box = $("#rooms-note");
  const mode = roomsJoinMode(g);
  if (mode === "open" || mode === "unknown") return box.replaceChildren();
  const note = el("div", "note warn stacked");
  const say = {
    missing: `${g.modName} is not installed, so you cannot join from here yet. Install it in the Library; until then Copy link gives you a room's link to share.`,
    linux: `On Linux ${g.modName} runs inside Steam's Proton, and a room link cannot be handed to it from here. Copy a room's link, start ${g.modName} with Play in the Library, and paste the link in ${g.modName} under Online play, Public rooms.`,
    nohandler: `${g.modName} has not set up room links on this PC yet, so Join cannot open it. Start ${g.modName} once with Play in the Library, then come back. Until then, Copy a room's link and paste it in ${g.modName} under Online play, Public rooms.`,
  }[mode];
  note.append(el("p", "", say));
  if (mode === "missing") {
    const btns = el("div", "buttons");
    btns.append(elButton("btn small", "Go to Library", { roomsLibrary: g.id }));
    note.append(btns);
  }
  box.replaceChildren(note);
}

function roomCard(g, r, canJoin) {
  const card = el("article", "room-card" + (r.open ? "" : " dimmed"));
  card.setAttribute("aria-label", r.name);
  const head = el("div", "room-head");
  const titles = el("div", "room-titles");
  titles.append(el("h3", "room-name", r.name));
  const meta = [r.host, r.place].filter(Boolean).join(" · ");
  if (meta) titles.append(el("p", "room-meta", meta));
  const seats = el("div", "room-seats");
  if (r.capacity > 0) {
    seats.setAttribute("aria-label", `${r.members} of ${r.capacity} seats taken`);
    seats.append(el("span", "room-count", `${r.members}/${r.capacity}`));
    const bar = el("span", "room-bar");
    const fill = el("span");
    fill.style.width = Math.min(100, Math.round((100 * r.members) / r.capacity)) + "%";
    bar.append(fill);
    seats.append(bar);
  } else {
    // Capacity 0: the room has no seat limit.
    seats.setAttribute("aria-label", `${r.members} in the room, no seat limit`);
    seats.append(el("span", "room-count", `${r.members} in`), el("span", "muted", "no limit"));
  }
  head.append(titles, seats);

  const chips = el("div", "room-chips");
  if (r.kind !== "Classic") chips.append(el("span", "chip wait", r.kind));
  r.rules.forEach((t) => chips.append(el("span", "chip", t)));
  if (r.tablesPlaying > 0) chips.append(el("span", "chip ok", r.tablesPlaying === 1 ? "1 table playing" : `${r.tablesPlaying} tables playing`));
  if (r.wiredOnly) chips.append(el("span", "chip", "Wired only"));
  if (r.locked) chips.append(el("span", "chip bad", "Locked"));
  else if (r.full) chips.append(el("span", "chip bad", "Full"));

  const foot = el("div", "room-foot");
  if (r.createdAt) {
    const age = el("span", "muted room-age", "Open for " + roomAge(Math.max(0, bridgeNow() - r.createdAt)));
    age.dataset.created = String(r.createdAt);
    foot.append(age);
  }
  foot.append(el("span", "grow"));
  foot.append(elButton("btn", "Copy link", { roomCopy: r.id }));
  if (r.open && canJoin) foot.append(elButton("btn primary", "Join", { roomJoin: r.id }));
  card.append(head, chips, foot);
  return card;
}

function roomsMessage(title, detail) {
  const n = el("div", "room-card message");
  n.append(el("b", "", title));
  if (detail) n.append(el("p", "muted", detail));
  return n;
}

function roomsAgeText() {
  if (!rooms.gotAt) return "";
  const s = Math.max(0, Math.round((Date.now() - rooms.gotAt) / 1000));
  return "Updated " + (s < 60 ? s + " s" : roomAge(s)) + " ago";
}

// Refresh says when a look is on its way (pressing it then does nothing). It stays enabled so a
// gamepad keeps its focus.
function roomsBusy() {
  const b = $("#rooms-refresh");
  b.textContent = rooms.loading ? "Refreshing…" : "Refresh";
  b.setAttribute("aria-busy", String(rooms.loading));
}

function roomsAges() {
  $("#rooms-age").textContent = roomsAgeText();
  for (const n of document.querySelectorAll("#rooms-list .room-age")) {
    const t = "Open for " + roomAge(Math.max(0, bridgeNow() - Number(n.dataset.created)));
    if (n.textContent !== t) n.textContent = t;
  }
}

// The control that has the focus in the Rooms tab, as a selector that finds it again once redrawn.
function roomsFocusKey() {
  const a = document.activeElement;
  if (!a || !$("#view-rooms").contains(a)) return null;
  if (a.id) return "#" + CSS.escape(a.id);
  for (const k of ["roomsGame", "roomsArea", "roomJoin", "roomCopy", "roomsLibrary"]) {
    if (a.dataset[k] !== undefined) return `[data-${k.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase())}="${CSS.escape(a.dataset[k])}"]`;
  }
  return "";
}

// Where the focus was in the room list: the room and its card's place, to find again once redrawn.
function roomsFocusSpot() {
  const a = document.activeElement;
  const card = a && a.closest && a.closest("#rooms-list .room-card");
  if (!card) return null;
  const cards = [...document.querySelectorAll("#rooms-list .room-card")];
  return { room: a.dataset.roomJoin || a.dataset.roomCopy || null, join: !!a.dataset.roomJoin, index: cards.indexOf(card) };
}

// After a redraw the focus stays on the same control; when it is gone (a room filled up or closed,
// an area left the list), on the nearest one: the same room's other button, the card at the same
// place, the chosen area, then Refresh. So a gamepad press never lands on another room by surprise.
function renderRooms() {
  const focus = roomsFocusKey();
  const spot = roomsFocusSpot();
  drawRooms();
  if (focus === null) return;
  const q = (s) => document.querySelector("#view-rooms " + s);
  let again = focus && q(focus);
  if (!again && spot) {
    if (spot.room) again = q(`[data-room-join="${CSS.escape(spot.room)}"]`) || q(`[data-room-copy="${CSS.escape(spot.room)}"]`);
    const cards = document.querySelectorAll("#rooms-list .room-card");
    const card = !again && cards.length ? cards[Math.min(spot.index, cards.length - 1)] : null;
    if (card) again = (spot.join && card.querySelector("[data-room-join]")) || card.querySelector("button");
  }
  if (!again && focus.startsWith("[data-rooms-area")) again = q('#rooms-areas [aria-pressed="true"]') || q("#rooms-areas button");
  if (!again && focus.startsWith("[data-rooms-game")) again = q('#rooms-games [aria-pressed="true"]') || q("#rooms-games button");
  again = again || $("#rooms-refresh");
  if (again !== document.activeElement) again.focus();
}

function drawRooms() {
  const g = roomsGame();
  roomsGameButtons();
  const box = $("#rooms-list");
  if (!g) {
    box.replaceChildren(roomsMessage("No game in the catalog lists public rooms."));
    return;
  }
  roomsNote(g);
  const err = rooms.view && rooms.view.error;
  // Only a list of this game: never another game's rooms under this game's name.
  const list = rooms.list && rooms.listGame === g.id ? rooms.list.rooms : null;
  roomsAreaButtons(list || []);
  // Same list, same filters, same note: keep the cards (and the focus on them), only the ages move.
  const key = JSON.stringify([g.id, list, rooms.area, rooms.openOnly, roomsJoinMode(g), !!err, !list && rooms.loading]);
  if (key === rooms.drawn) return roomsAges();
  rooms.drawn = key;
  const players = (list || []).reduce((n, r) => n + r.members, 0);
  $("#rooms-summary").textContent = !list ? "" : (list.length === 0 ? "No rooms open" :
    `${list.length} room${list.length === 1 ? "" : "s"}, ${players} player${players === 1 ? "" : "s"}`) +
    (err ? `. Could not refresh (${err}); showing the last list.` : "") +
    (rooms.list.dropped ? ` ${rooms.list.dropped} more room${rooms.list.dropped === 1 ? "" : "s"} could not be shown.` : "");
  if (!list) {
    box.replaceChildren(roomsMessage(rooms.loading ? "Looking for rooms…" : "The room list is not available right now.",
      err ? `${err[0].toUpperCase()}${err.slice(1)}. Try again in a minute, or look in ${g.modName} under Online play, Public rooms.` : ""));
  } else {
    const shown = list.filter((r) => (!rooms.area || r.area === rooms.area) && (!rooms.openOnly || r.open));
    const canJoin = roomsJoinMode(g) === "open";
    if (!list.length) box.replaceChildren(roomsMessage("No public rooms are open right now.", `Open one in ${g.modName}: Online play, Public rooms, Create room. It shows here as soon as you are in it.`));
    else if (!shown.length) box.replaceChildren(roomsMessage("No rooms match these filters.", "Choose All areas, or turn off Open seats only."));
    else box.replaceChildren(...shown.map((r) => roomCard(g, r, canJoin)));
  }
  roomsAges();
}

async function roomsLoad() {
  const id = rooms.game;
  if (!id || rooms.loading) return;
  rooms.loading = true;
  roomsBusy();
  roomsAges();
  let v;
  try { v = await invoke("public_rooms", { game: id }); }
  catch (e) { v = { list: null, error: errText(e), handler: rooms.view ? rooms.view.handler : null }; }
  rooms.loading = false;
  roomsBusy();
  rooms.triedAt = Date.now();
  if (id !== rooms.game) return roomsLoad();  // the player chose another game while it was on its way
  rooms.view = v;
  if (v.list) {
    rooms.list = v.list;
    rooms.listGame = id;
    rooms.gotAt = Date.now();
    rooms.skew = v.list.listedAt ? v.list.listedAt - Math.floor(rooms.gotAt / 1000) : 0;
  }
  if (roomsOn()) renderRooms();
}

function roomsShow() {
  roomsPickGame();
  if (!rooms.loading && Date.now() - rooms.triedAt > 3000) roomsLoad();
  renderRooms();
}

function roomsSetGame(id) {
  if (id === rooms.game) return;
  rooms.game = id;
  rooms.view = null; rooms.list = null; rooms.listGame = null; rooms.gotAt = 0; rooms.area = ""; rooms.drawn = null; rooms.triedAt = 0;
  roomsLoad();
  renderRooms();
}

// The room of the list on screen, when that list is the shown game's.
function roomsFind(g, id) {
  return g && rooms.list && rooms.listGame === g.id ? rooms.list.rooms.find((x) => x.id === id) : null;
}

async function roomsJoin(id) {
  const g = roomsGame();
  const r = roomsFind(g, id);
  if (!r) return;
  try {
    await invoke("join_room", { game: g.id, bridge: rooms.list.bridge, room: r.id });
    toast(`Opening ${g.modName} for "${r.name}". If nothing happens, start ${g.modName} once, or use Copy link.`);
  } catch (e) { toast(errText(e)); }
}

function roomsCopy(id) {
  const g = roomsGame();
  const r = roomsFind(g, id);
  if (!r) return;
  navigator.clipboard.writeText(r.share).then(
    () => toast(`Room link copied. Paste it in ${g.modName} under Public rooms, or send it to a friend.`),
    () => toast("Copy failed. The room link is " + r.share));
}

// The clock: ages every second; a new look every 20 s, only while the tab is shown and the window has focus.
setInterval(() => {
  if (!roomsOn()) return;
  roomsAges();
  if (document.hasFocus() && !document.hidden && !rooms.loading && Date.now() - rooms.triedAt >= ROOMS_EVERY) roomsLoad();
}, 1000);
window.addEventListener("focus", () => { if (roomsOn() && Date.now() - rooms.triedAt >= ROOMS_EVERY) roomsLoad(); });

// ---- friends (SF4 Ember) ----
// Asked through Ember's own helper (friends/mod.rs). Every look moves the player's "last online" for their
// friends, so nothing here asks by itself: only opening the tab with no list yet, and Refresh. Names are
// players' own words: they only go in as text.

const FRIENDS_OPEN = 600;  // ms the tab must stay open before it asks: LB/RB passing over it is not opening it
const friends = { list: null, problem: null, handler: false, loading: false, drawn: null, timer: 0 };
const friendsOn = () => $("#view-friends").classList.contains("on");
const friendsAge = () => (friends.list ? Math.max(0, Math.floor(Date.now() / 1000) - friends.list.gotAt) : 0);

const regionNames = (() => { try { return new Intl.DisplayNames(["en"], { type: "region" }); } catch (_) { return null; } })();
function countryName(code) {
  try { return (regionNames && regionNames.of(code)) || code; } catch (_) { return code; }
}

function ago(seconds) {
  const h = Math.floor(seconds / 3600), d = Math.floor(h / 24);
  return d >= 2 ? d + " days ago" : d === 1 ? "1 day ago" : h >= 1 ? h + " h ago" : Math.max(1, Math.floor(seconds / 60)) + " min ago";
}
const lastOnline = (f) => (f.seenAgo == null ? "Offline" : "Last online " + ago(f.seenAgo + friendsAge()));

function friendCard(f) {
  const card = el("article", "room-card friend-card");
  card.setAttribute("aria-label", f.name);
  card.dataset.friend = f.name;
  const who = el("div", "room-titles");
  who.append(el("h3", "room-name", f.name));
  if (f.country) who.append(el("p", "room-meta", countryName(f.country)));
  const doing = el("p", "friend-doing" + (f.group === "offline" ? " muted" : ""), f.group === "offline" ? lastOnline(f) : f.doing);
  if (f.group === "offline" && f.seenAgo != null) doing.dataset.seenAgo = String(f.seenAgo);
  const foot = el("div", "friend-foot");
  if (f.join && friends.handler) foot.append(elButton("btn primary", "Join", { friendJoin: f.join }));
  else {
    foot.append(el("span", "muted", f.join ? "Open Ember to join" : f.hint));
    card.tabIndex = 0;  // nothing to press, but the pad and arrow keys must reach it to scroll a long list
  }
  card.append(who, doing, foot);
  return card;
}

function friendsNote(text, detail) {
  const n = el("div", "note warn stacked");
  const b = el("b", "", text);
  n.append(b);
  if (detail) n.append(el("div", "muted", detail));
  return n;
}

function drawFriends() {
  const { list, problem, loading } = friends;
  const key = JSON.stringify([list, problem, friends.handler, !list && loading]);
  if (key === friends.drawn) return friendsAges();
  friends.drawn = key;
  const notes = [];
  if (list && problem) notes.push(friendsNote(problem.title, problem.detail + " Below is the last list."));
  if (list && list.requests) notes.push(friendsNote(`${list.requests} friend request${list.requests === 1 ? "" : "s"}: open Ember to answer.`));
  if (list && !friends.handler && list.friends.some((f) => f.join)) {
    notes.push(friendsNote("Join is not set up on this PC yet.", "Start SF4 Ember once with Play in the Library, then press Refresh here."));
  }
  $("#friends-note").replaceChildren(...notes);
  const box = $("#friends-list");
  if (!list) {
    $("#friends-summary").textContent = "";
    const m = problem && !loading ? roomsMessage(problem.title, problem.detail) : roomsMessage("Looking for your friends…");
    if (problem && !loading && problem.code === "not_installed") m.append(elButton("btn small", "Go to Library", { roomsLibrary: "usf4" }));
    box.replaceChildren(m);
    return friendsAges();
  }
  const n = list.friends.length;
  $("#friends-summary").textContent = (n ? `${n} friend${n === 1 ? "" : "s"}` : "No friends yet") +
    (list.dropped ? `. ${list.dropped} more could not be shown.` : "");
  if (!n && !list.dropped) box.replaceChildren(roomsMessage("No friends yet.", "Add players in SF4 Ember under Friends; they then show here."));
  else {
    box.replaceChildren(...[["room", "In a room"], ["online", "Online"], ["offline", "Offline"]].flatMap(([group, title]) => {
      const some = list.friends.filter((f) => f.group === group);
      return [el("h3", "eyebrow", `${title} (${some.length})`), ...some.map(friendCard)];
    }));
  }
  friendsAges();
}

// A redraw keeps the focus on the same friend; when that row is gone, on Refresh.
function renderFriends() {
  const a = document.activeElement;
  const row = a && a.closest && a.closest("#friends-list .friend-card");
  const inside = a && $("#friends-list").contains(a);
  drawFriends();
  if (!inside || a.isConnected) return;
  const again = row && document.querySelector(`#friends-list [data-friend="${CSS.escape(row.dataset.friend)}"]`);
  ((again && (again.querySelector("button") || again)) || $("#friends-refresh")).focus();
}

function friendsAges() {
  const s = friendsAge();
  $("#friends-age").textContent = friends.list ? "Updated " + (s < 60 ? s + " s" : roomAge(s)) + " ago" : "";
  for (const n of document.querySelectorAll("#friends-list [data-seen-ago]")) {
    const t = lastOnline({ seenAgo: Number(n.dataset.seenAgo) });
    if (n.textContent !== t) n.textContent = t;
  }
}

async function friendsLoad(refresh) {
  if (friends.loading) return;
  friends.loading = true;
  const b = $("#friends-refresh");
  b.textContent = "Refreshing…";
  b.setAttribute("aria-busy", "true");
  renderFriends();
  let v;
  try { v = await invoke("friends_list", { refresh }); }
  catch (e) { v = { list: friends.list, problem: { code: "failed", title: "Your friends could not be looked up.", detail: errText(e) }, handler: friends.handler }; }
  friends.loading = false;
  b.textContent = "Refresh";
  b.setAttribute("aria-busy", "false");
  const early = v.problem && (v.problem.code === "wait" || v.problem.code === "asking");
  if (early && refresh) toast(v.problem.detail);
  // Too early to ask again: what is on screen still stands.
  if (!early || (!friends.list && !friends.problem)) friends.problem = v.problem;
  friends.list = v.list;
  friends.handler = v.handler;
  renderFriends();
}

function friendsShow() {
  clearTimeout(friends.timer);
  renderFriends();
  if (!friends.list) friends.timer = setTimeout(() => { if (friendsOn() && !friends.list) friendsLoad(false); }, FRIENDS_OPEN);
}

// The friends list does not refresh by itself, so the room is looked up in the public list (which anyone may
// read) before it is opened: it may have filled up, locked or closed since.
async function friendsJoin(room) {
  try {
    const v = await invoke("public_rooms", { game: "usf4" });
    if (!v.list) return toast("The room could not be checked (" + v.error + "). Try again in a moment.");
    const r = v.list.rooms.find((x) => x.id === room);
    if (!r) return toast("That room has closed or is no longer public. Press Refresh to see where your friend is.");
    if (r.locked) return toast(`"${r.name}" is locked now.`);
    if (r.full) return toast(`"${r.name}" is full now.`);
    await invoke("join_room", { game: "usf4", bridge: v.list.bridge, room });
    toast(`Opening SF4 Ember for "${r.name}". If nothing happens, start SF4 Ember once.`);
  } catch (e) { toast(errText(e)); }
}

setInterval(() => { if (friendsOn()) friendsAges(); }, 1000);

// ---- tabs and input ----

function showTab(name) {
  document.querySelectorAll("nav button").forEach((b) => b.setAttribute("aria-selected", String(b.dataset.tab === name)));
  document.querySelectorAll(".view").forEach((v) => v.classList.toggle("on", v.id === "view-" + name));
  applyTheme();
  if (name === "logs") renderLogs();
  if (name === "rooms") roomsShow();
  if (name === "friends") friendsShow();
  const first = document.querySelector(".view.on button:not(:disabled)");
  if (first) first.focus();
}

function focusSelected() {
  const b = document.querySelector(`.game[data-game="${CSS.escape(sel || "")}"]`);
  if (b && $("#view-library").classList.contains("on")) b.focus();
}

document.addEventListener("click", async (ev) => {
  const t = ev.target.closest("button");
  if (!t) return;
  const d = t.dataset;
  if (d.tab) return showTab(d.tab);
  if (d.roomsGame) return roomsSetGame(d.roomsGame);
  if (d.roomsArea !== undefined) { rooms.area = d.roomsArea; return renderRooms(); }
  if (d.roomJoin) return roomsJoin(d.roomJoin);
  if (d.roomCopy) return roomsCopy(d.roomCopy);
  if (d.roomsLibrary) { sel = d.roomsLibrary; showTab("library"); renderList(); renderDetail(); return focusSelected(); }
  if (t.id === "rooms-refresh") return roomsLoad();
  if (d.friendJoin) return friendsJoin(d.friendJoin);
  if (t.id === "friends-refresh") return friendsLoad(true);
  if (t.id === "rooms-open-only") { rooms.openOnly = !rooms.openOnly; return renderRooms(); }
  if (d.launcherUpdate === "install") return installLauncherUpdate();
  if (d.launcherUpdate === "notes") return invoke("open_release_page", { url: launcherUpdate.page }).catch((e) => toast(errText(e)));
  if (d.game) { sel = d.game; renderList(); renderDetail(); focusSelected(); return; }
  if (d.close !== undefined) return closeDialog();
  if (d.retry) return install(d.retry, false, d.retrytag || null);
  if (d.setup) return doSetup(d.setup);
  if (d.addsteam) return doAddSteam(d.addsteam, false);
  if (d.unsteamyes) return doAddSteam(d.unsteamyes, true);
  if (d.pick) { const p = firstRun.picks; p.has(d.pick) ? p.delete(d.pick) : p.add(d.pick); return firstRun.draw(); }
  if (d.installpicks !== undefined) {
    closeDialog();
    for (const id of firstRun.picks) {
      const g = ov.games.find((g) => g.id === id);
      if (g.existing.length) await adopt(id, 0, true); else await install(id);
    }
    return;
  }
  if (d.adopt !== undefined) return adopt(sel, +d.adopt);
  if (d.datafull) return dataCheck(sel, true);
  if (d.patch) return dataPatch(sel, d.patch);
  if (d.rollback) return dataRollback(sel, false);
  if (d.rollbackYes) return dataRollback(sel, true);
  if (d.xlln) return xllnRestore(sel);
  if (d.repair) { closeDialog(); return install(d.repair); }
  if (d.folder) return invoke("open_folder", { kind: d.folder, id: sel }).catch((e) => toast(errText(e)));
  if (d.tray) {
    try { await invoke("set_keep_in_tray", { on: d.tray === "on" }); } catch (e) { return toast(errText(e)); }
    await refresh();
    return renderSettings();
  }
  if (d.deck) return deckLayout(d.deck === "on");
  if (d.deckyes) return deckLayoutDo(d.deckyes === "on");
  if (d.folderGlobal) return invoke("open_folder", { kind: d.folderGlobal }).catch((e) => toast(errText(e)));
  if (d.page) return invoke("open_release_page", { url: d.page }).catch((e) => toast(errText(e)));
  if (d.bundle) { closeDialog(); return bundle([d.bundle]); }
  if (d.ecfgOpen) return ecfgOpen(d.ecfgOpen);
  if (d.ecfg) return ecfgSet(d.ecfg, JSON.parse(d.ecfgval), d.ecfgdir);
  if (d.ecfgName) return ecfgSet(d.ecfgName, t.previousElementSibling.value, "t");
  if (d.dxvkOpen) return dxvkOpen(d.dxvkOpen);
  if (d.dxvk) return dxvkSet(d.dxvk, Number(d.dxvkval));
  if (d.dxvkExtra !== undefined) return dxvkSaveExtra(d.dxvkExtra === "close");
  if (d.dxvkDone !== undefined) return dxvkClose();
  if (d.dxvkDrop !== undefined) return closeDialog();
  if (d.back) return goBack(d.back);
  if (d.backYes) { closeDialog(); return install(d.backYes, false, d.backtag); }
  if (d.crash) return crashAnswer(d.crashid, Number(d.crashat), d.crash === "send");
  if (d.pccheck) return pcCheck(d.pccheck);
  if (d.pcfix === "check-files") { closeDialog(); return checkFiles(d.pcgame); }
  if (d.pcfix) return pcFix(d.pcgame || null, [d.pcfix]);
  if (d.pcfixall) return pcFix(d.pcgame || null, d.pcfixall.split("|"));
  if (d.pcundo) return pcUndo(d.pcgame || null, d.pcundo);
  if (d.send) return send(d.send);
  if (d.sendyes) return sendNow(d.sendyes);
  if (d.copy) return navigator.clipboard.writeText(d.copy).then(() => toast("Copied."), () => toast("Copy failed; select the code instead."));
  if (d.uninstall) return uninstall(d.uninstall);
  if (d.uninstallYes) { closeDialog(); const was = ov.games.find((g) => g.id === d.uninstallYes); try { const kept = await invoke("uninstall_mod", { id: d.uninstallYes }); toast(was && was.installed && was.installed.adopted ? "The launcher no longer manages it." : kept ? "Uninstalled. Your save is kept in " + kept + "." : "Uninstalled."); } catch (e) { toast(errText(e)); } return refresh(); }
  if (d.doDialog === "find") { closeDialog(); return findFolder(sel); }
  if (d.doDialog === "disc") { closeDialog(); return discSetup(sel); }
  if (d.gfx) return gfxSet(d.gfx);
  if (d.discpick) return discPickPath(d.discpick);
  if (d.discinstall !== undefined) { const c = ov.games.find((g) => g.id === discPick.id).disc.installs[+d.discinstall]; return c && discCheck(c.path, "install"); }
  if (d.discgo !== undefined) { const p = discPick; closeDialog(); return discRun(p.id, p.from, p.path); }
  if (d.disccancel) { t.disabled = true; t.textContent = "Cancelling…"; return invoke("disc_cancel", { id: d.disccancel }).catch((e) => toast(errText(e))); }
  if (t.id === "rescan") { await refresh(); checkAll(true); return toast("Scanned again."); }
  if (t.id === "bundle-all") return bundle([]);
  if (t.id === "open-logs") return invoke("open_folder", { kind: "logs" });
  switch (d.do) {
    case "find": case "prefix": return findFolder(sel);
    case "install": return install(sel);
    case "adopt": return adopt(sel, 0);
    case "check": return checkFiles(sel);
    case "update": return install(sel, true);
    case "play": return play(sel);
    case "setup": return steamSetup(sel);
    case "steam": return addToSteam(sel);
    case "unsteam": return removeFromSteam(sel);
    case "channel": return cycleChannel(sel);
    case "notes": return notes(sel);
    case "options": return options(sel);
    case "data": return dataCheck(sel, false);
    case "disc": closeDialog(); return discSetup(sel);
    case "rebuild": return discRun(sel, "rebuild", null, false, null);
    case "graphics": return gfxOpen(sel);
  }
});

// ---- game data (SFxT): which version, what is missing, patch, rollback ----

const CLASS = { gameplay: "Gameplay", content: "Content", media: "Movie" };
const VERSION = { steam: "Steam", cp12: "Community Patch 1.2", fix11: "Community Fix v1.1", fix12: "Community Fix v1.2" };
let dataView = null;

function dataProgress(p) {
  const el = $("#data-text");
  if (!el || p.id !== sel) return;
  const what = { check: "Checking files", write: "Writing files" }[p.step] || "Working";
  el.textContent = `${what} · ${p.done} of ${p.total}`;
  const bar = $("#data-bar");
  if (bar && p.total) bar.style.width = Math.floor((p.done / p.total) * 100) + "%";
}

function dataBusy(g, title, text) {
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>${esc(title)}</h1><div class="rule"></div>
    <div class="muted" id="data-text">${esc(text)}</div>
    <div class="bar" role="progressbar" aria-label="Progress"><div id="data-bar"></div></div>`);
}

async function dataCheck(id, full) {
  const g = ov.games.find((g) => g.id === id);
  dataBusy(g, "Checking the game's files", full ? "Hashing every file…" : "Hashing gameplay files, sizes for the rest…");
  try {
    dataView = await invoke("edition_check", { id, full });
    renderData(g);
  } catch (e) {
    openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Check did not finish</h1><div class="rule"></div>
      <div class="note err">${esc(errText(e))}</div><div class="buttons"><button class="btn" data-close>Close</button></div>`);
  }
}

function renderData(g) {
  const v = dataView, r = v.report, j = v.journal;
  const best = r.versions[0];
  const exe = r.exe ? `${r.exe.name}${r.exe.supported ? "" : " (not supported by the mod)"}` : r.exeUnknown ? "Not a known SFTK.exe (sha256 " + r.exeUnknown.slice(0, 12) + "…)" : "SFTK.exe not found";
  const rows = [
    row("Game exe", exe),
    row("Data looks like", best ? `${VERSION[best.id] || best.title} (${best.matching} of ${best.total} files)` : "Unknown"),
    row("Target", `${v.label}: ${r.linedUp} of ${r.total} files right`),
    row("Gameplay files", r.gameplayOk ? "All right (rooms will match)" : "Some differ (rooms refuse a mismatch)"),
    row("XLiveLessNess", r.xlln.folder ? (r.xlln.dlc ? "Folder and DLC packs present" : "Folder present, no DLC packs") : r.xlln.dlcMovedTo ? "Folder gone; its DLC packs are in " + r.xlln.dlcMovedTo : "Not in this copy"),
  ];
  if (j && j.phase !== "rolledBack") rows.push(row("Last patch", `${j.written.length} files from ${j.pack}` + (j.phase === "applying" ? " (not finished)" : "")));
  const problems = r.problems.filter((p) => p.class !== "media");
  const byKind = {};
  for (const p of r.problems) {
    const k = (p.status === "missing" ? "Missing" : "Wrong") + " · " + CLASS[p.class];
    (byKind[k] = byKind[k] || []).push(p);
  }
  const list = Object.entries(byKind).map(([k, ps]) => `<details><summary>${esc(k)} (${ps.length})</summary><ul class="files">${ps.slice(0, 200).map((p) =>
    `<li title="${esc(p.path)}">${esc(p.path)}${p.foundAs ? ` <span class="muted">· ${esc(VERSION[p.foundAs] || p.foundAs)}'s file</span>` : ""}${p.status === "wrong" && !p.foundAs ? ` <span class="muted">· ${p.foundSize} bytes, want ${p.size}</span>` : ""}</li>`).join("")}${ps.length > 200 ? `<li class="muted">… ${ps.length - 200} more</li>` : ""}</ul></details>`).join("");
  const canRollback = j && j.phase !== "rolledBack" && j.rollback;
  const status = problems.length
    ? `<div class="note warn">${problems.length} file(s) to fix, ${(r.neededBytes / 1048576).toFixed(0)} MB. Patch takes them from a folder or zip you have (the Community Fix download of the target version, its unpacked folder, or a pack); only files whose checksum is the patch manifest's are used, and nothing is written until all of them check out.${r.rollbackAllowed ? " On Steam every file it replaces is kept first, so Rollback puts your Steam files back exactly." : " This is not the Steam version, so there is no rollback: only missing or damaged files are written."}</div>`
    : `<div class="note ok">This copy has every ${esc(v.label)} file${r.full ? " (every file hashed)" : " (gameplay hashed, the rest by size)"}.</div>`;
  const xlln = r.xlln.dlcMovedTo ? `<div class="note warn">An older SFxT Ember drop-in moved XLiveLessNess's DLC packs into its own folder and removed XLiveLessNess\\. Move them back so XLiveLessNess and Ember both find them.</div>` : "";
  openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Game data</h1><div class="rule"></div>
    ${status}${xlln}<div class="rows">${rows.join("")}</div>${list}
    <div class="buttons">
      <button class="btn" data-close>Close</button>
      ${r.full ? "" : `<button class="btn" data-datafull="1">Check every file</button>`}
      ${r.xlln.dlcMovedTo ? `<button class="btn" data-xlln="1">Move DLC back</button>` : ""}
      ${canRollback ? `<button class="btn" data-rollback="1">Rollback</button>` : ""}
      ${problems.length ? `<button class="btn" data-patch="zip">Patch from a zip…</button><button class="btn primary" data-primary data-patch="folder">Patch from a folder…</button>` : ""}
    </div>`);
}

async function dataPatch(id, kind) {
  const g = ov.games.find((g) => g.id === id);
  const pack = await T.dialog.open(kind === "zip"
    ? { title: "Pick the pack (.zip)", filters: [{ name: "Zip", extensions: ["zip"] }] }
    : { directory: true, title: "Pick a Complete Edition folder of the target version or an unpacked pack" });
  if (!pack) return;
  dataBusy(g, "Patching the game's data", "Checking the pack…");
  try {
    const a = await invoke("edition_patch", { id, pack });
    toast(`Patched: ${a.written} files (${a.fromOwnFiles} from your own files)${a.backedUp ? `, ${a.backedUp} Steam files kept for rollback` : ""}.`);
    return dataCheck(id, false);
  } catch (e) {
    openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Patch did not run</h1><div class="rule"></div>
      <div class="note err">${esc(errText(e))}</div><p class="muted">When the pack is short or a file in it is wrong, nothing in the game's folder is changed.</p>
      <div class="buttons"><button class="btn" data-close>Close</button><button class="btn primary" data-primary data-do="data">Check again</button></div>`);
  }
}

async function dataRollback(id, sure) {
  const g = ov.games.find((g) => g.id === id);
  if (!sure) return openDialog(`<span class="eyebrow">${esc(g.name)}</span><h1>Roll back to Steam's files?</h1><div class="rule"></div>
    <p class="muted">Removes the files the patch added and puts every file it replaced back, checking each one. Files you changed since the patch are left as they are.</p>
    <div class="buttons"><button class="btn" data-close>Cancel</button><button class="btn primary" data-primary data-rollback-yes="1">Roll back</button></div>`);
  dataBusy(g, "Rolling back", "Restoring Steam's files…");
  try {
    const r = await invoke("edition_rollback", { id });
    toast(`Rolled back: ${r.restored} restored, ${r.removed} removed${r.left.length ? `, ${r.left.length} changed since and left` : ""}.`);
    return dataCheck(id, false);
  } catch (e) { closeDialog(); toast(errText(e)); }
}

async function xllnRestore(id) {
  try { const to = await invoke("xlln_restore", { id }); toast("DLC packs moved back to " + to + "."); return dataCheck(id, false); }
  catch (e) { toast(errText(e)); }
}

// Spatial focus for D-pad, stick and arrow keys: the nearest focusable
// control in that direction, inside the open dialog when there is one.
function focusables() {
  const root = $("#scrim").classList.contains("on") ? $("#dialog") : document;
  return [...root.querySelectorAll("button:not(:disabled), .friend-card[tabindex]")].filter((b) => b.offsetParent !== null);
}
function move(dir) {
  const items = focusables();
  const cur = document.activeElement && items.includes(document.activeElement) ? document.activeElement : null;
  if (!cur) { items[0] && items[0].focus(); return; }
  const a = cur.getBoundingClientRect();
  const ax = a.left + a.width / 2, ay = a.top + a.height / 2;
  let best = null, bestScore = Infinity;
  const sideways = dir === "left" || dir === "right";
  const inNav = !!cur.closest("nav");
  const col = cur.closest("aside, #detail");
  for (const b of items) {
    if (b === cur) continue;
    // Left/right stays out of the tab bar: from a game card it otherwise beats the buttons beside it.
    // The tabs are reached with LB/RB or up.
    if (sideways && !inNav && b.closest("nav")) continue;
    // Up/down stays in its column (game list or details); left/right crosses between them.
    if (!sideways && col && b.closest("aside, #detail") && b.closest("aside, #detail") !== col) continue;
    const r = b.getBoundingClientRect();
    const bx = r.left + r.width / 2, by = r.top + r.height / 2;
    const dx = bx - ax, dy = by - ay;
    const main = dir === "left" ? -dx : dir === "right" ? dx : dir === "up" ? -dy : dy;
    if (main <= 1) continue;
    const side = dir === "left" || dir === "right" ? Math.abs(dy) : Math.abs(dx);
    const score = main + side * 2;
    if (score < bestScore) { bestScore = score; best = b; }
  }
  // Back into the game list: the selected game, not whichever card is level with the button.
  if (best && dir === "left" && best.classList.contains("game") && !cur.classList.contains("game")) {
    best = document.querySelector(".game.on") || best;
  }
  if (best) { best.focus(); best.scrollIntoView({ block: "nearest" }); }
}
function back() {
  if (dialogBack) dialogBack();
}
function cycleTab(step) {
  const tabs = [...document.querySelectorAll("nav button")];
  const i = tabs.findIndex((b) => b.getAttribute("aria-selected") === "true");
  showTab(tabs[(i + step + tabs.length) % tabs.length].dataset.tab);
}

document.addEventListener("keydown", (e) => {
  // Typing in a text field keeps its keys; only Escape still goes back.
  if (e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLInputElement) {
    if (e.key === "Escape") { e.preventDefault(); back(); }
    return;
  }
  const map = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down" };
  if (map[e.key]) { e.preventDefault(); move(map[e.key]); }
  else if (e.key === "Escape" || e.key === "Backspace") { e.preventDefault(); back(); }
  else if (e.key === "PageUp" || e.key === "q") cycleTab(-1);
  else if (e.key === "PageDown" || e.key === "e") cycleTab(1);
  else if (e.key === "y" && sel && !dialogBack) options(sel);
});

// Gamepad: A=0 B=1 Y=3 LB=4 RB=5 D-pad 12-15, left stick with repeat.
// The pad drives the launcher only while its window has focus: the browser keeps reporting the pad
// to a window behind the game. What is held when focus comes back waits for its release.
const pad = { held: {}, next: 0 };
function pollPads(t) {
  const active = document.hasFocus() && !document.hidden;
  for (const gp of navigator.getGamepads ? navigator.getGamepads() : []) {
    if (!gp) continue;
    const press = (i) => gp.buttons[i] && gp.buttons[i].pressed;
    if (!active) {
      for (let i = 0; i < gp.buttons.length; i++) pad.held[i] = press(i);
      pad.dir = "away";
      continue;
    }
    const edge = (i, fn) => { const p = press(i); if (p && !pad.held[i]) fn(); pad.held[i] = p; };
    edge(0, () => document.activeElement && document.activeElement.click());
    edge(1, back);
    edge(3, () => sel && !dialogBack && options(sel));
    edge(4, () => cycleTab(-1));
    edge(5, () => cycleTab(1));
    const x = gp.axes[0] || 0, y = gp.axes[1] || 0;
    const dir = press(12) || y < -0.6 ? "up" : press(13) || y > 0.6 ? "down" : press(14) || x < -0.6 ? "left" : press(15) || x > 0.6 ? "right" : null;
    if (pad.dir === "away" && dir) continue;  // still held from the game: wait for neutral
    if (dir && (dir !== pad.dir || t >= pad.next)) { move(dir); pad.next = t + (dir === pad.dir ? 120 : 380); }
    pad.dir = dir;
  }
  requestAnimationFrame(pollPads);
}
requestAnimationFrame(pollPads);

// ---- the launcher's own update ----

let launcherUpdate = null;  // { version, current, page, canInstall } or null
let updating = false;

function renderUpdateBar(msg) {
  const bar = $("#update-bar");
  const u = launcherUpdate;
  if (!u) { bar.hidden = true; return; }
  bar.hidden = false;
  const what = `<span class="grow">Ember Games Launcher <b>${esc(u.version)}</b> is out (you have ${esc(u.current)}).${msg ? " " + esc(msg) : ""}</span>`;
  const notes = `<button class="btn ghost small" data-launcher-update="notes">What changed</button>`;
  const act = updating ? ""
    : u.canInstall ? `<button class="btn primary small" data-launcher-update="install">Update and restart</button>`
    : `<button class="btn primary small" data-launcher-update="notes">Get it</button>`;
  bar.innerHTML = what + notes + act;
}

async function checkLauncherUpdate() {
  try { launcherUpdate = await invoke("launcher_update_check"); } catch (_) { launcherUpdate = null; }
  renderUpdateBar();
}

async function installLauncherUpdate() {
  if (updating) return;
  updating = true;
  renderUpdateBar("Downloading…");
  try {
    await invoke("launcher_update_install");  // the launcher restarts when it worked
  } catch (e) {
    updating = false;
    renderUpdateBar(errText(e));
  }
}

function onLauncherProgress(p) {
  if (!updating) return;
  const mb = (n) => (n / 1048576).toFixed(1);
  renderUpdateBar(p.total ? `Downloading ${mb(p.done)} of ${mb(p.total)} MB…` : `Downloading ${mb(p.done)} MB…`);
}

// ---- start ----

(async () => {
  T.event.listen("install-progress", (e) => onProgress(e.payload));
T.event.listen("edition-progress", (e) => dataProgress(e.payload));
  T.event.listen("disc-progress", (e) => onDiscProgress(e.payload));
  T.event.listen("catalog-updated", async () => { await refresh(); checkAll(); });
  T.event.listen("launcher-update-progress", (e) => onLauncherProgress(e.payload));
  checkLauncherUpdate();
  await refresh();
  checkAll();
  let seen = null;
  try { seen = localStorage.getItem("welcomed"); } catch (_) { /* private storage */ }
  if (!seen && !ov.games.some((g) => g.installed)) {
    firstRun();
    try { localStorage.setItem("welcomed", "1"); } catch (_) { /* fine */ }
  } else {
    focusSelected();
  }
})();
