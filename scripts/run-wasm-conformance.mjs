#!/usr/bin/env node

import fs from "node:fs";
import path from "node:path";

const [, , modulePath, outputDirectory] = process.argv;
if (modulePath === undefined || outputDirectory === undefined || process.argv.length !== 4) {
  throw new Error("usage: run-wasm-conformance.mjs <module.wasm> <empty-output-directory>");
}

if (fs.existsSync(outputDirectory) && fs.readdirSync(outputDirectory).length !== 0) {
  throw new Error(`output directory is not empty: ${outputDirectory}`);
}
fs.mkdirSync(outputDirectory, { recursive: true });

const moduleBytes = fs.readFileSync(modulePath);
const conformanceOnlyImports = {
  __wbindgen_placeholder__: {
    __wbindgen_describe() {},
  },
  __wbindgen_externref_xform__: {
    __wbindgen_externref_table_grow() {
      return -1;
    },
    __wbindgen_externref_table_set_null() {},
  },
};
const { instance } = await WebAssembly.instantiate(moduleBytes, conformanceOnlyImports);
const exports = instance.exports;
const requiredExports = [
  "fare_solver_conformance_case_count",
  "fare_solver_conformance_case_name_len",
  "fare_solver_conformance_case_name_byte",
  "fare_solver_conformance_output_len",
  "fare_solver_conformance_output_byte",
];
for (const name of requiredExports) {
  if (typeof exports[name] !== "function") {
    throw new Error(`conformance-only Wasm export is missing: ${name}`);
  }
}

function readBytes(length, getter, label) {
  if (!Number.isInteger(length) || length < 0) {
    throw new Error(`${label} returned invalid length ${length}`);
  }
  const bytes = new Uint8Array(length);
  for (let offset = 0; offset < length; offset += 1) {
    const value = getter(offset);
    if (!Number.isInteger(value) || value < 0 || value > 255) {
      throw new Error(`${label} returned invalid byte ${value} at ${offset}`);
    }
    bytes[offset] = value;
  }
  return bytes;
}

const caseCount = exports.fare_solver_conformance_case_count();
if (!Number.isInteger(caseCount) || caseCount < 1) {
  throw new Error(`invalid embedded case count: ${caseCount}`);
}
const decoder = new TextDecoder("utf-8", { fatal: true });
const seen = new Set();
for (let index = 0; index < caseCount; index += 1) {
  const nameBytes = readBytes(
    exports.fare_solver_conformance_case_name_len(index),
    (offset) => exports.fare_solver_conformance_case_name_byte(index, offset),
    `case ${index} identity`,
  );
  const identity = decoder.decode(nameBytes);
  if (!/^CF-[A-Z0-9-]+\/[a-z0-9][a-z0-9-]*$/.test(identity) || seen.has(identity)) {
    throw new Error(`invalid or duplicate case identity: ${identity}`);
  }
  seen.add(identity);
  const output = readBytes(
    exports.fare_solver_conformance_output_len(index),
    (offset) => exports.fare_solver_conformance_output_byte(index, offset),
    `${identity} output`,
  );
  const filename = `${identity.replace("/", "__")}.decision.jcs.json`;
  fs.writeFileSync(path.join(outputDirectory, filename), output);
}

console.log(`Wasm fixture-backed stub emitted ${caseCount} cases`);
