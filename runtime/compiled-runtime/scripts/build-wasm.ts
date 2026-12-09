/**
 * Compiles the `#![forbid(unsafe_code)]` Rust core engine under `rust/` into
 * the single shared `artifacts/compiled_runtime_core.wasm` binary (`wasm32-unknown-unknown`).
 */

import { dirname, fromFileUrl, join } from "@std/path";

const SCRIPT_DIR = dirname(fromFileUrl(import.meta.url));
const PKG_ROOT = dirname(SCRIPT_DIR);
const RUST_ENTRY = join(PKG_ROOT, "rust", "lib.rs");
const ARTIFACTS_DIR = join(PKG_ROOT, "artifacts");
const WASM_OUT = join(ARTIFACTS_DIR, "compiled_runtime_core.wasm");

/** Builds `compiled_runtime_core.wasm` deterministically using `rustc`. */
export async function buildCompiledRuntimeWasm(): Promise<{
  readonly wasmPath: string;
  readonly byteLength: number;
}> {
  await Deno.mkdir(ARTIFACTS_DIR, { recursive: true });
  const command = new Deno.Command("rustc", {
    args: [
      "--edition=2024",
      "--crate-type=cdylib",
      "--target=wasm32-unknown-unknown",
      "-C",
      "opt-level=3",
      "-C",
      "strip=symbols",
      "-C",
      "lto=fat",
      "-C",
      "codegen-units=1",
      RUST_ENTRY,
      "-o",
      WASM_OUT,
    ],
    stdout: "piped",
    stderr: "piped",
  });
  const output = await command.output();
  if (!output.success) {
    const stderr = new TextDecoder().decode(output.stderr);
    throw new Error(`rustc wasm32 build failed:\n${stderr}`);
  }
  const stat = await Deno.stat(WASM_OUT);
  return { wasmPath: WASM_OUT, byteLength: stat.size };
}

if (import.meta.main) {
  const result = await buildCompiledRuntimeWasm();
  console.log(
    `Built ${result.wasmPath} (${result.byteLength} bytes)`,
  );
}
