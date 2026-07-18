#!/usr/bin/env node

import fs from "node:fs";

const [, , modulePath] = process.argv;
if (modulePath === undefined || process.argv.length !== 3) {
  throw new Error("usage: smoke-wasm-abi.mjs <module.wasm>");
}

const module = new WebAssembly.Module(fs.readFileSync(modulePath));
const imports = WebAssembly.Module.imports(module);
if (imports.length !== 0) {
  throw new Error(`normative Wasm boundary imports host functions: ${JSON.stringify(imports)}`);
}
const instance = new WebAssembly.Instance(module, {});
const { exports } = instance;
for (const name of [
  "memory",
  "fare_solver_abi_version",
  "fare_solver_alloc",
  "fare_solver_solve",
  "fare_solver_buffer_free",
]) {
  if (!(name in exports)) {
    throw new Error(`normative Wasm export is missing: ${name}`);
  }
}
if (exports.fare_solver_abi_version() !== 1 << 16) {
  throw new Error("unexpected Wasm ABI version");
}

const request = exports.fare_solver_alloc(1) >>> 0;
const result = exports.fare_solver_alloc(8) >>> 0;
if (request === 0 || result === 0 || request === result) {
  throw new Error("Wasm allocation failed");
}
new Uint8Array(exports.memory.buffer, request, 1)[0] = 0xff;
new Uint8Array(exports.memory.buffer, result, 8).fill(0xff);
if (exports.fare_solver_solve(request, 1, result) !== 2) {
  throw new Error("malformed protobuf did not return INVALID_PROTOBUF");
}
const resultView = new DataView(exports.memory.buffer, result, 8);
if (resultView.getUint32(0, true) !== 0 || resultView.getUint32(4, true) !== 0) {
  throw new Error("failed Wasm solve did not leave a zero result slot");
}
exports.fare_solver_buffer_free(request, 1);
exports.fare_solver_buffer_free(result, 8);
exports.fare_solver_buffer_free(result, 8);

console.log("normative Wasm ABI smoke passed with no host imports");
