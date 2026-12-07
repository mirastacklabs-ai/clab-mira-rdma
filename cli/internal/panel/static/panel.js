// SPDX-License-Identifier: Apache-2.0
"use strict";
const $ = (id) => document.getElementById(id);
let busy = false;
let frameURL = "";
let hintText = {}; // check id -> last hint text shown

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

async function api(method, path) {
  const r = await fetch(path, { method, headers: method === "POST" ? { "Content-Type": "application/json" } : {}, body: method === "POST" ? "{}" : undefined });
  const body = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(body.error || r.statusText);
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
    render(await api("GET", "/api/status"));
    showError("");
  } catch (e) {
    showError(e.message);
  }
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

refresh();
setInterval(() => { if (!busy) refresh(); }, 5000);
