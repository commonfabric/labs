/** Builds a standalone browser directory and a private instance descriptor. */

import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, resolve } from "@std/path";

import { buildShell, scriptData } from "../src/boot/assets.ts";
import type { BrowserArtifact, BrowserLock } from "./browser-artifact.ts";
import { compileRust } from "./rust-compiler.ts";

const root = fromFileUrl(new URL("../../../", import.meta.url));
const core = resolve(root, "runtime/core");

/** Runs a build stage with its package's pinned toolchain. */
async function run(cwd: string, cmd: string, ...args: string[]) {
  const status = await new Deno.Command(cmd, { cwd, args }).spawn().status;
  if (!status.success) throw new Error(`Failed to run ${cmd}`);
}

/** The lock spans the module. Each executable owns only its own columns. */
function bindings(
  lock: BrowserLock,
  plan: BrowserArtifact["plan"],
) {
  const inputs: number[][] = [];

  for (const [name, id] of Object.entries(lock.relations.active)) {
    const relation = plan.relations.get(id);
    if (!relation) continue;
    const suffix = name.slice(name.lastIndexOf("/"));
    if (suffix !== "/" + relation.scope.variant) continue;
    for (const [column, field] of Object.entries(lock.fields[id].active)) {
      if (!relation.fields.has(field)) continue;
      for (const kind of ["input", "state"]) {
        const key = kind + ":" + name.slice(0, -suffix.length) + "." + column;
        const input = lock.exports.active[key];
        if (input !== undefined && plan.inputs.has(input)) {
          inputs.push([input, id, field]);
        }
      }
    }
  }
  return inputs;
}

/** Keeps the TypeScript compiler outside the native build's module graph. */
async function writePlans(
  entry: string,
  output: string,
  compiler: "rust" | "ts",
  pattern?: string,
) {
  if (compiler === "rust") {
    const result = await compileRust(entry, output);
    if (pattern !== undefined && pattern !== result.plans[0].name) {
      throw new Error("The native CLI selected a different entry export");
    }
    return result;
  }
  // Deno follows literal dynamic imports while building the module graph.
  const url = new URL("./typescript-compiler.ts", import.meta.url);
  const { compileTypescript } = await import(url.href);
  const result: BrowserArtifact = await compileTypescript(
    entry,
    output,
    pattern,
  );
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
    plans.push({
      name,
      hash,
      file,
      links,
      // The TypeScript compiler reserves view zero for the UI projection.
      rootViewId: artifact.plan.views.get(0)?.template === undefined
        ? undefined
        : 0,
      inputs: bindings(artifact.lock, artifact.plan),
    });
  }
  return { lock: result.lock, plans, compiled: result };
}

/** Resolves a named bootstrap row, its references and its attested fields. */
function resolveRow(
  lock: BrowserLock,
  name: string,
  { relation: path, fields, attest, ...options }: {
    relation: string;
    fields: Record<string, unknown>;
    attest?: string[];
  },
) {
  const relationId = (path: string) => {
    const declaration = name.includes("#") ? name : "entry#" + name;
    const key = declaration + (path.startsWith("/") ? "" : ".") + path;
    const id = lock.relations.active[key];
    if (id === undefined) throw new Error("Unknown relation " + path);
    return id;
  };
  const relation = relationId(path);
  const fieldId = (column: string) => {
    const names = lock.fields[relation].active;
    if (!Object.hasOwn(names, column)) {
      throw new Error("Unknown field " + column);
    }
    return names[column];
  };
  return {
    ...options,
    relation,
    fields: Object.fromEntries(
      Object.entries(fields).map(([column, value]) => [
        fieldId(column),
        typeof value === "object" && value && "row" in value &&
          typeof value.row === "string"
          ? { row: relationId(value.row) }
          : value,
      ]),
    ),
    attest: attest?.map(fieldId),
  };
}

/** Builds both shell modes and returns the command to serve the selected one. */
export async function build(
  entry: string,
  directory: string,
  listen = "127.0.0.1:8090",
  bootstrapPath?: string | ((compiled: BrowserArtifact) => object),
  cacheAssets = false,
  pattern?: string,
  compiler: "rust" | "ts" = "ts",
) {
  const output = resolve(directory);
  const assets = resolve(output, "public");
  await Deno.mkdir(assets, { recursive: true });
  const { lock, plans, compiled } = await writePlans(
    entry,
    output,
    compiler,
    pattern,
  );
  const inputs = plans.flatMap((plan) => plan.inputs);
  let descriptor: unknown;
  if (typeof bootstrapPath === "function") {
    if (!compiled) {
      throw new Error(
        "A compiled-pattern callback requires the TypeScript compiler",
      );
    }
    descriptor = bootstrapPath(compiled);
  } else {
    descriptor = bootstrapPath
      ? JSON.parse(await Deno.readTextFile(bootstrapPath))
      : {};
  }
  if (
    !descriptor || typeof descriptor !== "object" || Array.isArray(descriptor)
  ) {
    throw new Error("Expected a bootstrap object");
  }
  let bootstrap = descriptor;
  if ("rows" in descriptor && Array.isArray(descriptor.rows)) {
    const rows = descriptor.rows.map((row) =>
      typeof row.relation === "string"
        ? resolveRow(lock, plans[0].name, row)
        : row
    );
    bootstrap = { ...descriptor, rows };
  }
  // The local copy analysis assumes the exact compiler bindings.
  if ("inputs" in descriptor && "localEditors" in plans[0]) {
    plans[0].localEditors = [];
  }
  await Deno.writeTextFile(
    resolve(output, "manifest.json"),
    JSON.stringify({ root: plans[0].hash, plans }, null, 2),
  );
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
  // A static page can subscribe to a different installed executable by index.
  const rootPlan = plans[0];
  const editors = scriptData({
    hash: rootPlan.hash,
    rootViewId: rootPlan.rootViewId,
    localEditors: "localEditors" in rootPlan
      ? rootPlan.localEditors
      : undefined,
  });
  await Deno.writeTextFile(
    resolve(assets, "index.html"),
    '<!doctype html><meta charset=utf-8><meta name="viewport" content="width=device-width,initial-scale=1"><title>Row client</title><link rel="icon" href="data:,"><main id="app"></main>' +
      `<script id="editors" type="application/json">${editors}</script>` +
      '<script type=module src="/main.js"></script>',
  );
  const config = resolve(output, "server.json");
  await Deno.writeTextFile(
    config,
    JSON.stringify(
      {
        listen,
        space: lock.lineage,
        // Native imports share the root lineage. Registering them as
        // separate durable library instances would claim it more than once.
        plans: (compiler === "rust" ? plans : [plans[0]]).map(({ file }) =>
          resolve(output, file)
        ),
        libraries: compiler === "rust"
          ? []
          : plans.slice(1).map(({ file }) => resolve(output, file)),
        database: resolve(output, "space.db"),
        static_dir: assets,
        bootstrap: { inputs, ...bootstrap },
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
    "Usage: build-browser.ts ENTRY [OUTPUT] [--compiler=ts|rust] [--bootstrap FILE] [--cache-assets]";
  const args = parseArgs(Deno.args, {
    boolean: ["cache-assets"],
    string: ["_", "bootstrap", "compiler"],
    default: { compiler: "ts" },
    unknown(arg) {
      if (arg.startsWith("-")) throw new Error(usage);
      return true;
    },
  });
  const [entry, output] = args._;
  if (
    (args.compiler !== "ts" && args.compiler !== "rust") || !entry ||
    args._.length > 2 || args.bootstrap === ""
  ) {
    throw new Error(usage);
  }
  console.log(
    (await build(
      entry,
      output ?? await Deno.makeTempDir(),
      undefined,
      args.bootstrap,
      args["cache-assets"],
      undefined,
      args.compiler,
    )).join(" "),
  );
}
