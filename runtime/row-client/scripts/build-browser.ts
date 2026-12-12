/** Builds a standalone browser directory and a private instance descriptor. */

import { parseArgs } from "@std/cli/parse-args";
import { dirname, fromFileUrl, resolve } from "@std/path";

import {
  collectImportSpecifiers,
  TARGET,
} from "@commonfabric/js-compiler/typescript";
import {
  type CompiledPattern,
  compilePatternSource,
  serializePlanLock,
} from "@commonfabric/pattern-compiler";

import { buildShell } from "../src/boot/assets.ts";

const root = fromFileUrl(new URL("../../../", import.meta.url));
const core = resolve(root, "runtime/core");

/** Runs a build stage with its package's pinned toolchain. */
async function run(cwd: string, cmd: string, ...args: string[]) {
  const status = await new Deno.Command(cmd, { cwd, args }).spawn().status;
  if (!status.success) throw new Error(`Failed to run ${cmd}`);
}

/** Reads local dependencies using the compiler's source file candidates. */
function sources(entry: string) {
  const files = new Map<string, string>();
  function visit(path: string) {
    if (files.has(path)) return;
    const source = Deno.readTextFileSync(path);
    files.set(path, source);
    for (
      const specifier of collectImportSpecifiers({
        name: path,
        contents: source,
      }, TARGET)
    ) {
      if (!specifier.startsWith(".")) continue;
      const base = resolve(dirname(path), specifier);
      for (const suffix of ["", ".ts", ".tsx", "/index.ts", "/index.tsx"]) {
        const file = base + suffix;
        try {
          if (!Deno.statSync(file).isFile) continue;
        } catch (error) {
          if (error instanceof Deno.errors.NotFound) continue;
          throw error;
        }
        visit(file);
        break;
      }
    }
  }
  visit(entry);
  return Object.fromEntries(files);
}

/** The lock spans the module. Each executable owns only its own columns. */
function bindings({ lock, plan }: CompiledPattern) {
  const inputs: number[][] = [];

  for (const [name, id] of Object.entries(lock.relations.active)) {
    const relation = plan.relations.get(id);
    if (!relation) continue;
    const suffix = "/" + relation.scope.variant;
    if (!name.endsWith(suffix)) continue;
    for (const [column, field] of Object.entries(lock.fields[id].active)) {
      if (!relation.fields.has(field)) continue;
      for (const kind of ["input", "state"]) {
        const key = kind + ":" + name.slice(0, -suffix.length) + "." + column;
        const input = lock.exports.active[key];
        if (plan.inputs.has(input)) inputs.push([input, id, field]);
      }
    }
  }
  return inputs;
}

/** Writes one executable per compiler artifact plus its dependency edges. */
async function writePlans(entry: string, output: string, pattern?: string) {
  const path = resolve(entry);
  const result = compilePatternSource(sources(path), path, { pattern });
  for (const { file, start, severity, rule, message } of result.diagnostics) {
    console.error(
      `${file}:${start.line}:${start.column} ${severity} ${rule}: ${message}`,
    );
  }
  if (!result.accepted) throw new Error("Pattern compilation failed");
  const plans = [];
  const artifacts = new Map([[result.name, result], ...result.children]);
  for (const [name, artifact] of artifacts) {
    const hash = artifact.planHash.toHex();
    const file = artifact === result ? "instance.plan" : hash + ".plan";
    await Deno.writeFile(resolve(output, file), artifact.planBytes);
    const links = Array.from(artifact.links, ([id, target]) => {
      const child = artifacts.get(target);
      if (!child) throw new Error("Missing compiled dependency " + target);
      return { id, target, hash: child.planHash.toHex() };
    });
    plans.push({ name, hash, file, links, inputs: bindings(artifact) });
  }
  const manifest = { root: result.planHash.toHex(), plans };
  await Deno.writeTextFile(
    resolve(output, "manifest.json"),
    JSON.stringify(manifest, null, 2),
  );
  await Deno.writeFile(resolve(output, "instance.debug"), result.debugBytes);
  await Deno.writeTextFile(
    resolve(output, "instance.lock"),
    serializePlanLock(result.lock),
  );
  return { lock: result.lock, plans, compiled: result };
}

/** Builds both shell modes and returns the command to serve the selected one. */
export async function build(
  entry: string,
  directory: string,
  listen = "127.0.0.1:8090",
  bootstrapPath?: string | ((compiled: CompiledPattern) => object),
  cacheAssets = false,
  pattern?: string,
) {
  const output = resolve(directory);
  const assets = resolve(output, "public");
  await Deno.mkdir(assets, { recursive: true });
  const { lock, plans, compiled } = await writePlans(entry, output, pattern);
  const inputs = plans.flatMap((plan) => plan.inputs);
  const descriptor: unknown = typeof bootstrapPath === "function"
    ? bootstrapPath(compiled)
    : bootstrapPath
    ? JSON.parse(await Deno.readTextFile(bootstrapPath))
    : {};
  if (
    !descriptor || typeof descriptor !== "object" || Array.isArray(descriptor)
  ) {
    throw new Error("Expected a bootstrap object");
  }
  const wasm = "commonfabric_core_wasm.wasm";
  await run(
    core,
    "bash",
    "wasm/build-browser.sh",
    resolve(assets, wasm),
  );
  await run(
    core,
    "cargo",
    "build",
    "--locked",
    "-p",
    "commonfabric-core-server",
  );
  const { js, worker } = await buildShell();
  await Deno.writeFile(resolve(assets, "main.js"), js);
  await Deno.writeFile(resolve(assets, "worker.js"), worker);
  // The snapshot importer launches the native server directly.
  await Deno.writeTextFile(
    resolve(assets, "index.html"),
    '<!doctype html><meta charset=utf-8><meta name="viewport" content="width=device-width,initial-scale=1"><title>Row client</title><link rel="icon" href="data:,"><main id="app"></main><script type=module src="/main.js"></script>',
  );
  const config = resolve(output, "server.json");
  await Deno.writeTextFile(
    config,
    JSON.stringify(
      {
        listen,
        space: lock.lineage,
        plans: [resolve(output, plans[0].file)],
        libraries: plans.slice(1).map(({ file }) => resolve(output, file)),
        database: resolve(output, "space.db"),
        static_dir: assets,
        bootstrap: { inputs, ...descriptor },
      },
      null,
      2,
    ),
  );
  return [
    resolve(root, "runtime/row-client/demo/serve.ts"),
    ...(cacheAssets ? ["--cache-assets"] : []),
    "--dev-principals",
    "2",
    config,
  ];
}

if (import.meta.main) {
  const usage =
    "Usage: build-browser.ts ENTRY [OUTPUT] [--bootstrap FILE] [--cache-assets]";
  const args = parseArgs(Deno.args, {
    boolean: ["cache-assets"],
    string: ["_", "bootstrap"],
    unknown(arg) {
      if (arg.startsWith("-")) throw new Error(usage);
      return true;
    },
  });
  const [entry, output] = args._;
  if (!entry || args._.length > 2 || args.bootstrap === "") {
    throw new Error(usage);
  }
  console.log(
    (await build(
      entry,
      output ?? await Deno.makeTempDir(),
      undefined,
      args.bootstrap,
      args["cache-assets"],
    )).join(" "),
  );
}
