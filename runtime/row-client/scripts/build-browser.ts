/** Builds a standalone browser directory and a private instance descriptor. */

import { parseArgs } from "@std/cli/parse-args";
import { dirname, fromFileUrl, resolve } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";

import { buildShell, scriptData } from "../src/boot/assets.ts";
import { assetPath, buildManifest } from "../src/boot/manifest.ts";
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

/** A bootstrap row can use either lock names or numeric identifiers. */
interface Seed {
  /** A singleton scope or collection path, or its resolved ID. */
  relation: string | number;
  /** Initial fields in that relation. */
  fields: Record<string, unknown>;
  /** Create one value for each development principal. */
  each_principal?: boolean;
}

/** Inlines per-principal records when a wish has no local backing relation. */
function resolveSeeds(
  lock: BrowserLock,
  root: string,
  seeds: Seed[],
  wishes: [number, number][],
) {
  const declaration = root.includes("#") ? root : "entry#" + root;
  const inline = new Set<string>();
  const expanded = seeds.map((row) => {
    if (!wishes.length || typeof row.relation !== "string") return row;
    const relation = lock.relations.active[declaration + row.relation];
    const fields = { ...row.fields };
    for (const [column, value] of Object.entries(fields)) {
      if (!value || typeof value !== "object" || !("row" in value)) continue;
      const path = value.row;
      if (
        typeof path !== "string" ||
        lock.relations.active[declaration + "." + path] !== undefined ||
        !wishes.some(([id, field]) =>
          id === relation && lock.fields[id].active[column] === field
        )
      ) continue;
      const source = seeds.find((seed) => seed.relation === path);
      if (!source?.each_principal) {
        throw new Error("Expected a per-principal record.");
      }
      inline.add(path);
      // The native compiler numbers inline fields in lexicographic order.
      fields[column] = Object.fromEntries(
        Object.keys(source.fields).sort().map(
          (key, i) => [i, source.fields[key]],
        ),
      );
    }
    return { ...row, fields };
  });
  return expanded.flatMap((row) => {
    const { relation } = row;
    if (typeof relation === "number") return [row];
    if (inline.has(relation)) return [];
    return [resolveRow(lock, root, { ...row, relation })];
  });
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
  const artifacts = await writePlans(
    entry,
    output,
    compiler,
    pattern,
  );
  const { lock, plans, compiled } = artifacts;
  const wishes = plans.flatMap((plan) => "wishes" in plan ? plan.wishes : []);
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
  const bound = new Set<string>();
  if ("rows" in descriptor && Array.isArray(descriptor.rows)) {
    const rows = resolveSeeds(lock, plans[0].name, descriptor.rows, wishes);
    for (const row of rows) {
      for (const key of Object.keys(row.fields)) {
        bound.add(row.relation + "/" + key);
      }
    }
    bootstrap = { ...descriptor, rows };
  }
  // Binding either alias to an empty singleton would shadow the root.
  const inputs = plans.flatMap((plan) => plan.inputs).filter((
    [, relation, field],
  ) =>
    !wishes.some(([r, f]) => r === relation && f === field) ||
    bound.has(relation + "/" + field)
  );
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
  const { js: bundle, worker } = await buildShell();
  const binary = await Deno.readFile(resolve(assets, wasm));
  // The static entry uses the page bundle as its worker. Bind both worker
  // inputs to this build before hashing the page, avoiding a self-reference.
  let source = new TextDecoder().decode(bundle);
  for (
    const [alias, path] of [
      ["/" + wasm, assetPath(wasm, sha256(binary).toHex())],
      ["/main.js", assetPath("worker.js", sha256(worker).toHex())],
    ]
  ) {
    const literal = JSON.stringify(alias);
    if (!source.includes(literal)) throw new Error("Missing static asset URL");
    source = source.replaceAll(literal, JSON.stringify(path));
  }
  const js = new TextEncoder().encode(source);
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
  const html = (main: string) =>
    new TextEncoder().encode(
      '<!doctype html><meta charset=utf-8><meta name="viewport" content="width=device-width,initial-scale=1"><title>Row client</title><link rel="icon" href="data:,"><main id="app"></main>' +
        `<script id="editors" type="application/json">${editors}</script>` +
        '<script type=module src="' + main + '"></script>',
    );
  await Deno.writeFile(resolve(assets, "index.html"), html("/main.js"));
  const resources = {
    [wasm]: binary,
    "main.js": js,
    "worker.js": worker,
    "index.html": html(assetPath("main.js", sha256(js).toHex())),
  };
  const manifest = buildManifest(resources);
  const publish = async (path: string, bytes: Uint8Array) => {
    const target = resolve(assets, "." + path);
    await Deno.mkdir(dirname(target), { recursive: true });
    const temp = await Deno.makeTempFile({ dir: dirname(target) });
    await Deno.writeFile(temp, bytes);
    await Deno.chmod(temp, 0o644);
    await Deno.rename(temp, target);
  };
  for (const file of manifest.files) {
    await publish(file.path, resources[file.name]);
  }
  const inventory = new TextEncoder().encode(JSON.stringify(manifest));
  await publish(
    assetPath("build-manifest.json", sha256(inventory).toHex()),
    inventory,
  );
  await publish("/build-manifest.json", inventory);
  // A development build starts with empty member collections unless the
  // installer supplies bindings. Keep their identities stable across builds.
  if (
    "collections" in rootPlan && rootPlan.collections.length &&
    !("members" in bootstrap)
  ) {
    const members = Object.fromEntries(
      rootPlan.collections.map(([id, order]) => {
        const key = new TextEncoder().encode(lock.lineage + "/" + id);
        return [id, { collection: Array.from(sha256(key)), order }];
      }),
    );
    bootstrap = { ...bootstrap, members };
  }
  const config = resolve(output, "server.json");
  await Deno.writeTextFile(
    config,
    JSON.stringify(
      { listen, static_dir: assets, data_dir: resolve(output) },
      null,
      2,
    ),
  );
  await Deno.writeTextFile(
    resolve(output, "demo.json"),
    JSON.stringify(
      {
        lineage: compiled?.plan.header.lineage.toHex() ?? lock.lineage,
        source: "source" in artifacts && plans.length === 1
          ? { ...artifacts.source, hash: plans[0].hash }
          : undefined,
        // Native imports share the root lineage. Registering them as
        // separate durable library instances would claim it more than once.
        plans: (compiler === "rust" ? plans : [plans[0]]).map(({ file }) =>
          resolve(output, file)
        ),
        libraries: compiler === "rust"
          ? []
          : plans.slice(1).map(({ file }) => resolve(output, file)),
        bootstrap: { inputs, ...bootstrap },
      },
      null,
      2,
    ),
  );
  return [
    resolve(root, "runtime/row-client/demo/serve.ts"),
    ...(cacheAssets ? ["--cache-assets"] : []),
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
