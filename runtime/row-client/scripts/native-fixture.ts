/** Links disposable Rust fixtures against the workspace's pinned crates. */

import { join } from "@std/path";

const core = new URL("../../core/", import.meta.url);

/** Runs a build step and propagates a failed exit status. */
async function run(cmd: string, args: string[]) {
  const child = new Deno.Command(cmd, {
    args,
    cwd: core,
    stdout: "piped",
    stderr: "inherit",
  }).spawn();
  const output = await child.output();
  if (!output.success) {
    throw new Error("Build or installation failed in " + cmd);
  }
  return new TextDecoder().decode(output.stdout).trim();
}

/** Links the loopback fixture loader against the server build. */
export async function buildFixture(
  dir: string,
  source: string,
  binary: "commonfabric-row-server" | "cf" = "commonfabric-row-server",
) {
  const fixture = join(dir, "fixture");
  const release = Deno.env.get("ROW_FIXTURE_RELEASE") === "1";
  const server = await linkTool(
    source,
    fixture,
    binary,
    [
      "-p",
      binary === "cf" ? "commonfabric-core-cf" : "commonfabric-core-server",
      "-p",
      "commonfabric-core-compiler",
    ],
    release,
  );
  return { fixture, server };
}

/** Links a local tool and returns the selected executable from the same build. */
export async function linkTool(
  source: string,
  target: string,
  binary: string,
  selection: string[],
  release = false,
) {
  const output = await run("cargo", [
    "build",
    "--locked",
    ...(release ? ["--release"] : []),
    "--message-format=json-render-diagnostics",
    ...selection,
  ]);
  const args = [
    "--edition=2024",
    ...(release ? ["-O"] : []),
    "-o",
    target,
    source,
  ];
  // Cargo may report both a build dependency and a normal library for a
  // crate. Give rustc a single explicit path for each extern name.
  const libraries = new Map<string, string>();
  let executable = "";
  for (const line of output.split("\n")) {
    const artifact = JSON.parse(line);
    const name = artifact.target?.name;
    if (name === binary && artifact.executable) {
      executable = artifact.executable;
    }
    if (
      [
        "commonfabric_core_compiler",
        "commonfabric_core_abi",
        "commonfabric_core_identity",
        "commonfabric_core_ir",
        "commonfabric_core_verify",
        "commonfabric_core_store",
        "commonfabric_core_server",
        "commonfabric_core_kernel",
        "commonfabric_core_exec",
        "tokio",
        "serde_json",
      ].includes(name)
    ) {
      const lib = artifact.filenames.find((path: string) =>
        path.endsWith(".rlib")
      );
      // Axum enables raw_value on the server's serde_json. The build-script
      // copy can use a different serde_core and Cargo can report either last.
      if (
        name === "serde_json" && libraries.has(name) &&
        !artifact.features.includes("raw_value")
      ) continue;
      if (lib) libraries.set(name, lib);
    }
  }
  if (!executable) throw new Error("Missing executable " + binary);
  for (const [name, lib] of libraries) args.push("--extern", name + "=" + lib);
  args.push("-L", "dependency=" + join(executable, "../deps"));
  await run("rustc", args);
  return executable;
}
