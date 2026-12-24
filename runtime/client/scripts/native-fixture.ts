/** Links disposable Rust fixtures against the workspace's pinned crates. */

import { dirname, fromFileUrl, join, relative, resolve } from "@std/path";

const core = new URL("../../core/", import.meta.url);
const root = fromFileUrl(new URL("../../", core));

/** The browser lanes unpack the signed server and its tools together. */
export function testBinDir() {
  return Deno.env.get("CF_TEST_BIN_DIR") ??
    join(
      Deno.env.get("CARGO_TARGET_DIR") ?? fromFileUrl(new URL("target/", core)),
      "debug",
    );
}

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
    // A benchmark measures the release build with its own packages' features.
    release
      ? [
        "-p",
        binary === "cf" ? "commonfabric-core-cf" : "commonfabric-core-server",
        "-p",
        "commonfabric-core-compiler",
      ]
      : ["--workspace", "--bin", binary, "--bin", "commonfabric-compiler"],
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
  const bin = Deno.env.get("CF_TEST_BIN_DIR");
  if (bin) {
    const tool = join(bin, "fixtures", relative(root, resolve(source)));
    await Deno.copyFile(tool, target);
    await Deno.chmod(target, 0o755);
    return join(bin, binary);
  }
  const output = await run("cargo", [
    "build",
    "--locked",
    ...(release ? ["--release"] : []),
    "--message-format=json-render-diagnostics",
    ...selection,
  ]);
  return await link(output, source, target, binary, release);
}

async function link(
  output: string,
  source: string,
  target: string,
  binary: string,
  release: boolean,
) {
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
  // Each library's dependencies sit beside the files Cargo reports for them.
  const directories = new Set<string>();
  let executable = "";
  for (const line of output.split("\n")) {
    const artifact = JSON.parse(line);
    const name = artifact.target?.name;
    for (const file of artifact.filenames ?? []) directories.add(dirname(file));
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
        "commonfabric_core_fetch",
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
  for (const path of directories) args.push("-L", "dependency=" + path);
  await run("rustc", args);
  return executable;
}

// Capture the exact rlibs for the three executables before packaging the
// fixtures. Two tools named members.rs live under different source roots.
if (import.meta.main) {
  if (Deno.args.length !== 1) {
    throw new Error("Usage: native-fixture.ts OUTPUT_DIRECTORY");
  }
  const out = resolve(Deno.args[0]);
  const output = await run("cargo", [
    "build",
    "--locked",
    "--release",
    "--target-dir",
    "target",
    "--message-format=json-render-diagnostics",
    "--bin",
    "cf",
    "--bin",
    "commonfabric-row-server",
    "--bin",
    "commonfabric-compiler",
  ]);
  for (
    const path of [
      "runtime/client/demo/fixtures.rs",
      "runtime/client/integration/members.rs",
      "runtime/client/integration/pictures.rs",
      "runtime/client/integration/review.rs",
      "runtime/client/integration/source.rs",
      "runtime/client/scripts/rust-compiler.rs",
      "runtime/core/server/tests/driver.rs",
      "runtime/shell/test/row-interface.rs",
      "base/pattern-language/fabrichat/members.rs",
    ]
  ) {
    const target = join(out, "fixtures", path);
    await Deno.mkdir(dirname(target), { recursive: true });
    await link(
      output,
      join(root, path),
      target,
      "commonfabric-row-server",
      true,
    );
  }
  for (
    const name of ["cf", "commonfabric-row-server", "commonfabric-compiler"]
  ) {
    await Deno.copyFile(
      new URL("target/release/" + name, core),
      join(out, name),
    );
    await Deno.chmod(join(out, name), 0o755);
  }
}
