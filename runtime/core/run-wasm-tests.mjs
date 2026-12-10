#!/usr/bin/env node
/** Runs Cargo’s browser-target Rust test executable in Node’s WebAssembly host. */

// The Cargo runner executes in Node and imports its built-in filesystem module.
// deno-lint-ignore no-external-import
import { readFile } from "node:fs/promises";

if (process.argv.length !== 3) {
  throw new Error("The WebAssembly test runner expects only a test executable");
}

const { instance } = await WebAssembly.instantiate(
  await readFile(process.argv[2]),
);
process.exitCode = instance.exports.main(0, 0);
