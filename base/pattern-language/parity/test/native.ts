/** Links the gesture fixture against the server integration test's locked dependencies. */

import { dirname, fromFileUrl, join } from "@std/path";

const core = new URL("../../../../runtime/core/", import.meta.url);

/** Executes a native build or trace and preserves its diagnostics on failure. */
export async function run(
  cmd: string,
  args: string[],
  input?: unknown,
  env?: Record<string, string>,
) {
  const process = new Deno.Command(cmd, {
    cwd: core,
    args,
    env,
    stdin: input ? "piped" : "null",
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  if (input) {
    const writer = process.stdin.getWriter();
    await writer.write(new TextEncoder().encode(JSON.stringify(input)));
    await writer.close();
  }
  const { success, stdout, stderr } = await process.output();
  const output = new TextDecoder().decode(stdout);
  if (!success) {
    throw new Error(
      cmd + " failed\n" + new TextDecoder().decode(stderr) + "\n" +
        output.slice(-1500),
    );
  }
  return output.trim().split("\n");
}

/** Builds a test-only executable outside the workspace package graph. */
export async function build(dir: string) {
  const lines = await run("cargo", [
    "test",
    "--locked",
    "-p",
    "commonfabric-core-server",
    "--test",
    "gesture_delivery",
    "--no-run",
    "--message-format=json-render-diagnostics",
  ]);
  const libs = new Map<string, string>();
  let deps = "";
  for (const line of lines) {
    const item = JSON.parse(line);
    if (item.reason !== "compiler-artifact") continue;
    // Cargo also emits a build-script copy with a different serde_core.
    // Only the server graph enables raw_value. Artifact order varies.
    if (
      item.target.name === "serde_json" && !item.features.includes("raw_value")
    ) continue;
    if (item.target.name === "gesture_delivery") {
      deps = dirname(item.executable);
    }
    const path = item.filenames.find((file: string) => file.endsWith(".rlib"));
    if (path) libs.set(item.target.name, path);
  }
  if (!deps) throw new Error("Missing gesture test artifacts");
  const bin = join(dir, "parity");
  const args = [
    "--edition=2024",
    "-o",
    bin,
    fromFileUrl(new URL("native.rs", import.meta.url)),
    "-L",
    "dependency=" + deps,
  ];
  for (const [name, path] of libs) {
    if (
      name.startsWith("commonfabric_core_") ||
      [
        "tokio",
        "tokio_tungstenite",
        "tempfile",
        "futures_util",
        "serde",
        "serde_json",
        "getrandom",
        "hex",
      ].includes(name)
    ) args.push("--extern", name + "=" + path);
  }
  const renderer = new URL("server/tests/support/renderer.ts", core).href;
  const support = join(dir, "tests/support");
  await Deno.mkdir(support, { recursive: true });
  // Keep the server's framing, renderer and dispatch unchanged. Resolve its
  // relative imports from the original location, supplying the CSS-aware DOM.
  const source = await Deno.readTextFile(new URL(renderer));
  const staged = source.replaceAll(
    /from "(\.\.\/[^"]+)"/g,
    (_, path: string) => {
      const url = path.endsWith("/test/dom.ts")
        ? new URL(
          "../../../../runtime/row-client/integration/parity-dom.ts",
          import.meta.url,
        )
        : new URL(path, renderer);
      return 'from "' + url.href + '"';
    },
  );
  await Deno.writeTextFile(join(support, "renderer.ts"), staged);
  // Include the browser fixture in a module so the harness can install
  // ordered rows with the same type checks and occurrence IDs as the demo.
  const fixture = new URL("../row-client/demo/fixtures.rs", core);
  const rows = await Deno.readTextFile(fixture);
  // The staged include lives outside the demo. Resolve its Rust modules
  // relative to the fixture, just as rustc does for the standalone program.
  const included = rows.replace(/^\/\/!/, "//").replaceAll(
    /#\[path = "([^"]+)"\]/g,
    (_, path: string) =>
      `#[path = ${JSON.stringify(fromFileUrl(new URL(path, fixture)))}]`,
  );
  await Deno.writeTextFile(join(dir, "rows.rs"), included);
  const members = fromFileUrl(
    new URL("../../fidelity/fabrichat/members.rs", import.meta.url),
  );
  await Promise.all([
    run("rustc", args, undefined, { CARGO_MANIFEST_DIR: dir }),
    run("rustc", [
      "--edition=2024",
      "-o",
      join(dir, "members"),
      members,
      ...args.slice(4),
    ]),
  ]);
  return bin;
}
