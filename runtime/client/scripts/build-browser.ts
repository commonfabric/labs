/** Builds a standalone browser directory and a private instance descriptor. */

import { parseArgs } from "@std/cli/parse-args";
import { dirname, fromFileUrl, resolve } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";

import { buildPage, buildShell, scriptData } from "../src/boot/assets.ts";
import { assetPath, buildManifest } from "../src/boot/manifest.ts";
import { type BrowserLock, compileRust } from "./rust-compiler.ts";

const root = fromFileUrl(new URL("../../../", import.meta.url));
const core = resolve(root, "runtime/core");

/** Runs a build stage with its package's pinned toolchain. */
async function run(cwd: string, cmd: string, ...args: string[]) {
  const status = await new Deno.Command(cmd, { cwd, args }).spawn().status;
  if (!status.success) throw new Error(`Failed to run ${cmd}`);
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
  seed?: string | object,
  cacheAssets = false,
  pattern?: string,
  browserEntry?: string,
) {
  const output = resolve(directory);
  const assets = resolve(output, "public");
  await Deno.mkdir(assets, { recursive: true });
  const { lock, plans, source: bundleSource } = await compileRust(
    entry,
    output,
  );
  if (pattern !== undefined && pattern !== plans[0].name) {
    throw new Error("The native CLI selected a different entry export");
  }
  const wishes = plans.flatMap((plan) => plan.wishes);
  const descriptor: unknown = typeof seed === "string"
    ? JSON.parse(await Deno.readTextFile(seed))
    : seed ?? {};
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
  if ("inputs" in descriptor) {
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
  if (!Deno.env.has("CF_TEST_BIN_DIR")) {
    await run(
      core,
      "cargo",
      "build",
      "--locked",
      "--workspace",
      "--bin",
      "commonfabric-row-server",
    );
  }
  const { js: bundle, worker, map } = await buildShell(browserEntry);
  const binary = await Deno.readFile(resolve(assets, wasm));
  // Bind the static entry to the dedicated worker and its Wasm before
  // hashing the page. The standalone demo uses /main.js for both roles.
  let source = new TextDecoder().decode(bundle);
  for (
    const [alias, path] of [
      ["/" + wasm, assetPath(wasm, sha256(binary).toHex())],
      ["/main.js", assetPath("worker.js", sha256(worker).toHex())],
    ]
  ) {
    const literal = JSON.stringify(alias);
    if (browserEntry && alias === "/main.js") continue;
    if (!source.includes(literal)) throw new Error("Missing static asset URL");
    source = source.replaceAll(literal, JSON.stringify(path));
  }
  const js = new TextEncoder().encode(source);
  const prefilled = browserEntry
    ? js
    : await buildPage("src/boot/prefilled.ts", map);
  await Deno.writeFile(resolve(assets, "prefilled.js"), prefilled);
  await Deno.writeFile(resolve(assets, "main.js"), js);
  await Deno.writeFile(resolve(assets, "map.js"), map);
  await Deno.writeFile(resolve(assets, "worker.js"), worker);
  // A static page can subscribe to a different installed executable by index.
  const rootPlan = plans[0];
  const editors = scriptData({
    hash: rootPlan.hash,
    rootViewId: rootPlan.rootViewId,
    localEditors: rootPlan.localEditors,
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
    "map.js": map,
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
    rootPlan.collections.length &&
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
        lineage: lock.lineage,
        source: {
          ...bundleSource,
          export: plans[0].name,
          hash: plans[0].hash,
        },
        // Imports share the root lineage and install with the root plan.
        plans: plans.map(({ file }) => resolve(output, file)),
        libraries: [],
        bootstrap: { inputs, ...bootstrap },
      },
      null,
      2,
    ),
  );
  return [
    resolve(root, "runtime/client/demo/serve.ts"),
    ...(cacheAssets ? ["--cache-assets"] : []),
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
  if (
    !entry ||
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
    )).join(" "),
  );
}
