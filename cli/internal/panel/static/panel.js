// SPDX-License-Identifier: Apache-2.0
"use strict";
const $ = (id) => document.getElementById(id);
let busy = false;
let frameURL = "";
let hintText = {}; // check id -> last hint text shown
let view = ""; // "lab" | "course"; chosen on the first load
let hasLab = false;
let course = null; // last /api/course document
let selected = ""; // lab id selected on the map
let resuming = ""; // lab id being resumed (long-running POST)
let resumeError = "";

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text; // never innerHTML: everything shown is data
  return e;
}

function showError(msg) {
  $("error").hidden = !msg;
  $("error").textContent = msg || "";
}

async function api(method, path, payload) {
  const post = method === "POST";
  const r = await fetch(path, { method, headers: post ? { "Content-Type": "application/json" } : {}, body: post ? JSON.stringify(payload || {}) : undefined });
  const body = await r.json().catch(() => ({}));
  if (!r.ok) {
    const err = new Error(body.error || r.statusText);
    err.status = r.status;
    throw err;
  }
  return body;
}

function render(d) {
  $("title").textContent = d.title;
  $("meta").textContent = d.lab + " | " + d.name + " | context " + (d.context || "(current)");
  const tasks = $("tasks");
  tasks.replaceChildren();
  for (const t of d.tasks) {
    const box = el("div", "task" + (t.id === d.current_task ? " current" : ""));
    const h = el("h2");
    h.append(el("span", "", t.title));
    const run = el("button", "", "Run checks");
    run.disabled = busy;
    run.onclick = () => act("POST", "/api/check?task=" + encodeURIComponent(t.id));
    h.append(run);
    box.append(h);
    if (t.readme) {
      const det = el("details");
      det.append(el("summary", "", "Task text"), el("pre", "", t.readme));
      box.append(det);
    }
    for (const c of t.checks) {
      const row = el("div", "check");
      row.append(el("span", "badge " + c.result, c.result), document.createTextNode(" " + c.desc + " "));
      if (c.result === "fail") {
        const hb = el("button", "", "Hint (" + c.hints + "/" + c.hints_total + ")");
        hb.disabled = busy || c.hints_total === 0;
        hb.onclick = () => act("POST", "/api/hint?check=" + encodeURIComponent(c.id), c.id);
        row.append(hb);
      }
      if (c.result === "fail" && c.reason) row.append(el("div", "reason", c.reason));
      if (hintText[c.id] && c.result !== "pass") row.append(el("div", "hint", hintText[c.id]));
      box.append(row);
    }
    tasks.append(box);
  }
  const top = $("topology");
  if (d.telemetry && d.grafana_url) {
    if (frameURL !== d.grafana_url) {
      frameURL = d.grafana_url;
      top.replaceChildren();
      const f = el("iframe");
      f.title = "Topology dashboard";
      f.src = d.grafana_url.replace(/\/+$/, "") + "/d/mira-topology?kiosk&refresh=2s";
      top.append(f);
    }
  } else {
    frameURL = "";
    top.replaceChildren(el("div", "note", "Telemetry is off for this lab. Start it with telemetry (the default of `mira lab start <lab>`, without --no-telemetry) to see the live topology here."));
  }
}

async function refresh() {
  try {
    const d = await api("GET", "/api/status");
    hasLab = true;
    if (!view) view = "lab";
    render(d);
    showError("");
  } catch (e) {
    if (e.status === 404) {
      hasLab = false;
      if (!view) view = "course";
      renderNoLab();
      showError("");
    } else {
      hasLab = true; // state unknown: do not offer Start
      showError(e.message);
    }
  }
  applyView();
}

function renderNoLab() {
  $("title").textContent = "mira";
  $("meta").textContent = "no active lab";
  $("tasks").replaceChildren(el("div", "note", "No lab is running. Pick one on the Course tab, or run `mira lab start <lab>`."));
  $("topology").replaceChildren();
  frameURL = "";
}

async function act(method, path, checkID) {
  busy = true;
  showError("");
  await refresh();
  try {
    const r = await api(method, path);
    if (checkID) hintText[checkID] = r.text;
  } catch (e) {
    showError(e.message);
  }
  busy = false;
  await refresh();
}

function applyView() {
  $("labview").hidden = view !== "lab";
  $("courseview").hidden = view !== "course";
  $("tab-lab").setAttribute("aria-pressed", String(view === "lab"));
  $("tab-course").setAttribute("aria-pressed", String(view === "course"));
}

function setView(v) {
  view = v;
  applyView();
  if (v === "course") loadCourse();
  else refresh();
}

// ---- Course view ----

const GLYPH = { done: "\u2713", in_progress: "\u25D0", not_started: "\u25CB" };
const STATUS_TEXT = { done: "done", in_progress: "in progress", not_started: "not started" };

async function loadCourse() {
  try {
    course = await api("GET", "/api/course");
    if (!selected || !course.labs.some((l) => l.id === selected)) {
      const cur = course.labs.find((l) => l.status === "in_progress") || course.labs.find((l) => l.status !== "done") || course.labs[0];
      selected = cur ? cur.id : "";
    }
    renderCourse();
    if (view === "course") showError("");
  } catch (e) {
    if (view === "course") showError(e.message);
  }
}

function labByID(id) {
  return course.labs.find((l) => l.id === id);
}

function plural(n, one, many) {
  return n + " " + (n === 1 ? one : many);
}

function renderCourse() {
  if (!course) return;
  const sum = $("course-summary");
  sum.replaceChildren(document.createTextNode(course.done + " of " + course.total + " labs done"),
    el("span", "", "  \u00B7  hints " + course.hints + "  \u00B7  assisted " + course.assisted));
  const nodes = $("nodes");
  nodes.replaceChildren();
  for (const l of course.labs) {
    const n = el("button", "node " + l.status);
    n.type = "button";
    n.id = "node-" + l.id;
    n.setAttribute("aria-pressed", String(l.id === selected));
    n.setAttribute("aria-label", l.module + " " + l.title + ", " + STATUS_TEXT[l.status] + ", " + l.tasks_done + " of " + l.tasks + " tasks");
    const top = el("div", "mod");
    top.append(el("span", "", l.module));
    const g = el("span", "glyph", GLYPH[l.status] || GLYPH.not_started);
    if (l.assisted > 0) g.append(el("span", "diamond", "\u25C6"));
    top.append(g);
    n.append(top, el("div", "ttl", l.title));
    const pr = el("progress");
    pr.max = Math.max(l.tasks, 1);
    pr.value = l.tasks_done;
    n.append(pr);
    let sub = l.status === "not_started" ? plural(l.tasks, "task", "tasks") : l.tasks_done + "/" + l.tasks + " tasks";
    if (l.status !== "done" && l.recommended_first && l.recommended_first.length) {
      sub = "recommended first: " + l.recommended_first.map((id) => (labByID(id) || { module: id }).module).join(", ");
    }
    n.append(el("div", "sub", sub));
    n.onclick = () => { selected = l.id; resumeError = ""; renderCourse(); };
    nodes.append(n);
  }
  renderDetail();
  requestAnimationFrame(drawEdges);
}

const SVGNS = "http://www.w3.org/2000/svg";

function drawEdges() {
  const svg = $("edges");
  svg.replaceChildren();
  if (!course || $("courseview").hidden) return;
  const base = $("map").getBoundingClientRect();
  for (let i = 1; i < course.labs.length; i++) { // the path itself: module order, drawn where two nodes share a row
    const a = $("node-" + course.labs[i - 1].id).getBoundingClientRect(), b = $("node-" + course.labs[i].id).getBoundingClientRect();
    if (Math.abs(a.top - b.top) >= 4) continue;
    const p = document.createElementNS(SVGNS, "path");
    const y = a.top + a.height / 2 - base.top;
    p.setAttribute("d", "M" + (a.right - base.left) + " " + y + " L" + (b.left - base.left) + " " + y);
    svg.append(p);
  }
  for (const l of course.labs) {
    const to = $("node-" + l.id);
    for (const rid of l.requires || []) {
      const from = $("node-" + rid);
      const src = labByID(rid);
      if (!from || !to || !src) continue;
      const a = from.getBoundingClientRect(), b = to.getBoundingClientRect();
      let d;
      if (Math.abs(a.top - b.top) < 4) { // same row: side to side
        const x1 = a.right - base.left, x2 = b.left - base.left, y = a.top + a.height / 2 - base.top;
        d = "M" + x1 + " " + y + " L" + x2 + " " + y;
      } else {
        const x1 = a.left + a.width / 2 - base.left, y1 = a.bottom - base.top;
        const x2 = b.left + b.width / 2 - base.left, y2 = b.top - base.top;
        const my = (y1 + y2) / 2;
        d = "M" + x1 + " " + y1 + " C" + x1 + " " + my + " " + x2 + " " + my + " " + x2 + " " + y2;
      }
      const p = document.createElementNS(SVGNS, "path");
      p.setAttribute("d", d);
      if (src.status !== "done") p.setAttribute("class", "dashed");
      svg.append(p);
    }
  }
}

function renderDetail() {
  const box = $("detail");
  box.replaceChildren();
  const l = course && selected ? labByID(selected) : null;
  if (!l) {
    box.append(el("div", "", "Select a lab on the map."));
    return;
  }
  box.append(el("div", "mod", l.module + "  \u00B7  " + GLYPH[l.status] + " " + STATUS_TEXT[l.status]), el("h2", "", l.title));
  if (l.summary) box.append(el("p", "", l.summary));
  const pr = el("progress");
  pr.max = Math.max(l.tasks, 1);
  pr.value = l.tasks_done;
  box.append(pr);
  const ol = el("ol");
  for (const t of l.task_list || []) {
    const state = t.done ? "done" : (l.status === "in_progress" && t.id === l.current_task ? "in_progress" : "not_started");
    const li = el("li", state === "in_progress" ? "cur" : "");
    const txt = el("span", "", t.title || t.id);
    const meta = [t.passed + "/" + t.checks + " checks"];
    if (t.hints) meta.push(plural(t.hints, "hint", "hints"));
    if (t.assisted) meta.push(t.assisted + " assisted");
    if (t.replayed) meta.push(t.replayed + " replayed");
    txt.append(el("div", "sub", meta.join(" \u00B7 ")));
    li.append(el("span", "glyph " + state, GLYPH[state]), txt);
    ol.append(li);
  }
  box.append(ol);
  const counts = el("div", "counts");
  counts.append(el("span", "", plural(l.hints, "hint", "hints")), el("span", "", l.assisted + " assisted"), el("span", "", l.replayed + " replayed"));
  box.append(counts);
  if (l.status !== "done" && l.recommended_first && l.recommended_first.length) {
    box.append(el("div", "warn", "Recommended first: " + l.recommended_first.map((id) => (labByID(id) || { module: id, title: "" }).module + " " + (labByID(id) || { title: "" }).title).join(", ") + " (advisory, not required)."));
  }
  if (l.updated) box.append(el("div", "warn", "This lab was updated since you last worked on it. Your progress is kept."));
  const label = l.status === "in_progress" ? "Resume" + (l.current_task ? " at " + l.current_task : "") : l.status === "done" ? "Start again" : "Start";
  const b = el("button", "primary", resuming === l.id ? "Starting\u2026" : label);
  b.disabled = !!resuming || hasLab;
  b.onclick = () => resume(l.id);
  box.append(b);
  if (hasLab) box.append(el("div", "busy-note", "A lab is already running. Stop it with `mira lab stop` first."));
  if (resuming) box.append(el("div", "busy-note", "Starting the lab and replaying earlier tasks. This can take a few minutes."));
  if (resumeError) box.append(el("div", "warn", resumeError));
}

async function resume(id) {
  resuming = id;
  resumeError = "";
  renderDetail();
  try {
    await api("POST", "/api/course/resume", { lab: id });
    resuming = "";
    hasLab = true;
    view = "lab";
    await refresh();
  } catch (e) {
    resuming = "";
    resumeError = e.message;
    renderDetail();
    loadCourse();
  }
}

$("tab-lab").onclick = () => setView("lab");
$("tab-course").onclick = () => setView("course");
window.addEventListener("resize", drawEdges);

(async () => {
  await refresh();
  if (view === "course") loadCourse();
})();
setInterval(() => {
  if (busy || resuming) return;
  refresh();
  if (view === "course") loadCourse();
}, 5000);
