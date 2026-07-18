"use strict";

const $ = (id) => document.getElementById(id);
const els = {
  caseSelect: $("case-select"),
  caseDesc: $("case-desc"),
  policy: $("policy"),
  events: $("events"),
  at: $("at"),
  out: $("out"),
  runInfo: $("run-info"),
  verdict: $("verdict"),
  status: $("status"),
  engine: $("engine"),
  bin: $("bin"),
  buttons: ["load-btn", "solve-btn", "explain-btn", "digest-btn", "conformance-btn"].map($),
};

// Expected decision of the last loaded case, for solve-output comparison.
let loadedCase = null;

function setStatus(text, cls) {
  els.status.textContent = text;
  els.status.className = cls ?? "";
}

function setBusy(busy) {
  for (const button of els.buttons) button.disabled = busy;
}

function prettyJson(text) {
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

// Key-order-insensitive form: the engine emits sorted-key canonical JSON,
// while expected-decision.json files keep authored key order.
function sortKeys(value) {
  if (Array.isArray(value)) return value.map(sortKeys);
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.keys(value)
        .sort()
        .map((key) => [key, sortKeys(value[key])]),
    );
  }
  return value;
}

function canonical(text) {
  try {
    return JSON.stringify(sortKeys(JSON.parse(text)));
  } catch {
    return null;
  }
}

function prettySorted(text) {
  try {
    return JSON.stringify(sortKeys(JSON.parse(text)), null, 2);
  } catch {
    return text;
  }
}

function renderOutput(parts) {
  els.out.replaceChildren();
  for (const { text, cls } of parts) {
    const span = document.createElement("span");
    if (cls) span.className = cls;
    span.textContent = text;
    els.out.append(span);
  }
}

function lineDiff(expected, actual) {
  const a = expected.split("\n");
  const b = actual.split("\n");
  const lines = [];
  const max = Math.max(a.length, b.length);
  let shown = 0;
  for (let i = 0; i < max && shown < 40; i++) {
    if (a[i] === b[i]) continue;
    if (a[i] !== undefined) lines.push({ text: `- ${a[i]}\n`, cls: "diff-del" });
    if (b[i] !== undefined) lines.push({ text: `+ ${b[i]}\n`, cls: "diff-add" });
    shown++;
  }
  return lines;
}

async function api(path, options) {
  const res = await fetch(path, options);
  const body = await res.json();
  if (!res.ok) throw new Error(body.error ?? `${res.status}`);
  return body;
}

async function refreshMeta() {
  const meta = await api("/api/meta");
  els.engine.textContent = meta.binaryFound
    ? `engine: ${meta.engine ?? "?"}`
    : "engine: BINARY NOT FOUND";
  els.engine.className = meta.binaryFound ? "right dim" : "right err";
  els.bin.textContent = meta.binary;
}

async function refreshCases() {
  const { cases } = await api("/api/cases");
  const groups = new Map();
  for (const c of cases) {
    if (!groups.has(c.family)) {
      const group = document.createElement("optgroup");
      group.label = c.family;
      groups.set(c.family, group);
      els.caseSelect.append(group);
    }
    const option = document.createElement("option");
    option.value = `${c.family}/${c.name}`;
    option.textContent = c.name;
    option.dataset.description = c.description;
    groups.get(c.family).append(option);
  }
}

async function loadSelectedCase() {
  const value = els.caseSelect.value;
  if (!value) {
    loadedCase = null;
    els.caseDesc.textContent = "";
    return;
  }
  const [family, name] = value.split("/");
  const data = await api(`/api/case?family=${family}&name=${name}`);
  els.policy.value = prettyJson(data.policy);
  els.events.value = prettyJson(data.events);
  els.at.value = data.evaluationAt;
  els.caseDesc.textContent = data.description;
  loadedCase = data;
  els.verdict.textContent = "";
  setStatus(`loaded ${family}/${name}`);
}

function describeRun(result) {
  const exit = `exit ${result.exitCode}`;
  const time = `${result.durationMs}ms`;
  return result.timedOut ? `${exit} · ${time} · TIMED OUT` : `${exit} · ${time}`;
}

async function run(command) {
  setBusy(true);
  setStatus(`running ${command}…`);
  els.verdict.textContent = "";
  els.verdict.className = "right";
  try {
    const result = await api("/api/run", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        command,
        policy: els.policy.value,
        events: els.events.value,
        at: els.at.value.trim(),
      }),
    });
    els.runInfo.textContent = `${command} · ${describeRun(result)}`;
    const parts = [];
    if (result.spawnError) parts.push({ text: `${result.spawnError}\n`, cls: "err" });
    if (result.stderr) parts.push({ text: result.stderr, cls: "err" });
    if (result.stdout) parts.push({ text: prettyJson(result.stdout) + "\n" });

    if (command === "solve" && result.exitCode === 0 && loadedCase) {
      const expected = canonical(loadedCase.expectedDecision);
      const actual = canonical(result.stdout);
      const ref = `${loadedCase.family}/${loadedCase.name}`;
      if (expected !== null && actual !== null && expected === actual) {
        els.verdict.textContent = `MATCH vs ${ref}`;
        els.verdict.className = "right ok";
      } else {
        els.verdict.textContent = `MISMATCH vs ${ref}`;
        els.verdict.className = "right err";
        parts.push({ text: "\n--- diff (expected / actual) ---\n", cls: "warn" });
        parts.push(...lineDiff(prettySorted(loadedCase.expectedDecision), prettySorted(result.stdout)));
      }
    }
    renderOutput(parts);
    setStatus(result.exitCode === 0 ? "done" : `failed (${describeRun(result)})`, result.exitCode === 0 ? "" : "err");
  } catch (error) {
    renderOutput([{ text: String(error.message ?? error), cls: "err" }]);
    setStatus("error", "err");
  } finally {
    setBusy(false);
  }
}

async function runConformance() {
  setBusy(true);
  setStatus("running conformance corpus…");
  els.verdict.textContent = "";
  try {
    const result = await api("/api/conformance", { method: "POST" });
    els.runInfo.textContent = `conformance · ${describeRun(result)}`;
    renderOutput([
      ...(result.stderr ? [{ text: result.stderr, cls: "err" }] : []),
      { text: result.stdout || "(no output)\n", cls: result.exitCode === 0 ? "ok" : "" },
    ]);
    setStatus(result.exitCode === 0 ? "conformance passed" : "conformance FAILED", result.exitCode === 0 ? "" : "err");
  } catch (error) {
    renderOutput([{ text: String(error.message ?? error), cls: "err" }]);
    setStatus("error", "err");
  } finally {
    setBusy(false);
  }
}

$("load-btn").addEventListener("click", loadSelectedCase);
els.caseSelect.addEventListener("change", () => {
  const option = els.caseSelect.selectedOptions[0];
  els.caseDesc.textContent = option?.dataset.description ?? "";
});
$("solve-btn").addEventListener("click", () => run("solve"));
$("explain-btn").addEventListener("click", () => run("explain"));
$("digest-btn").addEventListener("click", () => run("digest"));
$("conformance-btn").addEventListener("click", runConformance);
document.addEventListener("keydown", (event) => {
  if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
    event.preventDefault();
    run("solve");
  }
});

refreshMeta().catch(() => setStatus("cannot reach server", "err"));
refreshCases().catch(() => setStatus("cannot list conformance cases", "err"));
