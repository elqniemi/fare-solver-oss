#!/usr/bin/env node
// Local testbed for the fare-solver CLI: serves a single-page UI and shells
// out to the `fare` binary. Zero dependencies; binds to loopback only.

import { execFile } from "node:child_process";
import { promises as fs } from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "..", "..");
const corpusDir = path.join(repoRoot, "conformance");
const publicDir = path.join(here, "public");
const fareBin =
  process.env.FARE_BIN ?? path.join(repoRoot, "target", "debug", "fare");
const port = Number(process.env.PORT ?? 4321);

const CONTENT_TYPES = {
  ".html": "text/html; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
};

function runFare(args, timeoutMs = 30_000) {
  const startedAt = process.hrtime.bigint();
  return new Promise((resolve) => {
    execFile(
      fareBin,
      args,
      { timeout: timeoutMs, maxBuffer: 16 * 1024 * 1024 },
      (error, stdout, stderr) => {
        const durationMs =
          Number(process.hrtime.bigint() - startedAt) / 1_000_000;
        resolve({
          exitCode: error ? (error.code ?? -1) : 0,
          timedOut: Boolean(error?.killed),
          spawnError:
            error && typeof error.code === "string" ? error.message : null,
          stdout,
          stderr,
          durationMs: Math.round(durationMs * 10) / 10,
        });
      },
    );
  });
}

async function listCases() {
  const cases = [];
  const families = await fs.readdir(corpusDir, { withFileTypes: true });
  for (const family of families) {
    if (!family.isDirectory()) continue;
    const familyDir = path.join(corpusDir, family.name);
    for (const entry of await fs.readdir(familyDir, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      const caseDir = path.join(familyDir, entry.name);
      let manifest;
      try {
        manifest = JSON.parse(
          await fs.readFile(path.join(caseDir, "case.json"), "utf8"),
        );
      } catch {
        continue;
      }
      cases.push({
        family: family.name,
        name: entry.name,
        description: manifest.description ?? "",
        evaluationAt: manifest.evaluation_at ?? "",
      });
    }
  }
  cases.sort(
    (a, b) => a.family.localeCompare(b.family) || a.name.localeCompare(b.name),
  );
  return cases;
}

async function loadCase(family, name) {
  if (!/^[\w.-]+$/.test(family) || !/^[\w.-]+$/.test(name)) {
    throw new Error("invalid case reference");
  }
  const caseDir = path.join(corpusDir, family, name);
  const [manifest, policy, events, expected] = await Promise.all([
    fs.readFile(path.join(caseDir, "case.json"), "utf8"),
    fs.readFile(path.join(caseDir, "policy.json"), "utf8"),
    fs.readFile(path.join(caseDir, "events.json"), "utf8"),
    fs.readFile(path.join(caseDir, "expected-decision.json"), "utf8"),
  ]);
  const parsed = JSON.parse(manifest);
  return {
    family,
    name,
    description: parsed.description ?? "",
    evaluationAt: parsed.evaluation_at ?? "",
    policy,
    events,
    expectedDecision: expected,
  };
}

async function runCommand({ command, policy, events, at }) {
  const workDir = await fs.mkdtemp(path.join(os.tmpdir(), "fare-testbed-"));
  try {
    const policyPath = path.join(workDir, "policy.json");
    const eventsPath = path.join(workDir, "events.json");
    await fs.writeFile(policyPath, policy ?? "");
    if (command === "digest") {
      return await runFare(["policy", "digest", policyPath]);
    }
    await fs.writeFile(eventsPath, events ?? "");
    if (command !== "solve" && command !== "explain") {
      throw new Error("command must be solve, explain, or digest");
    }
    if (!at) throw new Error("solve and explain require --at");
    return await runFare([command, policyPath, eventsPath, "--at", at]);
  } finally {
    await fs.rm(workDir, { recursive: true, force: true });
  }
}

function json(res, status, body) {
  res.writeHead(status, { "content-type": "application/json; charset=utf-8" });
  res.end(JSON.stringify(body));
}

async function readBody(req) {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  return JSON.parse(Buffer.concat(chunks).toString("utf8") || "{}");
}

async function serveStatic(res, urlPath) {
  const relative = urlPath === "/" ? "index.html" : urlPath.slice(1);
  const filePath = path.join(publicDir, relative);
  if (!filePath.startsWith(publicDir + path.sep)) {
    return json(res, 404, { error: "not found" });
  }
  try {
    const body = await fs.readFile(filePath);
    res.writeHead(200, {
      "content-type":
        CONTENT_TYPES[path.extname(filePath)] ?? "application/octet-stream",
    });
    res.end(body);
  } catch {
    json(res, 404, { error: "not found" });
  }
}

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, "http://localhost");
  try {
    if (req.method === "GET" && url.pathname === "/api/meta") {
      const version = await runFare([]);
      return json(res, 200, {
        engine: version.stdout.trim() || null,
        binary: fareBin,
        binaryFound: version.spawnError === null,
        corpus: corpusDir,
      });
    }
    if (req.method === "GET" && url.pathname === "/api/cases") {
      return json(res, 200, { cases: await listCases() });
    }
    if (req.method === "GET" && url.pathname === "/api/case") {
      const family = url.searchParams.get("family") ?? "";
      const name = url.searchParams.get("name") ?? "";
      return json(res, 200, await loadCase(family, name));
    }
    if (req.method === "POST" && url.pathname === "/api/run") {
      return json(res, 200, await runCommand(await readBody(req)));
    }
    if (req.method === "POST" && url.pathname === "/api/conformance") {
      return json(
        res,
        200,
        await runFare(["conformance", "run", corpusDir], 120_000),
      );
    }
    if (req.method === "GET") return serveStatic(res, url.pathname);
    return json(res, 405, { error: "method not allowed" });
  } catch (error) {
    return json(res, 400, { error: String(error.message ?? error) });
  }
});

server.listen(port, "127.0.0.1", async () => {
  console.log(`fare-solver testbed: http://127.0.0.1:${port}`);
  try {
    await fs.access(fareBin);
  } catch {
    console.warn(
      `warning: ${fareBin} not found — run \`cargo build -p fare-solver-cli\` (or set FARE_BIN)`,
    );
  }
});
