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
  $("#ver").textContent = `Setup ${ov.version}${ov.sandbox ? " · sandbox" : ""}`;
  render();
}

function render() {
  const v = $("#view");
  if (working) return (v.innerHTML = progressView());
  if (!ov.dir) return (v.innerHTML = installView());
  if (panel === "portable") return (v.innerHTML = portableView());
  if (panel === "restore") return (v.innerHTML = restoreView());
  if (!ov.game || !ov.game.built) return (v.innerHTML = setupView());
  v.innerHTML = homeView();
}

// ---------------------------------------------------------------- not installed yet

function installView() {
  const other = ov.registered
    ? `<div class="note warn"><b>TvC Ember is already installed</b><p class="muted">in ${esc(ov.registered)}</p>
       <div class="row"><button class="btn primary" data-act="open-installed">Open it</button>
       <span class="muted small">or install this setup into a folder below (the same folder updates the program).</span></div></div>`
    : "";
  return `${other}<div class="card"><h1>Install TvC Ember</h1>
    <p class="muted">Online rollback netplay for Tatsunoko vs. Capcom, built on your PC from your own disc. Installs for your
    Windows user only: no administrator rights needed.</p>
    <div class="row"><input type="text" id="folder" class="grow" value="${esc(folder)}" spellcheck="false">
      <button class="btn" data-act="browse-folder">Change…</button></div>
    <label class="check"><input type="checkbox" id="desktop" ${desktop ? "checked" : ""}> Desktop shortcut (the Start menu always gets one)</label>
    <p class="small muted">About 6 GB are needed there: the game data from your disc, the build tools and the build.</p>
    ${errorNote()}
    <div class="row"><button class="btn primary big" data-act="install">Install</button></div></div>`;
}

// ---------------------------------------------------------------- choosing the disc

function setupView() {
  const c = pick && pick.check;
  const ok = c && c.verdict === "ok";
  const kept = ov.keptData
    ? `<button class="pick ${pick && pick.from === "kept" ? "on" : ""}" data-act="pick-kept"><b>Use the game data in this folder</b>
       <span class="small muted">${esc(ov.keptData)}, from an earlier setup. No disc needed.</span></button>` : "";
  const found = installs.filter((i) => i.verdict === "ok").map((i, n) =>
    `<button class="pick ${pick && pick.path === i.path ? "on" : ""}" data-act="pick-found" data-n="${n}"><b>TvC Stars install</b>
     <span class="small muted">${esc(i.path)}${i.save ? " · its save is copied too" : ""}</span></button>`).join("");
  let result = "";
  if (c && pick.from !== "kept") result = `<div class="note ${ok ? "ok" : "err"}"><b>${ok ? "Your disc is the right one" : "This disc cannot be used"}</b>
      <p class="muted">${esc(c.text)}</p><p class="small muted">${esc(c.path)}</p></div>`;
  return `<div class="card"><h1>Set up the game from your disc</h1>
    <p class="muted">TvC Ember needs your own <b>European (PAL) disc, STKP08</b>. The game is built on this PC from it;
    nothing of the game is downloaded. The disc is checked before anything else.</p>
    <div class="cols">
      <button class="pick ${pick && pick.from === "disc" && !pick.folder ? "on" : ""}" data-act="pick-image"><b>Disc image</b><span class="small muted">${esc(ov.formats)}</span></button>
      <button class="pick ${pick && pick.folder ? "on" : ""}" data-act="pick-folder"><b>Extracted disc</b><span class="small muted">the folder with sys and files</span></button>
      <button class="pick" data-act="pick-install"><b>TvC Stars install</b><span class="small muted">its game data and save are only read</span></button>
    </div>${kept}${found}${result}${errorNote()}
    <div class="row"><button class="btn primary big" data-act="setup" ${ok || (pick && pick.from === "kept") ? "" : "disabled"}>Set up TvC Ember</button>
      <span class="small muted">About 3 to 5 minutes the first time. Windows may ask for permission to install the Microsoft Visual C++ runtime.</span></div></div>
    ${footerActions()}`;
}

// ---------------------------------------------------------------- building

function progressView() {
  const p = prog || { step: 0, text: "Starting…", detail: "", fraction: -1 };
  const steps = ov.steps.map((s, i) => `<li class="${i < p.step ? "done" : i === p.step ? "now" : ""}"><span class="dot"></span>${esc(s)}</li>`).join("");
  const frac = p.overall != null && p.overall >= 0 ? p.overall : p.fraction;
  const pct = frac >= 0 ? Math.round(frac * 100) : null;
  let eta = "";
  if (p.elapsed != null) {
    eta = `<div class="timing"><span>Elapsed <b>${fmtTime(p.elapsed)}</b></span>
      <span>${p.eta == null || p.eta < 0 ? "estimating…" : `about <b>${Math.max(1, Math.ceil(p.eta / 60))} min</b> left`}</span>
      ${pct != null ? `<span><b>${pct}%</b></span>` : ""}</div>`;
  }
  const vcNote = p.step === 3 && /permission/i.test(p.text)
    ? `<div class="note warn"><b>Windows asks for your permission</b><p class="muted">TvC Ember needs Microsoft's Visual C++ runtime.
       The installer is Microsoft's own (its signature is checked). Choose <b>Yes</b> in Windows' prompt to go on.</p></div>` : "";
  return `<div class="card"><h1>${working === "update" ? "Updating TvC Ember" : "Setting up TvC Ember"}</h1>
    <ul class="steps">${steps}</ul>
    <div><b>${esc(p.phaseText || p.text)}</b></div>
    <div class="meter ${pct == null ? "busy" : ""}"><i style="width:${pct ?? 30}%"></i></div>
    ${eta}<div class="detail">${esc(p.detail)}</div>${vcNote}
    <div class="row"><button class="btn" data-act="cancel">Cancel</button><button class="btn link" data-act="open-log">Open the build log</button></div></div>`;
}

// ---------------------------------------------------------------- ready

function homeView() {
  const g = ov.game;
  const u = updates && updates.game;
  const upd = u ? `<div class="card"><h2>Update available: ${esc(u.title || u.tag)}</h2>
      <div class="notes">${esc(u.notes || "No notes.")}</div>
      <div class="row"><button class="btn primary" data-act="update">Update</button>
      <span class="small muted">Only TvC Ember's files are replaced unless the game's source or the build tools changed (then it builds again from the game data here; no disc needed). Your save and settings are kept.</span>
      <button class="btn link" data-act="release-page">Release page</button></div></div>` : "";
  return `<div class="card"><div class="play"><button class="btn primary big" data-act="play">PLAY</button>
      <div><h2>TvC Ember ${esc(g.tag.replace(/^v/, ""))}</h2><p class="small muted">Netplay on: rooms in Ember's menu (F10 or R3). Disc ${esc(g.disc || "")}.</p>
      <p class="small muted">${updates ? (u ? "" : updates.latest ? "Up to date." : "") : "Checking for updates…"}${updates && updates.note ? " " + esc(updates.note) : ""}</p></div></div>
      ${errorNote()}${vcText ? `<div class="note"><p class="muted">${esc(vcText)}</p></div>` : ""}</div>
    ${ov.tipSeen ? "" : TIP}${upd}${footerActions()}`;
}

// ---------------------------------------------------------------- portable copies

const MB = (b) => `${(b / 1048576).toLocaleString("en", { maximumFractionDigits: 0 })} MB`;

function jobView(kind) {
  if (!job || job.kind !== kind) return "";
  const warn = job.warnings.length
    ? `<div class="note warn"><b>Note${job.warnings.length > 1 ? "s" : ""}</b>${job.warnings.map((w) => `<p class="small muted">${esc(w)}</p>`).join("")}</div>` : "";
  if (job.running) {
    return `<div><b>${esc(job.step || "Starting…")}</b></div><div class="meter busy"><i></i></div>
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
  return `<div class="card"><h1>Create a portable copy</h1>
    <p class="muted">One zip of your TvC Ember install that runs from any folder, to move the game to another PC. This is the
    <b>small version</b>: the six movies are cut to their first second (the copy's Restore-Movies, or <b>Restore movies</b> here,
    puts them back). Everything else is the full game, and it plays online against normal installs.</p>
    <div class="note tip"><b>Don't share it</b><p class="muted">${esc(ov.portableNote)} It holds the tvc.exe built from your
    disc and your disc's data. Your Ember ID is never in it.</p></div>
    <div><b>Save the zip in</b></div>
    <div class="row"><input type="text" id="pout" data-field="out" class="grow" value="${esc(pf.out)}" spellcheck="false" ${busy ? "disabled" : ""}>
      <button class="btn" data-act="browse-pout" ${busy ? "disabled" : ""}>Change…</button></div>
    <div><b>Put your save in the copy?</b></div>
    <div class="row">${radio("yes", "Yes, with my save")}${radio("no", "No, the copy starts without a save")}</div>
    ${errorNote()}${jobView("portable")}
    <div class="row"><button class="btn primary" data-act="portable-run" ${busy || !pf.save || !pf.out.trim() ? "disabled" : ""}>Create portable copy</button>
      ${exists ? `<button class="btn" data-act="portable-replace">Replace the existing zip</button>` : ""}
      <button class="btn" data-act="panel-close" ${busy ? "disabled" : ""}>Back</button>
      <span class="small muted">A few minutes; close the game first.</span></div></div>`;
}

function restoreView() {
  const busy = job && job.running;
  const d = busy ? "disabled" : "";
  return `<div class="card"><h1>Restore the movies of a portable copy</h1>
    <p class="muted">A small portable copy has its six movies cut to one second. This puts the full movies back into it, each
    checked against the original. Nothing else in the copy changes.</p>
    <div><b>The portable copy</b> <span class="small muted">(the folder you unzipped it to)</span></div>
    <div class="row"><input type="text" id="rcopy" data-field="copy" class="grow" value="${esc(pf.copy)}" spellcheck="false" ${d}>
      <button class="btn" data-act="browse-rcopy" ${d}>Choose…</button></div>
    <div><b>Where the full movies come from</b></div>
    <div class="row"><input type="text" id="rfrom" data-field="from" class="grow" value="${esc(pf.from)}" spellcheck="false" ${d}>
      <button class="btn" data-act="browse-rfrom-file" ${d}>Disc image or zip…</button>
      <button class="btn" data-act="browse-rfrom-dir" ${d}>Folder…</button></div>
    <p class="small muted">Your disc image (${esc(ov.formats)}), your extracted disc, a full TvC Ember install or a full portable
    copy (.zip). The same disc (region) the copy was made from. A disc image is read with this install's build tools.</p>
    ${errorNote()}${jobView("restore")}
    <div class="row"><button class="btn primary" data-act="restore-run" ${busy || !pf.copy.trim() || !pf.from.trim() ? "disabled" : ""}>Restore movies</button>
      <button class="btn" data-act="panel-close" ${d}>Back</button></div></div>`;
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

function footerActions() {
  return `<div class="row">
    <button class="btn" data-act="check">Check for updates</button>
    <button class="btn" data-act="repair-vc">Repair Visual C++ runtime</button>
    <button class="btn" data-act="open-folder">Open folder</button>
    ${ov.game ? `<button class="btn" data-act="rebuild">Set up from disc again</button>` : ""}
    <span class="grow"></span>
    ${ov.game && ov.game.built && ov.portableReady ? `<button class="btn" data-act="portable">Create portable copy</button>` : ""}
    <button class="btn" data-act="restore">Restore movies</button>
    <button class="btn danger" data-act="uninstall">Uninstall</button></div>
    <p class="small muted">VC++ runtime: ${ov.vc.ok ? "installed" : "missing or older than 14.51"} ${esc(ov.vc.version || "")}${ov.vc.forcedMissing ? " (test: treated as missing)" : ""}</p>`;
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
      case "play":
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
  if (working) $("#view").innerHTML = progressView();
});
T.event.listen("vc", (e) => {
  vcText = e.payload[0] + (e.payload[1] ? " " + e.payload[1] : "");
  render();
});

(async () => {
  $("#foot").innerHTML = `<span>Unofficial fan project, not affiliated with CAPCOM, Tatsunoko Production or Nintendo.</span>
    <span class="grow"></span><a data-act="issues">Report a problem</a>`;
  try {
    await refresh();
    if (ov.dir && (!ov.game || !ov.game.built)) {
      installs = await invoke("find_installs");
      render();
    }
    check(false);
  } catch (e) {
    $("#view").innerHTML = `<div class="note err"><b>Setup cannot start</b><p>${esc(errText(e))}</p></div>`;
  }
})();
