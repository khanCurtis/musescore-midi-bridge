// SPDX-License-Identifier: GPL-3.0-or-later
// The window's behaviour. Each action calls a Rust command (src/main.rs).
"use strict";

const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args);
const $ = (id) => document.getElementById(id);
const MIDI_FILTER = [{ name: "MIDI files", extensions: ["mid", "midi"] }];

const esc = (s) =>
  String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const fileName = (p) => p.split(/[\\/]/).pop();
const plural = (n, one, many = one + "s") => `${n} ${n === 1 ? one : many}`;

let toastTimer;
function toast(msg, error = false) {
  const t = $("toast");
  t.textContent = msg;
  t.className = "toast" + (error ? " error" : "");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.add("hidden"), error ? 6000 : 3000);
}
const fail = (e) => toast(String(e), true);

// ---------- MuseScore ----------
let musescore = null; // its path, or null when it isn't installed

async function findMuseScore() {
  musescore = await invoke("musescore_path").catch(() => null);
  const b = $("drum-go-open");
  if (!musescore && b) {
    b.remove();
    $("drum-go").className = "primary";
  }
}

// A button that opens a file in MuseScore, or a note on getting MuseScore.
function museScoreButton(id) {
  return musescore
    ? `<button class="primary" id="${id}">Open in MuseScore</button>`
    : `<span class="hint">Install MuseScore Studio (musescore.org) to open this straight in it.</span>`;
}

async function openInMuseScore(path) {
  try {
    await invoke("open_in_musescore", { path });
    toast("Opening in MuseScore Studio…");
  } catch (e) {
    fail(e);
  }
}

function wireMuseScoreButton(id, path) {
  const b = $(id);
  if (b) b.onclick = () => openInMuseScore(path);
}

// ---------- Tabs ----------
function show(tab) {
  document.querySelectorAll(".tab").forEach((b) => b.classList.toggle("active", b.dataset.tab === tab));
  document.querySelectorAll(".page").forEach((p) => p.classList.toggle("active", p.id === tab));
}
document.querySelectorAll(".tab").forEach((b) => (b.onclick = () => show(b.dataset.tab)));

// ---------- Record ----------
let recording = false;
let poll;

async function loadPorts() {
  const sel = $("rec-port");
  const before = sel.value;
  try {
    const ports = await invoke("list_inputs");
    sel.innerHTML = ports.length
      ? ports.map((p, i) => `<option value="${i}">${esc(p)}</option>`).join("")
      : `<option value="">No MIDI inputs found</option>`;
    if ([...sel.options].some((o) => o.value === before)) sel.value = before;
    // Prefer a real device over the system's "Midi Through" loopback.
    else {
      const real = ports.findIndex((p) => !/midi through/i.test(p));
      if (real >= 0) sel.value = String(real);
    }
    $("rec-port-hint").textContent = ports.length
      ? "Plug in your device before opening this app, or press Refresh."
      : "Connect your e-drums or MIDI guitar by USB or a MIDI interface, then press Refresh.";
    $("rec-button").disabled = !ports.length;
  } catch (e) {
    fail(e);
  }
}

function clock(sec) {
  const s = Math.floor(sec);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

async function startRecording() {
  const port = Number($("rec-port").value);
  try {
    const name = await invoke("start_recording", { port });
    recording = true;
    $("rec-button").classList.add("on");
    $("rec-button").setAttribute("aria-label", "Stop recording");
    $("rec-port").disabled = $("rec-refresh").disabled = true;
    $("take-card").classList.add("hidden");
    $("rec-info").textContent = `Recording from ${name}. Press the button again to stop.`;
    poll = setInterval(async () => {
      const s = await invoke("recording_status").catch(() => null);
      if (!s) return;
      $("rec-time").textContent = clock(s.seconds);
      $("rec-info").textContent =
        `Recording… ${plural(s.notes, "note")} so far` +
        (s.channels.length > 1 ? ` on channels ${s.channels.join(", ")}` : "");
    }, 200);
  } catch (e) {
    fail(e);
  }
}

async function stopRecording() {
  clearInterval(poll);
  try {
    const take = await invoke("stop_recording");
    recording = false;
    $("rec-button").classList.remove("on");
    $("rec-button").setAttribute("aria-label", "Start recording");
    $("rec-port").disabled = $("rec-refresh").disabled = false;
    $("rec-info").textContent = "Press the red button to record another take.";
    let text = take.messages
      ? `${plural(take.messages, "MIDI message")} recorded.`
      : "Nothing was received. Check the device is sending MIDI, and that the right input is chosen.";
    if (take.channels.length > 1) {
      text += ` Notes came in on channels ${take.channels.join(", ")}. If this is a MIDI guitar set to send one string per channel, each channel is a string.`;
    }
    $("take-summary").textContent = text;
    $("take-save").disabled = !take.messages;
    $("take-saved").classList.add("hidden");
    $("take-card").classList.remove("hidden");
  } catch (e) {
    fail(e);
  }
}

$("rec-button").onclick = () => (recording ? stopRecording() : startRecording());
$("rec-refresh").onclick = loadPorts;

$("take-save").onclick = async () => {
  const stamp = new Date().toISOString().slice(0, 16).replace("T", " ").replace(":", "-");
  const path = await T.dialog.save({ defaultPath: `Take ${stamp}.mid`, filters: MIDI_FILTER });
  if (!path) return;
  try {
    const saved = await invoke("save_take", { path, bpm: Number($("take-bpm").value) });
    const box = $("take-saved");
    box.innerHTML = `Saved <b>${esc(fileName(saved))}</b>.
      <div class="row" style="margin-top:8px">
        <button class="ghost" id="take-drums">Clean up drums</button>
        <button class="ghost" id="take-open">Open in MuseScore as is</button>
        <button class="ghost" id="take-reveal">Show in folder</button>
        <button class="ghost" id="take-inspect">Look inside</button>
      </div>`;
    box.classList.remove("hidden");
    $("take-reveal").onclick = () => T.opener.revealItemInDir(saved).catch(fail);
    if (musescore) wireMuseScoreButton("take-open", saved);
    else $("take-open").remove();
    $("take-drums").onclick = () => { setDrumFile(saved); show("drums"); };
    $("take-inspect").onclick = () => { inspectFile(saved); show("inspect"); };
  } catch (e) {
    fail(e);
  }
};
$("take-discard").onclick = async () => {
  await invoke("discard_take").catch(fail);
  $("take-card").classList.add("hidden");
};

// ---------- Drums ----------
let drumFile = null;
let profileFile = null; // a profile the user picked from disk

function profileSource() {
  const v = $("drum-profile").value;
  return v === "__file" ? { kind: "file", value: profileFile } : { kind: "builtin", value: v };
}

async function loadProfiles() {
  try {
    const list = await invoke("builtin_profiles");
    $("drum-profile").innerHTML = list
      .map((p) => `<option value="${esc(p.id)}">${esc(p.name)}</option>`)
      .join("");
    await describeProfile();
  } catch (e) {
    fail(e);
  }
}

async function describeProfile() {
  const view = $("drum-profile-view");
  try {
    const p = await invoke("describe_profile", { source: profileSource() });
    view.innerHTML = `
      ${p.description ? `<p>${esc(p.description)}</p>` : ""}
      <p class="hint">Reads ${p.input_channel ? "channel " + p.input_channel : "every channel"},
        writes drums on channel ${p.output_channel}. Notes not listed are ${esc(p.unmapped)}.</p>
      ${p.hihat ? `<p>${esc(p.hihat)}.</p>` : ""}
      <table><tr><th>Kit note</th><th>Becomes</th></tr>
      ${p.map.map((r) => `<tr><td>${r.from}</td><td>${r.to} · ${esc(r.to_name)}</td></tr>`).join("")}
      </table>`;
  } catch (e) {
    view.innerHTML = `<p class="warn">${esc(e)}</p>`;
  }
}

$("drum-profile").onchange = describeProfile;
$("drum-profile-file").onclick = async () => {
  const path = await T.dialog.open({
    filters: [{ name: "Drum profiles", extensions: ["yaml", "yml", "json"] }],
  });
  if (!path) return;
  profileFile = path;
  const sel = $("drum-profile");
  [...sel.options].filter((o) => o.value === "__file").forEach((o) => o.remove());
  sel.add(new Option(`File: ${fileName(path)}`, "__file"));
  sel.value = "__file";
  describeProfile();
};

function setDrumFile(path) {
  drumFile = path;
  $("drum-file").textContent = fileName(path);
  $("drum-go").disabled = false;
  if ($("drum-go-open")) $("drum-go-open").disabled = false;
  $("drum-result").classList.add("hidden");
}

$("drum-pick").onclick = async () => {
  const path = await T.dialog.open({ filters: MIDI_FILTER });
  if (path) setDrumFile(path);
};

$("drum-go").onclick = () => cleanUpDrums(false);
$("drum-go-open").onclick = () => cleanUpDrums(true);

async function cleanUpDrums(openAfter) {
  if (!drumFile) return;
  const suggested = await invoke("default_output", { input: drumFile });
  const output = await T.dialog.save({ defaultPath: suggested, filters: MIDI_FILTER });
  if (!output) return;
  try {
    const r = await invoke("remap", { input: drumFile, profile: profileSource(), output });
    const card = $("drum-result");
    const hats = r.hihat_closed + r.hihat_half + r.hihat_open;
    card.innerHTML = `
      <h2><span class="ok">✓</span> Saved ${esc(fileName(r.output))}</h2>
      <div class="stats">
        <div class="stat"><b>${r.hits}</b><span>hits</span></div>
        ${hats ? `<div class="stat"><b>${r.hihat_closed} / ${r.hihat_half} / ${r.hihat_open}</b><span>hi-hat closed / half / open</span></div>` : ""}
        <div class="stat"><b>${r.unmapped.reduce((s, u) => s + u.count, 0)}</b><span>hits not in the profile</span></div>
      </div>
      ${r.unmapped.length ? `<div class="warn">Some pads aren't in “${esc(r.profile)}” yet, so they were
        ${r.unmapped_dropped ? "left out" : "kept as they were"}:
        ${r.unmapped.map((u) => `note ${u.note} (${u.count}×)`).join(", ")}.
        Add them to your profile file to place them on the right drum.</div>` : ""}
      <details><summary>Every drum that was changed</summary>
        <table><tr><th>Kit note</th><th>Became</th><th class="num">Hits</th></tr>
        ${r.mapped.map(([f, t, n, c]) => `<tr><td>${f}</td><td>${t} · ${esc(n)}</td><td class="num">${c}</td></tr>`).join("")}
        </table></details>
      <div class="row" style="margin-top:14px">
        ${museScoreButton("drum-open")}
        <button class="ghost" id="drum-reveal">Show in folder</button>
      </div>`;
    card.classList.remove("hidden");
    $("drum-reveal").onclick = () => T.opener.revealItemInDir(r.output).catch(fail);
    wireMuseScoreButton("drum-open", r.output);
    if (openAfter) openInMuseScore(r.output);
  } catch (e) {
    fail(e);
  }
}

// ---------- Inspect ----------
async function inspectFile(path) {
  $("insp-file").textContent = fileName(path);
  try {
    const f = await invoke("inspect", { path });
    const notes = f.tracks.reduce((s, t) => s + t.channels.reduce((a, c) => a + c.notes, 0), 0);
    $("insp-result").innerHTML = `
      <div class="card">
        <div class="stats">
          <div class="stat"><b>${f.tracks.length}</b><span>${f.tracks.length === 1 ? "track" : "tracks"}</span></div>
          <div class="stat"><b>${notes}</b><span>notes</span></div>
          <div class="stat"><b>${f.bpm ? Math.round(f.bpm) : "–"}</b><span>BPM</span></div>
          <div class="stat"><b>${f.ticks_per_beat ?? "SMPTE"}</b><span>ticks per beat</span></div>
        </div>
      </div>
      ${f.tracks.map((t, i) => `
        <div class="card">
          <h2>Track ${i + 1}${t.name ? ": " + esc(t.name) : ""}</h2>
          ${t.channels.length ? "" : `<p class="hint">No notes or controllers.</p>`}
          ${t.channels.map((c) => `
            <h3>Channel ${c.channel}${c.channel === 10 ? " (drums)" : ""}:
              ${plural(c.notes, "note")}${c.notes ? `, ${esc(c.lowest)} to ${esc(c.highest)}` : ""}</h3>
            ${c.controllers.length ? `<p class="hint">Controllers: ${c.controllers.map(([n, k]) => `CC${n} ×${k}`).join(", ")}${
              c.controllers.some(([n]) => n === 4) ? " (CC4 is usually the hi-hat pedal)" : ""}</p>` : ""}
            ${c.hits.length ? `<details><summary>Notes played</summary><table>
              <tr><th>Note</th><th class="num">Times</th></tr>
              ${c.hits.map((h) => `<tr><td>${esc(h.name)}</td><td class="num">${h.count}</td></tr>`).join("")}
            </table></details>` : ""}`).join("")}
        </div>`).join("")}`;
  } catch (e) {
    $("insp-result").innerHTML = "";
    fail(e);
  }
}
$("insp-pick").onclick = async () => {
  const path = await T.dialog.open({ filters: MIDI_FILTER });
  if (path) inspectFile(path);
};

// ---------- Fretboard ----------
let instruments = [];

async function loadInstruments() {
  instruments = await invoke("instruments");
  $("fret-inst").innerHTML = instruments
    .map((i) => `<option value="${esc(i.id)}">${esc(i.name)}</option>`)
    .join("");
  drawFrets();
}

let fretTimer;
function drawFretsSoon() {
  clearTimeout(fretTimer);
  fretTimer = setTimeout(drawFrets, 150);
}

async function drawFrets() {
  const inst = instruments.find((i) => i.id === $("fret-inst").value);
  if (!inst) return;
  const capo = Math.max(0, Math.min(12, Number($("fret-capo").value) || 0));
  let res = null;
  try {
    res = await invoke("positions", {
      instrument: inst.id,
      note: $("fret-note").value,
      capo,
      tuning: $("fret-tuning").value || null,
    });
    $("fret-msg").textContent = res.positions.length
      ? `${res.note} can be played in ${plural(res.positions.length, "place")}.`
      : `${res.note} can't be played on this instrument${capo ? " with the capo there" : ""}.`;
  } catch (e) {
    $("fret-msg").textContent = String(e);
  }
  const strings = res ? res.strings : inst.strings;
  const frets = Math.min(inst.frets, 24);
  const hits = new Set((res?.positions ?? []).map(([s, f]) => `${s}:${f}`));
  const cols = `40px 28px repeat(${frets}, minmax(22px, 1fr))`;
  let html = `<div class="fb" style="grid-template-columns:${cols}">`;
  html += `<div class="cell head"></div><div class="cell head">0</div>`;
  for (let f = 1; f <= frets; f++) html += `<div class="cell head">${f}</div>`;
  strings.forEach((name, i) => {
    const s = i + 1;
    const start = inst.start_frets[i] ?? 0;
    html += `<div class="cell label">${esc(name)}</div>`;
    for (let f = 0; f <= frets; f++) {
      const cls = ["cell"];
      if (f === 0) cls.push("nut");
      if (f < start) cls.push("off");
      if (capo && f === capo && start === 0) cls.push("capo");
      const mark = hits.has(`${s}:${f}`) ? `<div class="mark">${f}</div>` : "";
      html += `<div class="${cls.join(" ")}">${mark}</div>`;
    }
  });
  $("fretboard").innerHTML = html + "</div>";
}
["fret-inst", "fret-capo"].forEach((id) => ($(id).onchange = drawFrets));
["fret-note", "fret-tuning", "fret-capo"].forEach((id) => ($(id).oninput = drawFretsSoon));

// ---------- Drag and drop ----------
T.webview.getCurrentWebview().onDragDropEvent((e) => {
  const p = e.payload;
  if (p.type === "enter" || p.type === "over") $("drop").classList.remove("hidden");
  else $("drop").classList.add("hidden");
  if (p.type !== "drop") return;
  const midi = (p.paths || []).find((x) => /\.midi?$/i.test(x));
  if (!midi) return toast("That's not a MIDI file (.mid or .midi).", true);
  const page = document.querySelector(".page.active").id;
  if (page === "inspect") inspectFile(midi);
  else {
    setDrumFile(midi);
    show("drums");
  }
});

// ---------- Start ----------
findMuseScore();
loadPorts();
loadProfiles();
loadInstruments().catch(fail);
