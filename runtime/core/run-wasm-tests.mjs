#!/usr/bin/env node
/** Runs the full Rust test executable in Node's WebAssembly host. */

// The Cargo runner executes in Node and imports its built-in filesystem module.
// deno-lint-ignore no-external-import
import { readFile } from "node:fs/promises";

if (process.argv.length !== 3) {
  throw new Error(
    "This WebAssembly runner accepts a test executable without arguments. " +
      "Use the native cargo test command for test filters or libtest options.",
  );
}

const { instance } = await WebAssembly.instantiate(
  await readFile(process.argv[2]),
);
process.exitCode = instance.exports.main(0, 0);
