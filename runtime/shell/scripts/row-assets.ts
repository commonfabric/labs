/** Publishes a self-contained browser build. The manifest switches last. */

import { parseArgs } from "@std/cli/parse-args";
import { walkSync } from "@std/fs/walk";
import { dirname, join, resolve } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";

import { buildShell } from "../../row-client/src/boot/assets.ts";
import {
  assetPath,
  buildManifest,
} from "../../row-client/src/boot/manifest.ts";

const root = resolve(import.meta.dirname!, "../../..");
const core = join(root, "runtime/core");
const wasm = "commonfabric_core_wasm.wasm";
const inputs = [
  "Cargo.lock",
  "Cargo.toml",
  "rust-toolchain.toml",
  "wasm/build-browser.sh",
  "wasm/layout.py",
  ...["abi", "exec", "ir", "kernel", "oplib", "store", "verify", "wasm"]
    .flatMap((name) => [name + "/src", name + "/Cargo.toml"]),
].map((name) => join(core, name));

/** Reuses the optimized module across JavaScript builds and output directories. */
async function browserCore() {
  const path = join(core, "target/browser", wasm);
  await Deno.mkdir(dirname(path), { recursive: true });
  const stamp = (await Deno.stat(path).catch((error) => {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }))?.mtime;
  if (
    !stamp || inputs.some((input) => {
      const info = Deno.statSync(input);
      if (!info.isDirectory) return !info.mtime || info.mtime > stamp;
      for (const file of walkSync(input)) {
        const time = Deno.statSync(file.path).mtime;
        if (!time || time > stamp) return true;
      }
      return false;
    })
  ) {
    const status = await new Deno.Command("bash", {
      cwd: core,
      args: ["wasm/build-browser.sh", path],
    }).spawn().status;
    if (!status.success) throw new Error("Browser core build failed");
  }
  return await Deno.readFile(path);
}

/** Keeps a navigation pinned to one inventory across concurrent publications. */
async function build(out: string) {
  const [{ js, worker }, binary] = await Promise.all([
    buildShell("../shell/src/row/entry.ts"),
    browserCore(),
  ]);
  const main = assetPath("main.js", sha256(js).toHex());
  const script = assetPath("worker.js", sha256(worker).toHex());
  const module = assetPath(wasm, sha256(binary).toHex());
  const html = new TextEncoder().encode(`<!doctype html>
<html lang="en"><head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<title>Common Fabric</title>
<link rel="icon" href="data:,">
</head><body>
<script>
(() => {
  const initial = location.href;
  if (/^\\/row\\/join(?:\\/|$)/.test(location.pathname)) {
    history.replaceState(null, "", "/row/join");
  }
  import("${main}").then(({ startRowShell }) =>
    startRowShell(initial, { worker: "${script}", wasm: "${module}" }));
})();
</script>
</body></html>`);
  const files = {
    "index.html": html,
    "main.js": js,
    "worker.js": worker,
    [wasm]: binary,
  };
  const manifest = buildManifest(files);
  async function publish(path: string, bytes: Uint8Array) {
    const dest = join(out, path);
    const dir = dirname(dest);
    await Deno.mkdir(dir, { recursive: true });
    const temp = await Deno.makeTempFile({ dir });
    try {
      await Deno.writeFile(temp, bytes);
      await Deno.rename(temp, dest);
    } catch (error) {
      await Deno.remove(temp);
      throw error;
    }
  }
  for (const file of manifest.files) {
    await publish(file.path, files[file.name]);
    await publish(file.name, files[file.name]);
  }
  const bytes = new TextEncoder().encode(JSON.stringify(manifest));
  await publish(assetPath("build-manifest.json", sha256(bytes).toHex()), bytes);
  await publish("build-manifest.json", bytes);
  console.log("Published", manifest.identifier, "in", out);
}

const { out, watch, _ } = parseArgs(Deno.args, {
  string: ["out"],
  boolean: ["watch"],
  default: { out: join(core, "target/row-assets") },
  unknown: (flag) => {
    throw new Error("Unexpected argument " + flag);
  },
});
if (_.length || !out) {
  throw new Error("Usage: row-assets [--out DIR] [--watch]");
}
if (!watch) {
  await build(resolve(out));
} else {
  const sources = [
    ...inputs,
    ...[
      "runtime/row-client/src",
      "runtime/shell/src",
      "runtime/shell/scripts",
      "runtime/ui/src",
      "runtime/lib-shell/src",
      "runtime/core/abi/browser-codec.ts",
      "runtime/core/browser-support.json",
      "base",
      "deno.jsonc",
      "deno.lock",
    ]
      .map((name) => join(root, name)),
  ];
  using watcher = Deno.watchFs(sources);
  // A fresh module graph picks up changes to the builder and shared metadata.
  const rebuild = () =>
    new Deno.Command(Deno.execPath(), {
      args: ["run", "-A", "--frozen", import.meta.filename!, "--out", out],
    }).spawn().status;
  // Coalesce editor rename bursts and serialize builds, including edits
  // received while the previous compiler is running.
  let running = rebuild();
  let scheduled = false;
  for await (const event of watcher) {
    if (event.kind === "access" || scheduled) continue;
    scheduled = true;
    running = running.then(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
      scheduled = false;
      return await rebuild();
    });
  }
}
