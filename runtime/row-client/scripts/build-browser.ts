/** Builds a standalone browser directory and a private instance descriptor. */

import { fromFileUrl, resolve } from "@std/path";
import {
  decodeExecutablePlan,
  parsePlanLock,
} from "../../../base/pattern-compiler/src/mod.ts";

const root = fromFileUrl(new URL("../../../", import.meta.url));
const core = resolve(root, "runtime/core");

/** Runs a build stage with its package's pinned toolchain. */
async function run(cwd: string, cmd: string, ...args: string[]) {
  const status = await new Deno.Command(cmd, { cwd, args }).spawn().status;
  if (!status.success) throw new Error(`Failed to run ${cmd}`);
}

/** Compiles a module and maps its permanent input IDs to state columns. */
export async function build(
  entry: string,
  directory: string,
  listen = "127.0.0.1:8090",
  bootstrapPath?: string,
) {
  const output = resolve(directory);
  const assets = resolve(output, "public");
  await Deno.mkdir(assets, { recursive: true });
  const path = resolve(output, "instance.plan");
  const lockPath = resolve(output, "instance.lock");
  await run(
    root,
    Deno.execPath(),
    "run",
    "-A",
    "base/pattern-compiler/src/cli/compile.ts",
    resolve(entry),
    "--out-plan",
    path,
    "--out-debug",
    resolve(output, "instance.debug"),
    "--out-lock",
    lockPath,
  );
  const lock = parsePlanLock(await Deno.readTextFile(lockPath));
  const plan = decodeExecutablePlan(await Deno.readFile(path));
  const inputs: number[][] = [];

  for (const [name, id] of Object.entries(lock.relations.active)) {
    const relation = plan.relations.get(id)!;
    const suffix = "/" + relation.scope.variant;
    if (!name.endsWith(suffix)) continue;
    for (const [column, field] of Object.entries(lock.fields[id].active)) {
      for (const kind of ["input", "state"]) {
        const key = kind + ":" + name.slice(0, -suffix.length) + "." + column;
        const input = lock.exports.active[key];
        if (plan.inputs.has(input)) inputs.push([input, id, field]);
      }
    }
  }
  const descriptor: unknown = bootstrapPath
    ? JSON.parse(await Deno.readTextFile(bootstrapPath))
    : {};
  if (
    !descriptor || typeof descriptor !== "object" || Array.isArray(descriptor)
  ) {
    throw new Error("Expected a bootstrap object");
  }
  await run(
    core,
    "cargo",
    "build",
    "--locked",
    "-p",
    "commonfabric-core-wasm",
    "--profile",
    "wasm-release",
    "--target",
    "wasm32-unknown-unknown",
  );
  await run(
    core,
    "cargo",
    "build",
    "--locked",
    "-p",
    "commonfabric-core-server",
  );
  const wasm = "commonfabric_core_wasm.wasm";
  await Deno.copyFile(
    resolve(core, "target/wasm32-unknown-unknown/wasm-release", wasm),
    resolve(assets, wasm),
  );
  await run(
    root,
    Deno.execPath(),
    "bundle",
    "--platform",
    "browser",
    "runtime/row-client/demo/main.ts",
    "-o",
    resolve(assets, "main.js"),
  );
  await Deno.writeTextFile(
    resolve(assets, "index.html"),
    '<!doctype html><meta charset=utf-8><title>Row client</title><link rel="icon" href="data:,"><main id="app"></main><script type=module src="/main.js"></script>',
  );
  const config = resolve(output, "server.json");
  await Deno.writeTextFile(
    config,
    JSON.stringify(
      {
        listen,
        space: lock.lineage,
        plans: [path],
        database: resolve(output, "space.db"),
        static_dir: assets,
        bootstrap: { inputs, ...descriptor },
      },
      null,
      2,
    ),
  );
  return [
    resolve(core, "target/debug/commonfabric-row-server"),
    "--dev-principals",
    "2",
    config,
  ];
}

if (import.meta.main) {
  const [entry, output, flag, descriptor] = Deno.args;
  if (
    !entry || Deno.args.length > 4 ||
    (flag !== undefined && (flag !== "--bootstrap" || !descriptor))
  ) {
    throw new Error(
      "Usage: build-browser.ts ENTRY [OUTPUT [--bootstrap FILE]]",
    );
  }
  console.log(
    (await build(
      entry,
      output ?? await Deno.makeTempDir(),
      undefined,
      descriptor,
    )).join(" "),
  );
}
