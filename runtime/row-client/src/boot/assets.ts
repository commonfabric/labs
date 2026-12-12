/** Packages the browser shell for inline cold delivery or cacheable asset URLs. */

import { sha256 } from "@commonfabric/content-hash";

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { readCoreReply } from "../protocol/binary.ts";
import { bindWasmCore } from "../worker/mod.ts";
import {
  type Bytes,
  decodeServerMessage,
  encodeMessage,
} from "../protocol/mod.ts";

/** Script and core used by both loading modes. */
export interface Assets {
  readonly js: Bytes;
  readonly wasm: Bytes;
}

/** Produces the deployable entry with its registered UI components. */
export async function buildShell(wasm: Bytes): Promise<Assets> {
  const result = await new Deno.Command(Deno.execPath(), {
    cwd: new URL("../../../../", import.meta.url),
    args: [
      "bundle",
      "--minify",
      "--sourcemap=inline",
      "--platform",
      "browser",
      "runtime/row-client/src/boot/browser.ts",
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
  return { js: new TextEncoder().encode(source.slice(0, offset)), wasm };
}

/** Serves a private first screen and immutable, content-addressed assets. */
export function shellResponses(
  screen: { html: string; session: string; digest: string },
  generation: string,
  assets: Assets,
  inline: boolean,
  authorized: (request: Request, session: string) => boolean,
  live?: string,
) {
  const js = "/" + sha256(assets.js).toHex() + ".js";
  const url = "/" + sha256(assets.wasm).toHex() + ".wasm";
  const config = JSON.stringify({
    session: screen.session,
    digest: screen.digest,
    generation,
    live,
    url,
    wasm: inline ? assets.wasm.toBase64() : undefined,
  }).replaceAll("<", "\\u003c");
  const script = inline
    ? '<script type="module">' +
      new TextDecoder().decode(assets.js).replace(/<\/script/gi, "<\\/script") +
      "</script>"
    : '<script type="module" src="' + js + '"></script>';
  const html = screen.html + '<script id="boot" type="application/json">' +
    config + "</script>" + script;
  return (request: Request) => {
    const path = new URL(request.url).pathname;
    if (path === "/") {
      if (!authorized(request, screen.session)) {
        return new Response(null, { status: 403 });
      }
      return new Response(html, {
        headers: {
          "content-type": "text/html;charset=utf-8",
          "cache-control": "private, no-store",
        },
      });
    }
    if (path !== js && path !== url) return new Response(null, { status: 404 });
    const bytes = path === js ? assets.js : assets.wasm;
    return new Response(
      new Response(bytes).body!.pipeThrough(new CompressionStream("gzip")),
      {
        headers: {
          "content-type": path === js ? "text/javascript" : "application/wasm",
          "content-encoding": "gzip",
          "cache-control": "public, max-age=31536000, immutable",
        },
      },
    );
  };
}

/** Resolves an admitted rows-only server image with the same core the browser runs. */
export async function resolveFirst(bytes: Bytes, wasm: Bytes) {
  const message = decodeServerMessage(bytes);
  if (message.kind !== "first" || message.seq !== 1n || message.changes) {
    throw new Error("Expected cold rows");
  }
  const core = bindWasmCore(
    (await WebAssembly.instantiate(wasm, {})).instance.exports,
  );
  browserCoreCodec.decodeDelivery(readCoreReply(await core.deliver(bytes)), 1n);
  const changes = readCoreReply(await core.tick(Date.now()));
  const batch = browserCoreCodec.decodeChanges(changes);
  return encodeMessage({
    ...message,
    changes: batch.deadlineMs === undefined ? changes : changes.slice(0, -8),
  });
}
