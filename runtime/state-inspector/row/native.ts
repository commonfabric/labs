/** Links the offline decoder against the locked native store. */

import { dirname, fromFileUrl, join } from "@std/path";

const core = new URL("../../core/", import.meta.url);

/** Runs a local build step with no dependency resolution over the network. */
function run(command: string, args: string[]) {
  const result = new Deno.Command(command, {
    cwd: core,
    args,
    env: { CARGO_NET_OFFLINE: "true" },
  }).outputSync();
  const decoder = new TextDecoder();
  if (!result.success) throw new Error(decoder.decode(result.stderr));
  return decoder.decode(result.stdout);
}

/** Links against the same crate artifacts Cargo selects for the native executor. */
export function buildDecoder(
  directory: string,
  source: "decode" | "fixture" = "decode",
) {
  const artifacts = run("cargo", [
    "build",
    "--locked",
    "--offline",
    "--lib",
    "-p",
    "commonfabric-core-exec",
    "-p",
    "commonfabric-core-identity",
    "-p",
    "serde_json",
    "-p",
    "rusqlite",
    "-p",
    "rmp-serde",
    "--message-format=json-render-diagnostics",
  ]);
  const executable = join(directory, source);
  const args = [
    "--edition=2024",
    "-o",
    executable,
    fromFileUrl(new URL("./" + source + ".rs", import.meta.url)),
  ];
  const crates = new Set([
    "commonfabric_core_exec",
    "commonfabric_core_identity",
    "commonfabric_core_store",
    "commonfabric_core_oplib",
    "commonfabric_core_verify",
    "commonfabric_core_kernel",
    "commonfabric_core_ir",
    "serde_json",
    "rusqlite",
    "rmp_serde",
  ]);
  // Each library's dependencies sit beside the files Cargo reports for them.
  const directories = new Set<string>();
  for (const line of artifacts.trim().split("\n")) {
    const artifact = JSON.parse(line);
    const name = artifact.target?.name;
    for (const file of artifact.filenames ?? []) directories.add(dirname(file));
    if (!crates.has(name)) continue;
    const lib = artifact.filenames.find((path: string) =>
      path.endsWith(".rlib")
    );
    if (lib && (name !== "serde_json" || lib.endsWith("/libserde_json.rlib"))) {
      args.push("--extern", name + "=" + lib);
      crates.delete(name);
    }
  }
  for (const path of directories) args.push("-L", "dependency=" + path);
  run("rustc", args);
  return executable;
}

if (import.meta.main) console.log(buildDecoder(Deno.args[0]));
