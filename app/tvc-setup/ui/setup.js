// TvC Ember Setup's page. Every action is a command of the setup (src/main.rs); this file only shows state.
"use strict";
const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args || {});
const $ = (s) => document.querySelector(s);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const errText = (e) => (typeof e === "string" ? e : e && e.message ? e.message : JSON.stringify(e));

let ov = null;            // overview from the setup
let updates = null;       // release check
let pick = null;          // { from, path, check }
let installs = [];        // TvC Stars installs found on this PC
let prog = null;          // last progress event
let working = null;       // "setup" | "update" while building
let lastError = null;
let vcText = null;
let desktop = true;
let folder = "";
let panel = null;         // "portable" | "restore": the portable copy panels
let pf = { out: "", save: null, copy: "", from: "" };   // their fields
let job = null;           // { kind, running, step, lines: [], warnings: [], made, result, error }
let gfx = null;           // the graphics preset in tvc.ini (once the game is built)
let gfxSaved = false;     // a preset was just picked

const TIP = `<div class="note tip"><b>First start: create your save</b>
  <p>The first time, after the logos, the game says there is no save data and offers to create it. <b>Press Up once</b>
  (D-pad, stick or the Up arrow key), <b>then A</b> (keyboard: the A key). You answer this only once.</p>
  <p class="small muted">The cursor starts on the option that does not save. Pressed A there? Press B (keyboard: S) to go back, then Up and A.</p></div>`;

function fmtTime(s) {
  if (s == null || s < 0) return "";
  s = Math.round(s);
  const m = Math.floor(s / 60), r = s % 60;
  return m ? `${m}:${String(r).padStart(2, "0")}` : `${r} s`;
}

async function refresh() {
  ov = await invoke("overview");
  folder = folder || (ov.dir || ov.defaultDir);
  gfx = null;
  if (ov.game && ov.game.built) { try { gfx = await invoke("game_graphics"); } catch (e) { gfx = null; } }
  $("#ver").textContent = `Setup ${ov.version}${ov.sandbox ? " · sandbox" : ""}`;
  render();
}

// The page is drawn as HTML; widths are set afterwards (the page's CSP allows no inline styles).
function paint(html) {
  const v = $("#view");
  v.innerHTML = html;
  v.querySelectorAll("[data-w]").forEach((e) => (e.style.width = e.dataset.w + "%"));
}

// The thin bar along the bottom of the window while something runs: the build's overall fraction, or moving.
function strip() {
  const b = $("#busy");
  const p = working && prog;
  const frac = p ? (p.overall != null && p.overall >= 0 ? p.overall : p.fraction) : -1;
  b.hidden = !(working || (job && job.running));
  b.classList.toggle("indef", !(frac >= 0));
  b.firstElementChild.style.width = frac >= 0 ? Math.min(100, Math.round(frac * 100)) + "%" : "";
}

function render() {
  document.body.classList.toggle("working", !!working);
  strip();
  if (working) return paint(progressView());
  if (!ov.dir) return paint(installView());
  if (panel === "portable") return paint(portableView());
  if (panel === "restore") return paint(restoreView());
  if (!ov.game || !ov.game.built) return paint(setupView());
  paint(homeView());
}

// One card as TvC Stars' installer draws them: a label, the value, a line under it, actions on the right.
function slot(label, value, sub, subClass, actions, extra) {
  return `<div class="slot"><div class="txt"><div class="label">${label}</div>${value}
      ${sub ? `<div class="sub ${subClass || ""}">${sub}</div>` : ""}</div>
      ${actions ? `<div class="actions">${actions}</div>` : ""}</div>${extra || ""}`;
}

// ---------------------------------------------------------------- not installed yet

function installView() {
  const other = ov.registered
    ? `<div class="note warn"><b>TvC Ember is already installed</b><p class="muted">in ${esc(ov.registered)}</p>
       <div class="row"><button class="btn primary" data-act="open-installed">Open it</button>
       <span class="muted small">or install this setup into a folder below (the same folder updates the program).</span></div></div>`
    : "";
  return `${other}<div class="card">${slot("Install folder",
      `<div class="value"><input type="text" id="folder" value="${esc(folder)}" spellcheck="false"></div>`,
      "About 6 GB are needed there: the game data from your disc, the build tools and the build. For your Windows user only: no administrator rights needed.", "",
      `<button class="btn" data-act="browse-folder">Change…</button>`)}
    <label class="check"><input type="checkbox" id="desktop" ${desktop ? "checked" : ""}> Desktop shortcut (the Start menu always gets one)</label></div>
    ${errorNote()}
    <div class="actions-row"><button class="btn primary big" data-act="install">INSTALL</button>
      <span class="small muted">Online rollback netplay for Tatsunoko vs. Capcom, built on your PC from your own disc.<br>Next: choose your disc.</span></div>`;
}

// ---------------------------------------------------------------- choosing the disc

function setupView() {
  const c = pick && pick.check;
  const ok = c && c.verdict === "ok";
  const kept = pick && pick.from === "kept";
  let value = `<div class="value hint">Choose your disc or drag it onto this window</div>`;
  let sub = `${esc(ov.formats)}. Your own <b>European (PAL) disc, STKP08</b>. The game is not included.`;
  let subClass = "";
  if (kept) {
    value = `<div class="value">The game data in this folder</div>`;
    sub = `✓  ${esc(ov.keptData)}, from an earlier setup. No disc needed.`;
    subClass = "ok";
  } else if (c) {
    value = `<div class="value">${esc(c.path)}</div>`;
    sub = `${ok ? "✓" : "✕"}  ${esc(c.text)}`;
    subClass = ok ? "ok" : "bad";
  }
  const others = [];
  if (ov.keptData && !kept) others.push(`<button class="btn ghost" data-act="pick-kept">Use the game data already in this folder</button>`);
  installs.filter((i) => i.verdict === "ok").forEach((i, n) => {
    if (!(pick && pick.path === i.path)) others.push(`<button class="btn ghost" data-act="pick-found" data-n="${n}" title="${esc(i.path)}">TvC Stars install: ${esc(i.path)}${i.save ? " (its save too)" : ""}</button>`);
  });
  const game = `<div class="card drop-target">${slot("Your game", value, sub, subClass,
      `<button class="btn" data-act="pick-image">Choose…</button>`,
      `<div class="alt"><span class="small muted">Or:</span>
        <button class="btn ghost" data-act="pick-folder">Extracted disc (the folder with sys and files)…</button>
        <button class="btn ghost" data-act="pick-install">TvC Stars install (only read)…</button>${others.join("")}</div>`)}</div>`;
  const where = `<div class="card">${slot("Folder", `<div class="value">${esc(ov.dir)}</div>`,
      "TvC Ember is built here from your disc. Nothing of the game is downloaded; the disc is checked before anything else.", "",
      `<button class="btn" data-act="open-folder">Open</button>`)}</div>`;
  return `${game}${where}${errorNote()}
    <div class="actions-row"><button class="btn primary big" data-act="setup" ${ok || kept ? "" : "disabled"}>SET UP</button>
      <span class="small muted">About 3 to 5 minutes the first time.<br>Windows may ask to install the Microsoft Visual C++ runtime.</span></div>
    ${toolRow()}`;
}

// ---------------------------------------------------------------- building

function progressView() {
  const p = prog || { step: 0, text: "Starting…", detail: "", fraction: -1 };
  const steps = ov.steps.map((s, i) => `<li class="${i < p.step ? "done" : i === p.step ? "now" : ""}"><span class="dot"></span>${esc(s)}</li>`).join("");
  const frac = p.overall != null && p.overall >= 0 ? p.overall : p.fraction;
  const pct = frac >= 0 ? Math.min(100, Math.round(frac * 100)) : null;
  let time = "";
  if (p.elapsed != null) {
    time = `Elapsed <b>${fmtTime(p.elapsed)}</b>   ·   ${p.eta == null || p.eta < 0 ? "estimating…" : `about <b>${Math.max(1, Math.ceil(p.eta / 60))} min</b> left`}   ·   `;
  }
  const vcNote = p.step === 3 && /permission/i.test(p.text)
    ? `<div class="note warn"><b>Windows asks for your permission</b><p class="muted">TvC Ember needs Microsoft's Visual C++ runtime.
       The installer is Microsoft's own (its signature is checked). Choose <b>Yes</b> in Windows' prompt to go on.</p></div>` : "";
  return `<div class="card"><div class="label">${working === "update" ? "Updating TvC Ember" : "Setting up TvC Ember"}</div>
    <div class="status"><span class="title">${esc(p.phaseText || p.text)}</span>${pct != null ? `<span class="pct">${pct} %</span>` : ""}</div>
    <div class="meter ${pct == null ? "busy" : ""}"><i ${pct != null ? `data-w="${pct}"` : ""}></i></div>
    <div class="detail">${esc(p.detail)}</div>
    <div class="timing">${time}You can keep using the PC. Do not close this window.</div>
    <ul class="steps">${steps}</ul></div>${vcNote}
    <div class="actions-row"><button class="btn tall" data-act="cancel">Cancel</button><button class="btn link" data-act="open-log">Open the build log</button></div>`;
}

// ---------------------------------------------------------------- ready

function homeView() {
  const g = ov.game;
  const u = updates && updates.game;
  let sub = "Checking for updates…", subClass = "";
  if (updates) {
    if (u) { sub = `A new version is available (${esc(u.title || u.tag)}). Press Update to install it.`; subClass = "new"; }
    else sub = updates.latest ? "Up to date. Netplay on: rooms in Ember's menu (F10 or R3)." : "Netplay on: rooms in Ember's menu (F10 or R3).";
    if (updates.note) sub += " " + esc(updates.note);
  }
  const installed = `<div class="card">${slot("Installed",
      `<div class="value">TvC Ember ${esc(g.tag.replace(/^v/, ""))}   ·   disc ${esc(g.disc || "")}   ·   ${esc(ov.dir)}</div>`,
      sub, subClass, `<button class="btn" data-act="open-folder">Open folder</button>`)}
      ${vcText ? `<div class="note"><p class="muted">${esc(vcText)}</p></div>` : ""}</div>`;
  const notes = u ? `<div class="card"><div class="label">What's new in ${esc(u.title || u.tag)}</div>
      <div class="notes">${esc(u.notes || "No notes.")}</div>
      <p class="small muted">Only TvC Ember's files are replaced unless the game's source or the build tools changed (then it builds again from the game data here; no disc needed). Your save and settings are kept.
      <button class="btn link" data-act="release-page">Release page</button></p></div>` : "";
  return `${installed}${graphicsCard()}${errorNote()}
    <div class="actions-row"><button class="btn primary big" data-act="play">PLAY</button>
      ${u ? `<button class="btn primary tall" data-act="update">Update</button>` : `<button class="btn tall" data-act="check">Check for updates</button>`}
      <button class="btn tall danger" data-act="uninstall">Uninstall</button></div>
    ${ov.tipSeen ? "" : TIP}${notes}${toolRow(true)}`;
}

// The graphics preset (resolution, antialiasing, texture filtering in tvc.ini); the renderer and controls stay.
const RENDERER = { 0: "OpenGL", 1: "Vulkan", 2: "DirectX 11" };
function graphicsCard() {
  if (!gfx) return "";
  const cur = gfx.presets.find((p) => p.id === gfx.preset);
  const segs = gfx.presets.map((p) => `<button class="seg ${gfx.preset === p.id ? "on" : ""}" data-act="gfx" data-preset="${esc(p.id)}" title="${esc(p.detail)}">${esc(p.label)}</button>`).join("")
    + (cur ? "" : `<span class="seg on custom" title="Set in the F1 menu or tvc.ini">Custom</span>`);
  const v = gfx.values;
  const what = cur ? esc(cur.detail) : `Custom: ${v.scale}x resolution, ${v.msaa}x antialiasing, ${v.aniso}x texture filtering (from the F1 menu or tvc.ini); a preset replaces these three`;
  const renderer = esc(RENDERER[gfx.renderer] || "renderer " + gfx.renderer);
  return `<div class="card">${slot("Graphics", `<div class="segs">${segs}</div>`,
    `${what}. ${gfxSaved ? "<b>Saved:</b> it applies" : "Applies"} the next time the game starts. Renderer: ${renderer} (unchanged; F1 in the game).`, gfxSaved ? "ok" : "")}</div>`;
}

// ---------------------------------------------------------------- portable copies

const MB = (b) => `${(b / 1048576).toLocaleString("en", { maximumFractionDigits: 0 })} MB`;

function jobView(kind) {
  if (!job || job.kind !== kind) return "";
  const warn = job.warnings.length
    ? `<div class="note warn"><b>Note${job.warnings.length > 1 ? "s" : ""}</b>${job.warnings.map((w) => `<p class="small muted">${esc(w)}</p>`).join("")}</div>` : "";
  if (job.running) {
    return `<div class="status"><span class="title">${esc(job.step || "Starting…")}</span></div><div class="meter busy"><i></i></div>
      <div class="detail">${esc(job.lines[job.lines.length - 1] || "")}</div>${warn}`;
  }
  if (job.error) return `<div class="note err"><b>That did not work</b><p class="muted">${esc(job.error)}</p></div>${warn}`;
  if (job.made) {
    return `<div class="note ok"><b>Portable copy made</b><p class="muted">${esc(job.made.zip)} · ${MB(job.made.bytes)}</p>
      <p class="small">${esc(ov.portableNote)}</p>
      <div class="row"><button class="btn" data-act="show-portable" data-path="${esc(job.made.zip)}">Show in folder</button></div></div>${warn}`;
  }
  if (job.result) {
    return `<div class="note ok"><b>Movies restored</b><p class="muted">${esc(job.result)}</p>
      ${job.lines.filter((l) => /^restored/.test(l)).map((l) => `<p class="small muted">${esc(l)}</p>`).join("")}</div>${warn}`;
  }
  return warn;
}

function portableView() {
  const busy = job && job.running;
  const exists = job && job.kind === "portable" && job.error && /already exists/.test(job.error);
  const radio = (v, t) => `<label class="check"><input type="radio" name="psave" data-field="save" value="${v}" ${pf.save === v ? "checked" : ""} ${busy ? "disabled" : ""}> ${t}</label>`;
  return `<div class="card"><div class="label">Create a portable copy</div>
    <p class="muted small">One zip of your TvC Ember install that runs from any folder, to move the game to another PC. This is the
    <b>small version</b>: the six movies are cut to their first second (the copy's Restore-Movies, or <b>Restore movies</b> here,
    puts them back). Everything else is the full game, and it plays online against normal installs.</p></div>
    <div class="note tip"><b>Don't share it</b><p class="muted">${esc(ov.portableNote)} It holds the tvc.exe built from your
    disc and your disc's data. Your Ember ID is never in it.</p></div>
    <div class="card">${slot("Save the zip in",
      `<div class="value"><input type="text" id="pout" data-field="out" value="${esc(pf.out)}" spellcheck="false" ${busy ? "disabled" : ""}></div>`,
      "", "", `<button class="btn" data-act="browse-pout" ${busy ? "disabled" : ""}>Change…</button>`)}
      <div class="label">Put your save in the copy?</div>
      <div class="row">${radio("yes", "Yes, with my save")}${radio("no", "No, the copy starts without a save")}</div>
      ${jobView("portable")}</div>
    ${errorNote()}
    <div class="actions-row"><button class="btn primary big" data-act="portable-run" ${busy || !pf.save || !pf.out.trim() ? "disabled" : ""}>CREATE COPY</button>
      ${exists ? `<button class="btn tall" data-act="portable-replace">Replace the existing zip</button>` : ""}
      <button class="btn tall" data-act="panel-close" ${busy ? "disabled" : ""}>Back</button>
      <span class="small muted">A few minutes; close the game first.</span></div>`;
}

function restoreView() {
  const busy = job && job.running;
  const d = busy ? "disabled" : "";
  return `<div class="card"><div class="label">Restore the movies of a portable copy</div>
    <p class="muted small">A small portable copy has its six movies cut to one second. This puts the full movies back into it, each
    checked against the original. Nothing else in the copy changes.</p></div>
    <div class="card">${slot("The portable copy (the folder you unzipped it to)",
      `<div class="value"><input type="text" id="rcopy" data-field="copy" value="${esc(pf.copy)}" spellcheck="false" ${d}></div>`,
      "", "", `<button class="btn" data-act="browse-rcopy" ${d}>Choose…</button>`)}</div>
    <div class="card drop-target">${slot("Where the full movies come from",
      `<div class="value"><input type="text" id="rfrom" data-field="from" value="${esc(pf.from)}" spellcheck="false" ${d}></div>`,
      `Your disc image (${esc(ov.formats)}), your extracted disc, a full TvC Ember install or a full portable copy (.zip). The same disc (region) the copy was made from. A disc image is read with this install's build tools.`, "",
      `<button class="btn" data-act="browse-rfrom-file" ${d}>Disc image or zip…</button><button class="btn" data-act="browse-rfrom-dir" ${d}>Folder…</button>`)}
      ${jobView("restore")}</div>
    ${errorNote()}
    <div class="actions-row"><button class="btn primary big" data-act="restore-run" ${busy || !pf.copy.trim() || !pf.from.trim() ? "disabled" : ""}>RESTORE MOVIES</button>
      <button class="btn tall" data-act="panel-close" ${d}>Back</button></div>`;
}

async function runJob(kind, call) {
  job = { kind, running: true, step: "", lines: [], warnings: [] };
  render();
  try {
    const r = await call();
    if (kind === "portable") job.made = r; else job.result = r;
  } catch (e) {
    job.error = errText(e);
  } finally {
    job.running = false;
  }
}

// The smaller actions, as the installer's ghost buttons, and the Visual C++ runtime's state.
function toolRow(home) {
  return `<div class="tools">
    ${home ? "" : `<button class="btn ghost" data-act="check">Check for updates</button>`}
    <button class="btn ghost" data-act="repair-vc">Repair Visual C++ runtime</button>
    ${home ? "" : `<button class="btn ghost" data-act="open-folder">Open folder</button>`}
    ${ov.game ? `<button class="btn ghost" data-act="rebuild">Set up from disc again</button>` : ""}
    ${ov.game && ov.game.built && ov.portableReady ? `<button class="btn ghost" data-act="portable">Create portable copy</button>` : ""}
    <button class="btn ghost" data-act="restore">Restore movies</button>
    ${home ? "" : `<button class="btn ghost danger" data-act="uninstall">Uninstall</button>`}</div>
    <p class="small muted">Visual C++ runtime: ${ov.vc.ok ? "installed" : "missing or older than 14.51"} ${esc(ov.vc.version || "")}${ov.vc.forcedMissing ? " (test: treated as missing)" : ""}</p>`;
}

function errorNote() {
  if (!lastError) return "";
  return `<div class="note err"><b>That did not work</b><p class="muted">${esc(lastError)}</p>
    <div class="row"><button class="btn" data-act="retry">Retry</button></div></div>`;
}

// ---------------------------------------------------------------- actions

let retry = null;
async function act(name, el) {
  lastError = null;
  try {
    switch (name) {
      case "browse-folder": {
        const d = await T.dialog.open({ directory: true, title: "Choose the install folder" });
        if (d) folder = d.endsWith("TvC Ember") ? d : d.replace(/[\\/]$/, "") + "\\TvC Ember";
        break;
      }
      case "install": {
        folder = $("#folder").value.trim();
        desktop = $("#desktop").checked;
        retry = () => act("install");
        const exe = await invoke("install_app", { folder, desktop });
        await invoke("open_install", { exe });
        return;
      }
      case "open-installed":
        await invoke("open_install", { exe: ov.registered + "\\TvC Ember.exe" });
        return;
      case "pick-image": {
        const f = await T.dialog.open({ title: "Choose your disc image", filters: [{ name: "Wii disc image", extensions: ov.extensions }, { name: "All files", extensions: ["*"] }] });
        if (f) await checkPick({ from: "disc", path: f });
        break;
      }
      case "pick-folder": {
        const f = await T.dialog.open({ directory: true, title: "Choose the extracted disc (the folder with sys and files)" });
        if (f) await checkPick({ from: "disc", path: f, folder: true });
        break;
      }
      case "pick-install": {
        const f = await T.dialog.open({ directory: true, title: "Choose your TvC Stars install folder" });
        if (f) await checkPick({ from: "install", path: f });
        break;
      }
      case "pick-found": {
        const i = installs.filter((x) => x.verdict === "ok")[+el.dataset.n];
        pick = { from: "install", path: i.path, check: i };
        break;
      }
      case "pick-kept":
        pick = { from: "kept", path: null, check: null };
        break;
      case "setup":
        retry = () => act("setup");
        await build("setup", () => invoke("setup_game", { from: pick.from, path: pick.path }));
        return;
      case "rebuild":
        pick = null;
        ov.game = null;
        break;
      case "update":
        retry = () => act("update");
        await build("update", () => invoke("update_game", { tag: updates.game.tag }));
        await check(true);
        return;
      case "cancel":
        await invoke("cancel");
        return;
      case "check":
        await check(true);
        break;
      case "gfx":
        retry = null;
        gfx = await invoke("set_game_graphics", { preset: el.dataset.preset });
        gfxSaved = true;
        break;
      case "play":
        gfxSaved = false;
        await invoke("play_game");
        await refresh();
        return;
      case "repair-vc":
        retry = () => act("repair-vc");
        vcText = "Repairing the Visual C++ runtime… Windows asks for your permission.";
        render();
        vcText = await invoke("repair_vc");
        break;
      case "open-folder": await invoke("open_path", { what: "folder" }); break;
      case "open-log": await invoke("open_path", { what: "log" }); break;
      case "release-page": await invoke("open_url", { url: updates.game.page }); break;
      case "self-update": {
        el.disabled = true;
        el.textContent = "Downloading…";
        await invoke("self_update");
        return;
      }
      case "portable":
        panel = "portable";
        pf.out = pf.out || ov.portableOut;
        if (job && job.kind !== "portable") job = null;
        break;
      case "restore":
        panel = "restore";
        if (job && job.kind !== "restore") job = null;
        break;
      case "panel-close":
        panel = null;
        job = null;
        break;
      case "browse-pout": {
        const d = await T.dialog.open({ directory: true, title: "Choose where the portable copy's zip goes" });
        if (d) pf.out = d;
        break;
      }
      case "browse-rcopy": {
        const d = await T.dialog.open({ directory: true, title: "Choose the portable copy (the folder you unzipped it to)" });
        if (d) pf.copy = d;
        break;
      }
      case "browse-rfrom-file": {
        const f = await T.dialog.open({ title: "Choose your disc image or a full portable copy", filters: [{ name: "Disc image or zip", extensions: [...ov.extensions, "zip"] }, { name: "All files", extensions: ["*"] }] });
        if (f) pf.from = f;
        break;
      }
      case "browse-rfrom-dir": {
        const d = await T.dialog.open({ directory: true, title: "Choose the extracted disc or a full TvC Ember install" });
        if (d) pf.from = d;
        break;
      }
      case "portable-run":
      case "portable-replace":
        await runJob("portable", () => invoke("make_portable", { out: pf.out.trim(), save: pf.save === "yes", force: name === "portable-replace" }));
        break;
      case "restore-run":
        await runJob("restore", () => invoke("restore_movies", { copy: pf.copy.trim(), from: pf.from.trim() }));
        break;
      case "show-portable": await invoke("show_portable", { path: el.dataset.path }); break;
      case "uninstall": await invoke("uninstall"); return;
      case "retry": if (retry) return retry(); break;
      case "issues": await invoke("open_url", { url: "https://github.com/FRaccie/TvC-Ember/issues" }); break;
    }
  } catch (e) {
    lastError = errText(e);
    vcText = null;
  }
  await refresh();
}

async function checkPick(p) {
  pick = p;
  pick.check = await invoke("disc_check", { path: p.path });
}

async function build(kind, run) {
  working = kind;
  prog = null;
  render();
  try {
    await run();
  } catch (e) {
    lastError = errText(e);
  } finally {
    working = null;
  }
  await refresh();
}

async function check(again) {
  try {
    updates = await invoke("check_updates", { again: !!again });
    const bar = $("#selfbar");
    // Only the installed copy updates itself (a downloaded setup installs whatever it is; the installed one then updates).
    if (updates.setup && ov.dir) {
      bar.hidden = false;
      bar.innerHTML = `<span class="grow">A new TvC Ember Setup is available: <b>${esc(updates.setup.tag)}</b> (this is ${esc(ov.version)}).</span>
        <button class="btn primary" data-act="self-update">Update setup and restart</button>`;
    } else bar.hidden = true;
  } catch (e) {
    updates = { note: "Update check failed: " + errText(e) };
  }
  render();
}

document.addEventListener("click", (e) => {
  const b = e.target.closest("[data-act]");
  if (b && !b.disabled) act(b.dataset.act, b);
});

// The portable panels' fields keep what is typed (the page is drawn again on every change).
document.addEventListener("input", (e) => {
  const f = e.target.dataset && e.target.dataset.field;
  if (!f) return;
  pf[f] = e.target.value;
  if (e.target.type === "radio") render();
  else {
    const run = $("[data-act=portable-run]") || $("[data-act=restore-run]");
    if (run) run.disabled = (job && job.running) || (panel === "portable" ? !pf.save || !pf.out.trim() : !pf.copy.trim() || !pf.from.trim());
  }
});

T.event.listen("portable", (e) => {
  if (!job || !job.running) return;
  const l = e.payload;
  if (l.kind === "step") { job.step = l.id === "zip" && /^\d+\/\d+ files$/.test(l.text) ? `Writing the zip: ${l.text}` : l.text; job.lines.push(l.text); }
  else if (l.kind === "warn") job.warnings.push(l.text);
  else if (l.kind === "text") { job.lines.push(l.text); if (job.kind === "restore") job.step = l.text; }
  render();
});

T.event.listen("progress", (e) => {
  prog = e.payload;
  if (working) { paint(progressView()); strip(); }
});
T.event.listen("vc", (e) => {
  vcText = e.payload[0] + (e.payload[1] ? " " + e.payload[1] : "");
  render();
});

// ---------------------------------------------------------------- a disc dropped onto the window (as TvC Stars' installer)

// Where a drop goes: the disc while it is being chosen, the movies' source in Restore movies; nowhere else.
function dropTarget() {
  if (!ov || working || (job && job.running)) return null;
  if (panel === "restore") return "restore";
  if (!panel && ov.dir && (!ov.game || !ov.game.built)) return "disc";
  return null;
}

async function dropped(paths) {
  const where = dropTarget();
  const path = paths && paths[0];
  if (!where || !path) return;
  lastError = null;
  if (where === "restore") {
    pf.from = path;
    render();
    return;
  }
  try {
    await checkPick({ from: "disc", path });
  } catch (e) {
    lastError = errText(e);
  }
  render();
}

function dragShown(on) {
  const show = on && !!dropTarget();
  $("#drop").hidden = !show;
  document.body.classList.toggle("dragging", show);
}

function onDrag(type, paths) {
  if (type === "enter" || type === "over") dragShown(true);
  else if (type === "leave") dragShown(false);
  else if (type === "drop") { dragShown(false); dropped(paths); }
}

(() => {
  const wv = T.webview && T.webview.getCurrentWebview && T.webview.getCurrentWebview();
  if (wv && wv.onDragDropEvent) {
    wv.onDragDropEvent((e) => onDrag(e.payload.type, e.payload.paths));
  } else {
    T.event.listen("tauri://drag-enter", () => onDrag("enter"));
    T.event.listen("tauri://drag-over", () => onDrag("over"));
    T.event.listen("tauri://drag-leave", () => onDrag("leave"));
    T.event.listen("tauri://drag-drop", (e) => onDrag("drop", e.payload.paths));
  }
})();

(async () => {
  $("#foot").innerHTML = `<span>Unofficial fan project, not affiliated with CAPCOM, Tatsunoko Production or Nintendo.<br>
    No game files are included. Built on TvC Stars (MIT).</span>
    <span class="grow"></span><button class="pill" data-act="issues">Report a problem</button>`;
  try {
    await refresh();
    $("#drop span").textContent = `${ov.formats}, or the extracted disc's folder`;
    if (ov.dir && (!ov.game || !ov.game.built)) {
      installs = await invoke("find_installs");
      render();
    }
    check(false);
  } catch (e) {
    $("#view").innerHTML = `<div class="note err"><b>Setup cannot start</b><p>${esc(errText(e))}</p></div>`;
  }
})();
