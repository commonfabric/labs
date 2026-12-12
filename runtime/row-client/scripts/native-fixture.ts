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
export async function buildFixture(dir: string, source: string) {
  const output = await run("cargo", [
    "build",
    "--locked",
    "--message-format=json-render-diagnostics",
    "-p",
    "commonfabric-core-server",
    "-p",
    "commonfabric-core-compiler",
  ]);
  const args = [
    "--edition=2024",
    "-o",
    join(dir, "fixture"),
    source,
  ];
  let server = "";
  for (const line of output.split("\n")) {
    const artifact = JSON.parse(line);
    const name = artifact.target?.name;
    if (name === "commonfabric-row-server" && artifact.executable) {
      server = artifact.executable;
    }
    if (
      [
        "commonfabric_core_compiler",
        "commonfabric_core_ir",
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
      if (lib) args.push("--extern", name + "=" + lib);
    }
  }
  if (!server) throw new Error("Missing row server.");
  args.push("-L", "dependency=" + join(server, "../deps"));
  await run("rustc", args);
  return { fixture: join(dir, "fixture"), server };
}
