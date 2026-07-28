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
  summaryLabel: $("summary-label"),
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

// The engine fixes no currency exponent — the policy package decides one. Only
// currencies whose exponent is known here may be printed as major units.
const EXPONENT_2_CURRENCIES = new Set(["EUR", "USD", "GBP"]);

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

const FAILURE_TEXT = {
  policy_compile_failed: "the policy did not compile",
  INVALID_EVALUATION_TIME: "the AT timestamp was rejected",
  INVALID_ARGUMENT: "the engine rejected the policy or the events",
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
  const empty = parts.length === 0;
  els.summary.hidden = empty;
  els.summaryLabel.hidden = empty;
  els.rawLabel.hidden = empty;
}

const line = (text, cls) => ({ text: `${text}\n`, cls });

const plural = (count, singular, many) =>
  `${count} ${count === 1 ? singular : (many ?? `${singular}s`)}`;

const size = (value) => (Array.isArray(value) ? value.length : 0);

// Amounts are exact integers; the decision schema also allows integer-valued
// strings for detail fields, so both are accepted and nothing else.
function toMinorUnits(value) {
  if (Number.isInteger(value)) return value;
  if (typeof value === "string" && /^-?\d{1,15}$/.test(value)) return Number(value);
  return null;
}

function formatUnits(value, currency) {
  const minorUnits = toMinorUnits(value);
  if (minorUnits === null) return null;
  const sign = minorUnits < 0 ? "-" : "";
  const units = Math.abs(minorUnits);
  if (!EXPONENT_2_CURRENCIES.has(currency)) return `${sign}${units} minor units`;
  return `${sign}${Math.trunc(units / 100)}.${String(units % 100).padStart(2, "0")}`;
}

function formatMoney(amount) {
  if (!amount || typeof amount.currency !== "string") return null;
  const units = formatUnits(amount.minor_units, amount.currency);
  return units === null ? null : `${units} ${amount.currency}`;
}

function formatInstant(value) {
  const text = String(value ?? "?");
  const match = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})(?::\d{2}(?:\.\d+)?)?(Z|[+-]\d{2}:\d{2})$/.exec(text);
  if (!match) return text;
  return `${match[1]} ${match[2]} ${match[3] === "Z" ? "UTC" : match[3]}`;
}

function totalsByCurrency(entries) {
  const totals = new Map();
  for (const entry of entries) {
    const currency = entry.amount?.currency;
    const minorUnits = toMinorUnits(entry.amount?.minor_units);
    if (typeof currency !== "string" || minorUnits === null) continue;
    totals.set(currency, (totals.get(currency) ?? 0) + minorUnits);
  }
  return [...totals]
    .map(([currency, minorUnits]) => formatMoney({ minor_units: minorUnits, currency }))
    .filter((text) => text !== null)
    .join(" + ");
}

function summarizeCaps(entries, currency) {
  const lines = [];
  for (const entry of entries) {
    if (entry.type !== "cap_progress" && entry.type !== "cap_reached") continue;
    const name = entry.accumulator_ref ?? "cap";
    const accumulated = formatUnits(entry.details?.accumulated_minor, currency);
    const threshold = formatMoney({ minor_units: entry.details?.threshold_minor, currency });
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

  const entries = decision.ledger_delta.filter((entry) => entry && typeof entry === "object");
  const charges = entries.filter((entry) => entry.type === "debit");
  const credits = entries.filter((entry) => entry.type === "credit");
  const others = entries.filter(
    (entry) => entry.amount && entry.type !== "debit" && entry.type !== "credit",
  );
  const currency = entries.find((entry) => entry.amount?.currency)?.amount.currency ?? null;
  const lines = [];

  if (charges.length > 0) {
    const total = totalsByCurrency(charges);
    lines.push(
      line(`${plural(charges.length, "charge")}${total ? `, ${total} charged in total` : ""}`, "ok"),
    );
  } else if (decision.coverage_status === "covered") {
    lines.push(line("no charge — this journey costs the rider nothing", "ok"));
  }
  for (const charge of charges.slice(0, MAX_LISTED_CHARGES)) {
    const product = charge.details?.product_ref ?? charge.product_ref ?? "fare";
    const amount = formatMoney(charge.amount) ?? "?";
    lines.push(line(`  ${formatInstant(charge.effective_at)}  ${product}  ${amount}`, "dim"));
  }
  if (charges.length > MAX_LISTED_CHARGES) {
    lines.push(line(`  … and ${charges.length - MAX_LISTED_CHARGES} more`, "dim"));
  }
  if (credits.length > 0) {
    const total = totalsByCurrency(credits);
    lines.push(
      line(`${plural(credits.length, "credit")}${total ? `, ${total}` : ""} off what the rider owes`),
    );
  }
  if (others.length > 0) {
    const kinds = [...new Set(others.map((entry) => entry.type))].join(", ");
    const total = totalsByCurrency(others);
    lines.push(
      line(
        `${plural(others.length, "further money entry", "further money entries")} (${kinds})${total ? `, ${total}` : ""}`,
        "dim",
      ),
    );
  }

  lines.push(...summarizeCaps(entries, currency));

  const entitlements = Array.isArray(decision.entitlements) ? decision.entitlements : [];
  for (const entitlement of entitlements) {
    if (!entitlement?.product_ref) continue;
    lines.push(
      line(
        `grants ${entitlement.product_ref}: travel covered up to, not including ${formatInstant(entitlement.valid_until)}`,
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
    line(
      `${plural(explanation.nodes.length, "reasoning step")} — no amounts here, only which rules and events produced the decision`,
      "ok",
    ),
  ];
  if (root) {
    const rules = plural(size(root.rule_ids), "rule");
    const events = plural(size(root.event_ids), "event");
    const entries = plural(size(root.ledger_entry_ids), "ledger entry", "ledger entries");
    lines.push(line(`top step cites ${rules}, ${events}, ${entries}`, "dim"));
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

function summarizeFailure(result) {
  const payload = parseJson(result.stderr) ?? parseJson(result.stdout);
  if (!payload || typeof payload !== "object") return [];
  const subject = FAILURE_TEXT[payload.error] ?? `the run failed (${payload.error ?? "unknown error"})`;
  const issues = Array.isArray(payload.issues) ? payload.issues : [];
  const first = issues.find((issue) => typeof issue?.message === "string")?.message;
  if (issues.length > 0) {
    return [line(`${subject} — ${plural(issues.length, "issue")}${first ? `; first: ${first}` : ""}`, "err")];
  }
  return [line(typeof payload.message === "string" ? `${subject} — ${payload.message}` : subject, "err")];
}

const SUMMARIZERS = {
  solve: summarizeDecision,
  explain: summarizeExplanation,
  digest: summarizeDigest,
};

// A summary is a convenience: never let it hide the engine's own output.
function safeSummary(build) {
  try {
    return build() ?? [];
  } catch {
    return [];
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

function clearVerdict() {
  els.verdict.textContent = "";
  els.verdict.className = "right";
  els.verdict.title = "";
}

async function loadSelectedCase() {
  const value = els.caseSelect.value;
  if (!value) {
    loadedCase = null;
    els.caseDesc.textContent = CASE_HINT;
    clearVerdict();
    return;
  }
  const [family, name] = value.split("/");
  const data = await api(`/api/case?family=${family}&name=${name}`);
  els.policy.value = prettyJson(data.policy);
  els.events.value = prettyJson(data.events);
  els.at.value = data.evaluationAt;
  els.caseDesc.textContent = data.description;
  loadedCase = data;
  clearVerdict();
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
  clearVerdict();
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
      result.exitCode === 0
        ? safeSummary(() => (result.stdout ? SUMMARIZERS[command]?.(result.stdout) : []))
        : safeSummary(() => summarizeFailure(result));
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
  clearVerdict();
  try {
    const result = await api("/api/conformance", { method: "POST" });
    els.runInfo.textContent = `conformance · ${describeRun(result)}`;
    renderSummary(safeSummary(() => summarizeConformance(result)));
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
  if (!els.caseSelect.value) {
    loadedCase = null;
    clearVerdict();
  }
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
