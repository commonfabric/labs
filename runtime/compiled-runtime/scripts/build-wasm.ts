/**
 * Compiles the `#![forbid(unsafe_code)]` Rust core engine under `rust/` into
 * the single shared `artifacts/compiled_runtime_core.wasm` binary (`wasm32-unknown-unknown`).
 */

import { dirname, fromFileUrl, join } from "@std/path";

const SCRIPT_DIR = dirname(fromFileUrl(import.meta.url));
const PKG_ROOT = dirname(SCRIPT_DIR);
const RUST_REL_ENTRY = join("rust", "lib.rs");
const ARTIFACTS_DIR = join(PKG_ROOT, "artifacts");
const WASM_OUT = join(ARTIFACTS_DIR, "compiled_runtime_core.wasm");
const WASM_REL_OUT = join("artifacts", "compiled_runtime_core.wasm");

/**
 * Collects `--remap-path-prefix` flags ordered from broadest to most specific
 * (`rustc` evaluates remap rules in reverse order, so `PKG_ROOT=.` wins last)
 * so host paths never appear in `compiled_runtime_core.wasm`.
 */
function buildRemapFlags(): readonly string[] {
  const flags: string[] = [];
  const home = Deno.env.get("HOME");
  const cargoHome = Deno.env.get("CARGO_HOME") ??
    (home !== undefined ? join(home, ".cargo") : undefined);
  const rustupHome = Deno.env.get("RUSTUP_HOME") ??
    (home !== undefined ? join(home, ".rustup") : undefined);

  if (home !== undefined && home.length > 0) {
    flags.push(`--remap-path-prefix=${home}=/home`);
  }
  if (cargoHome !== undefined && cargoHome.length > 0) {
    flags.push(`--remap-path-prefix=${cargoHome}=/cargo`);
  }
  if (rustupHome !== undefined && rustupHome.length > 0) {
    flags.push(`--remap-path-prefix=${rustupHome}=/rustup`);
  }
  flags.push(`--remap-path-prefix=${PKG_ROOT}=.`);
  return flags;
}

/** Builds `compiled_runtime_core.wasm` deterministically using `rustc`. */
export async function buildCompiledRuntimeWasm(): Promise<{
  readonly wasmPath: string;
  readonly byteLength: number;
}> {
  await Deno.mkdir(ARTIFACTS_DIR, { recursive: true });
  const remapFlags = buildRemapFlags();
  const existingRustFlags = Deno.env.get("RUSTFLAGS");
  const mergedRustFlags = [
    ...(existingRustFlags !== undefined && existingRustFlags.length > 0
      ? [existingRustFlags]
      : []),
    ...remapFlags,
  ].join(" ");

  const command = new Deno.Command("rustc", {
    cwd: PKG_ROOT,
    env: {
      ...Deno.env.toObject(),
      RUSTFLAGS: mergedRustFlags,
    },
    args: [
      "--edition=2024",
      "--crate-type=cdylib",
      "--target=wasm32-unknown-unknown",
      "-C",
      "opt-level=z",
      "-C",
      "strip=symbols",
      "-C",
      "lto=fat",
      "-C",
      "codegen-units=1",
      ...remapFlags,
      RUST_REL_ENTRY,
      "-o",
      WASM_REL_OUT,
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
