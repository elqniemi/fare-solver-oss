"use strict";

const $ = (id) => document.getElementById(id);
const els = {
  caseSelect: $("case-select"),
  caseDesc: $("case-desc"),
  policy: $("policy"),
  events: $("events"),
  at: $("at"),
  out: $("out"),
  summary: $("summary"),
  rawLabel: $("raw-label"),
  runInfo: $("run-info"),
  verdict: $("verdict"),
  status: $("status"),
  engine: $("engine"),
  bin: $("bin"),
  buttons: ["load-btn", "solve-btn", "explain-btn", "digest-btn", "conformance-btn"].map($),
};

// Expected decision of the last loaded case, for solve-output comparison.
let loadedCase = null;

const CASE_HINT = "pick a saved scenario, then LOAD to fill both editors";
const MAX_LISTED_CHARGES = 8;

const COVERAGE_TEXT = {
  covered: "covered — the fares in this decision pay for the whole journey",
  not_covered: "not covered — part of the journey has no fare that covers it",
  incomplete: "incomplete — a tap is missing, so the journey cannot be priced in full",
};

const FINALITY_TEXT = {
  provisional: "provisional — can still change if later or corrected events arrive",
  finalized: "finalized — the period is closed, this is the billed outcome",
  revised: "revised — a closed period was reopened and recomputed",
};

const SETTLEMENT_TEXT = {
  collect: (amount) => `collect ${amount} from the rider`,
  refund: (amount) => `refund ${amount} to the rider`,
};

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

function parseJson(text) {
  try {
    return JSON.parse(text);
  } catch {
    return null;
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

function fillLines(target, parts) {
  target.replaceChildren();
  for (const { text, cls } of parts) {
    const span = document.createElement("span");
    if (cls) span.className = cls;
    span.textContent = text;
    target.append(span);
  }
}

function renderOutput(parts) {
  fillLines(els.out, parts);
}

function renderSummary(parts) {
  fillLines(els.summary, parts);
  els.summary.hidden = parts.length === 0;
  els.rawLabel.hidden = parts.length === 0;
}

const line = (text, cls) => ({ text: `${text}\n`, cls });

const plural = (count, singular, many) =>
  `${count} ${count === 1 ? singular : (many ?? `${singular}s`)}`;

// Money is exact integer minor units: format it by integer division and
// zero-padding, never by dividing into a float.
function formatMinorUnits(minorUnits, currency) {
  if (!Number.isInteger(minorUnits)) return null;
  const units = Math.abs(minorUnits);
  const major = `${Math.trunc(units / 100)}.${String(units % 100).padStart(2, "0")}`;
  return `${minorUnits < 0 ? "-" : ""}${major}${currency ? ` ${currency}` : ""}`;
}

function formatMoney(amount) {
  if (!amount || typeof amount.currency !== "string") return null;
  return formatMinorUnits(amount.minor_units, amount.currency);
}

function formatInstant(value) {
  const match = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})/.exec(String(value ?? ""));
  return match ? `${match[1]} ${match[2]}` : String(value ?? "?");
}

function totalsByCurrency(entries) {
  const totals = new Map();
  for (const entry of entries) {
    const amount = entry.amount;
    if (!amount || !Number.isInteger(amount.minor_units)) continue;
    if (typeof amount.currency !== "string") continue;
    totals.set(amount.currency, (totals.get(amount.currency) ?? 0) + amount.minor_units);
  }
  return [...totals]
    .map(([currency, minorUnits]) => formatMinorUnits(minorUnits, currency))
    .join(" + ");
}

function summarizeCaps(decision, currency) {
  const lines = [];
  for (const entry of decision.ledger_delta) {
    if (entry?.type !== "cap_progress" && entry?.type !== "cap_reached") continue;
    const name = entry.accumulator_ref ?? "cap";
    const accumulated = formatMinorUnits(entry.details?.accumulated_minor, null);
    const threshold = formatMinorUnits(entry.details?.threshold_minor, currency);
    if (accumulated === null || threshold === null) continue;
    lines.push(
      entry.type === "cap_reached"
        ? line(`cap "${name}" reached: ${accumulated} of ${threshold} — the limit for this period is now hit`)
        : line(`cap "${name}": ${accumulated} of ${threshold} counted so far`, "dim"),
    );
  }
  return lines;
}

function summarizeDecision(text) {
  const decision = parseJson(text);
  if (!decision || typeof decision !== "object") return [];
  if (!Array.isArray(decision.ledger_delta)) return [];

  const charges = decision.ledger_delta.filter((entry) => entry?.type === "debit");
  const refunds = decision.ledger_delta.filter((entry) => entry?.type === "credit");
  const currency = charges.find((entry) => entry.amount?.currency)?.amount.currency ?? null;
  const chargeTotal = totalsByCurrency(charges);
  const lines = [];

  lines.push(
    line(
      charges.length === 0
        ? "no charge — this journey costs the rider nothing"
        : `${plural(charges.length, "charge")}${chargeTotal ? `, ${chargeTotal} in total` : ""}`,
      "ok",
    ),
  );
  for (const charge of charges.slice(0, MAX_LISTED_CHARGES)) {
    const product = charge.details?.product_ref ?? charge.product_ref ?? "fare";
    const amount = formatMoney(charge.amount) ?? "?";
    lines.push(line(`  ${formatInstant(charge.effective_at)}  ${product}  ${amount}`, "dim"));
  }
  if (charges.length > MAX_LISTED_CHARGES) {
    lines.push(line(`  … and ${charges.length - MAX_LISTED_CHARGES} more`, "dim"));
  }
  if (refunds.length > 0) {
    lines.push(line(`${plural(refunds.length, "refund")}, ${totalsByCurrency(refunds)} given back`));
  }

  lines.push(...summarizeCaps(decision, currency));

  for (const entitlement of decision.entitlements ?? []) {
    if (!entitlement?.product_ref) continue;
    lines.push(
      line(
        `grants ${entitlement.product_ref}: travel covered until ${formatInstant(entitlement.valid_until)}`,
      ),
    );
  }

  const settlement = decision.settlement_instruction;
  const settlementAmount = formatMoney(settlement?.amount);
  if (settlement?.action === "none") {
    lines.push(line("settlement: nothing to collect or refund"));
  } else if (SETTLEMENT_TEXT[settlement?.action] && settlementAmount !== null) {
    lines.push(line(`settlement: ${SETTLEMENT_TEXT[settlement.action](settlementAmount)}`, "ok"));
  }

  if (COVERAGE_TEXT[decision.coverage_status]) {
    lines.push(line(`coverage: ${COVERAGE_TEXT[decision.coverage_status]}`, "dim"));
  }
  if (FINALITY_TEXT[decision.finality]) {
    lines.push(line(`status: ${FINALITY_TEXT[decision.finality]}`, "dim"));
  }
  return lines;
}

function summarizeExplanation(text) {
  const explanation = parseJson(text);
  if (!explanation || !Array.isArray(explanation.nodes)) return [];
  const root = explanation.nodes.find((node) => node?.node_id === explanation.root_node_id);
  const lines = [
    line(`${plural(explanation.nodes.length, "reasoning step")} — each step names the rules and events behind it`, "ok"),
  ];
  if (root) {
    const rules = plural((root.rule_ids ?? []).length, "rule");
    const events = plural((root.event_ids ?? []).length, "event");
    const entries = plural((root.ledger_entry_ids ?? []).length, "ledger entry", "ledger entries");
    lines.push(line(`top step ${root.code ?? "?"}: ${rules}, ${events}, ${entries}`, "dim"));
  }
  return lines;
}

function summarizeDigest(text) {
  const digest = parseJson(text);
  if (!digest || typeof digest.authored_policy_digest !== "string") return [];
  const certificate = digest.resource_certificate ?? {};
  const counts = [certificate.product_count, certificate.cap_count, certificate.window_count];
  const lines = [
    line(`policy fingerprint: ${digest.authored_policy_digest}`, "ok"),
    line("the same rules always fingerprint to this value; any edit to them changes it", "dim"),
  ];
  if (counts.every(Number.isInteger)) {
    lines.push(
      line(
        `these rules define ${plural(counts[0], "product")}, ${plural(counts[1], "cap")}, ${plural(counts[2], "window")}`,
        "dim",
      ),
    );
  }
  return lines;
}

function summarizeConformance(result) {
  if (result.exitCode === 0) {
    const passed = /conformance: (\d+) cases passed/.exec(result.stdout ?? "");
    return passed
      ? [
          line(`PASSED — all ${passed[1]} saved scenarios produced exactly the decision recorded for them`, "ok"),
          line("every scenario pairs a policy and a journey with a fare decision derived by hand from the spec", "dim"),
        ]
      : [];
  }
  const mismatch = /conformance mismatch: (\S+)/.exec(result.stderr ?? "");
  return [
    line(
      mismatch
        ? `FAILED — scenario ${mismatch[1]} no longer produces its recorded decision: the engine's answer changed`
        : "FAILED — the corpus run did not finish; see the engine output below",
      "err",
    ),
  ];
}

const SUMMARIZERS = {
  solve: summarizeDecision,
  explain: summarizeExplanation,
  digest: summarizeDigest,
};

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
    els.caseDesc.textContent = CASE_HINT;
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
  els.verdict.title = "";
  setStatus(`loaded ${family}/${name} — press SOLVE`);
}

function describeRun(result) {
  const exit = `exit ${result.exitCode}`;
  const time = `${result.durationMs}ms`;
  return result.timedOut ? `${exit} · ${time} · TIMED OUT` : `${exit} · ${time}`;
}

function compareWithCase(stdout, summary, parts) {
  const ref = `${loadedCase.family}/${loadedCase.name}`;
  const expectedPath = `conformance/${ref}/expected-decision.json`;
  const expected = canonical(loadedCase.expectedDecision);
  const actual = canonical(stdout);
  els.verdict.title = `The decision above was compared, key order ignored, against ${expectedPath}.`;
  if (expected !== null && actual !== null && expected === actual) {
    els.verdict.textContent = `MATCH vs ${ref}`;
    els.verdict.className = "right ok";
    summary.push(line(`MATCH — identical to the decision recorded in ${expectedPath}`, "ok"));
    return;
  }
  els.verdict.textContent = `MISMATCH vs ${ref}`;
  els.verdict.className = "right err";
  summary.push(line(`MISMATCH — differs from the decision recorded in ${expectedPath}`, "err"));
  parts.push({ text: "\nDIFFERENCES (first 40 changed lines)\n", cls: "warn" });
  parts.push({ text: `- lines: expected, from ${expectedPath}\n`, cls: "diff-del" });
  parts.push({ text: "+ lines: actual, produced by this run\n", cls: "diff-add" });
  parts.push(...lineDiff(prettySorted(loadedCase.expectedDecision), prettySorted(stdout)));
}

async function run(command) {
  setBusy(true);
  setStatus(`running ${command}…`);
  els.verdict.textContent = "";
  els.verdict.className = "right";
  els.verdict.title = "";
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

    const summary =
      result.exitCode === 0 && result.stdout ? (SUMMARIZERS[command]?.(result.stdout) ?? []) : [];
    if (command === "solve" && result.exitCode === 0 && loadedCase) {
      compareWithCase(result.stdout, summary, parts);
    }
    renderSummary(summary);
    renderOutput(parts);
    setStatus(result.exitCode === 0 ? "done" : `failed (${describeRun(result)})`, result.exitCode === 0 ? "" : "err");
  } catch (error) {
    renderSummary([]);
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
  els.verdict.title = "";
  try {
    const result = await api("/api/conformance", { method: "POST" });
    els.runInfo.textContent = `conformance · ${describeRun(result)}`;
    renderSummary(summarizeConformance(result));
    renderOutput([
      ...(result.stderr ? [{ text: result.stderr, cls: "err" }] : []),
      { text: result.stdout || "(no output)\n", cls: result.exitCode === 0 ? "ok" : "" },
    ]);
    setStatus(result.exitCode === 0 ? "conformance passed" : "conformance FAILED", result.exitCode === 0 ? "" : "err");
  } catch (error) {
    renderSummary([]);
    renderOutput([{ text: String(error.message ?? error), cls: "err" }]);
    setStatus("error", "err");
  } finally {
    setBusy(false);
  }
}

$("load-btn").addEventListener("click", loadSelectedCase);
els.caseSelect.addEventListener("change", () => {
  const option = els.caseSelect.selectedOptions[0];
  els.caseDesc.textContent = option?.dataset.description || CASE_HINT;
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

els.caseDesc.textContent = CASE_HINT;
refreshMeta().catch(() => setStatus("cannot reach server", "err"));
refreshCases().catch(() => setStatus("cannot list conformance cases", "err"));
