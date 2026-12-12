/** Packages the registered shell, dedicated worker and core in one response. */

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { readCoreReply } from "../protocol/binary.ts";
import { bindWasmCore } from "../worker/mod.ts";
import {
  type Bytes,
  decodeServerMessage,
  encodeMessage,
} from "../protocol/mod.ts";

/** Bundles a browser entry and checks its transitive runtime dependencies. */
async function bundle(entry: string): Promise<Bytes> {
  const result = await new Deno.Command(Deno.execPath(), {
    cwd: new URL("../../../../", import.meta.url),
    args: [
      "bundle",
      "--minify",
      "--sourcemap=inline",
      "--platform",
      "browser",
      "runtime/row-client/" + entry,
    ],
  }).output();
  if (!result.success) throw new Error(new TextDecoder().decode(result.stderr));
  // Check the code that survived bundling, including indirect component
  // dependencies. The map itself is never part of the response.
  const source = new TextDecoder().decode(result.stdout);
  const marker = "//# sourceMappingURL=data:application/json;base64,";
  const offset = source.lastIndexOf(marker);
  if (offset < 0) throw new Error("Missing browser source map");
  const map = JSON.parse(atob(source.slice(offset + marker.length).trim()));
  for (const path of map.sources) {
    if (/(?:^|\/)runtime\/(?:runner|runtime-client|html)\//.test(path)) {
      throw new Error("Replaced package in browser bundle: " + path);
    }
  }
  return new TextEncoder().encode(source.slice(0, offset));
}

/** Builds the page and worker as independent module graphs. */
export async function buildShell() {
  const [js, worker] = await Promise.all([
    bundle("demo/main.ts"),
    bundle("src/worker/core-worker.ts"),
  ]);
  return { js, worker };
}

/** Compresses the entire navigation, including the inline base64 overhead. */
export function shellResponse(
  screen: { html: string; session: string; digest: string },
  config: {
    generation: string;
    live: string;
    viewer: number;
    viewers: string[];
    wasm: string;
    worker: string;
  },
  js: string,
) {
  const data = JSON.stringify({
    session: screen.session,
    digest: screen.digest,
    ...config,
  }).replaceAll("<", "\\u003c");
  const html = screen.html + '<script id="boot" type="application/json">' +
    data + '</script><script id="client" type="module">' +
    js.replace(/<\/script/gi, "<\\/script") + "</script>";
  return new Response(
    new Response(html).body!.pipeThrough(new CompressionStream("gzip")),
    {
      headers: {
        "content-type": "text/html;charset=utf-8",
        "content-encoding": "gzip",
        "cache-control": "private, no-store",
        "referrer-policy": "no-referrer",
      },
    },
  );
}

/** Resolves an admitted rows-only server image with the same core the browser runs. */
export async function resolveFirst(bytes: Bytes, wasm: WebAssembly.Module) {
  const message = decodeServerMessage(bytes);
  if (message.kind !== "first" || message.seq !== 1n || message.changes) {
    throw new Error("Expected cold rows");
  }
  const core = bindWasmCore(
    (await WebAssembly.instantiate(wasm, {})).exports,
  );
  browserCoreCodec.decodeDelivery(readCoreReply(await core.deliver(bytes)), 1n);
  const changes = readCoreReply(await core.tick(Date.now()));
  const batch = browserCoreCodec.decodeChanges(changes);
  return encodeMessage({
    ...message,
    changes: batch.deadlineMs === undefined ? changes : changes.slice(0, -8),
  });
}
