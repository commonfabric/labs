/** Packages the shell, dedicated worker and core for a prefilled navigation. */

// deno-lint-ignore no-external-import -- Native zlib exposes byte-aligned flushes and incremental CRCs.
import { constants, crc32, deflateRawSync, gzipSync } from "node:zlib";

import { sha256 } from "@commonfabric/content-hash";

import {
  browserCoreCodec,
  initialChanges,
} from "../../../core/abi/browser-codec.ts";
import { readCoreReply } from "../protocol/binary.ts";
import {
  type Bytes,
  decodeServerMessage,
  encodeMessage,
  FrameWriter,
} from "../protocol/mod.ts";
import { bindWasmCore } from "../worker/mod.ts";
import { assetPath } from "./manifest.ts";
import { requireOldestWebKit } from "./syntax.ts";

/** Bundles a browser entry and checks its transitive runtime dependencies. */
async function bundle(entry: string, mapPath?: string): Promise<Bytes> {
  const result = await new Deno.Command(Deno.execPath(), {
    cwd: new URL("../../../../", import.meta.url),
    args: [
      "bundle",
      "--minify",
      ...(mapPath ? ["--external=./map-layer.ts"] : []),
      "--sourcemap=inline",
      "--platform",
      "browser",
      "runtime/client/" + entry,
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
    if (
      /(?:^|\/)(?:runtime\/(?:runner|runtime-client|html|toolshed|memory|piece)|base\/(?:ts-transformers|schema-generator)|connectors)\//
        .test(path)
    ) {
      throw new Error("Replaced package in browser bundle: " + path);
    }
  }
  const code = source.slice(0, offset);
  await requireOldestWebKit("The program of " + entry, code);
  if (!mapPath) return new TextEncoder().encode(code);
  if (
    map.sources.some((path: string) =>
      /\/(leaflet|cf-map\/(map-layer|styles)\.ts)/.test(path)
    )
  ) {
    throw new Error("Map assets in the initial browser bundle");
  }
  // An updated page can run from a blob URL. Resolve the immutable module
  // against the embedding origin even then.
  const lazyImport = 'import("./map-layer.ts")';
  if (code.includes("./map-layer.ts") && !code.includes(lazyImport)) {
    throw new Error("Unrecognized map import in the browser bundle");
  }
  return new TextEncoder().encode(code.replaceAll(
    lazyImport,
    `import(new URL(${JSON.stringify(mapPath)},location.origin).href)`,
  ));
}

/** Bundles a page with the immutable URL of its lazy map module. */
export function buildPage(entry: string, map: Bytes) {
  return bundle(entry, assetPath("map.js", sha256(map).toHex()));
}

/** Builds the page and worker as independent module graphs. */
export async function buildShell(entry = "src/boot/main.ts") {
  // Run sequentially so cold Deno caches do not race populating the esbuild binary.
  const map = await bundle("../ui/src/v2/components/cf-map/map-layer.ts");
  const js = await buildPage(entry, map);
  const worker = await bundle("src/worker/core-worker.ts");
  return { js, worker, map };
}

interface Screen {
  html: string;
  session: string;
  digest: string;
}

interface Navigation {
  /** Pinned deployment identity for signed update discovery. */
  identity?: string;
  generation: string;
  live: string;

  /** Enables owner controls on the signed development relay. */
  history?: boolean;

  /** Whether the signed session can refer to unchanged child views. */
  mountReuse?: boolean;

  viewer: number;
  viewers: string[];
  localEditors?: [number, number][];
}

/** Appends fixed DEFLATE blocks inside one gzip member for HTTP decoders. */
function gzipWithSuffix(suffix: Bytes) {
  const size = suffix.length;
  const blocks = deflateRawSync(suffix, { level: 9 });
  // For a fixed suffix, CRC32 is affine in the incoming CRC. Tabulate the
  // effect of each bit once so the trailer only needs the prefix at runtime.
  const base = crc32(suffix);
  const effects = Array.from(
    { length: 32 },
    (_, bit) => crc32(suffix, 2 ** bit) ^ base,
  );
  return (prefix: Bytes) => {
    // Z_SYNC_FLUSH ends on a byte boundary and leaves the final block flag
    // clear. The independent suffix supplies the final block.
    const head = gzipSync(prefix, {
      level: 5,
      finishFlush: constants.Z_SYNC_FLUSH,
    });
    const seed = crc32(prefix);
    let sum = base;
    for (let bit = 0; bit < 32; bit++) {
      if (seed & (1 << bit)) sum ^= effects[bit];
    }
    const body = new Uint8Array(head.length + blocks.length + 8);
    body.set(head);
    body.set(blocks, head.length);
    const trailer = new DataView(body.buffer, body.length - 8);
    trailer.setUint32(0, sum, true);
    trailer.setUint32(4, prefix.length + size, true);
    return body;
  };
}

/** Keeps embedded JSON inside the script element even for arbitrary strings. */
export function scriptData(value: object) {
  return JSON.stringify(value).replaceAll("<", "\\u003c");
}

/** Splits the boot object between per-session fields and static assets. */
function prepareResponse(
  assets: undefined | {
    wasmUrl: string;
    workerUrl: string;
  },
  script: string,
) {
  const encoder = new TextEncoder();
  const gzip = gzipWithSuffix(encoder.encode(
    (assets ? "," + scriptData(assets).slice(1) : "}") + "</script>" + script,
  ));
  return (screen: Screen, config: Navigation) => {
    const data = scriptData({
      session: screen.session,
      digest: screen.digest,
      ...config,
    });
    const prefix = screen.html + '<script id="boot" type="application/json">' +
      data.slice(0, -1);
    return new Response(gzip(encoder.encode(prefix)), {
      headers: {
        "content-type": "text/html;charset=utf-8",
        "content-encoding": "gzip",
        "cache-control": "private, no-store",
        "referrer-policy": "no-referrer",
        "x-dns-prefetch-control": "off",
      },
    });
  };
}

/** Prepares one build and its optional immutable HTTP resources at startup. */
export function prepareShell(
  wasm: Bytes,
  worker: Bytes,
  js: Bytes,
  cacheAssets: boolean,
  map?: Bytes,
) {
  const assets = new Map<string, (request: Request) => Response>();

  /** Exposes only known build outputs under the hash of their decoded bytes. */
  function publish(bytes: Bytes, extension: "js" | "wasm" | "map.js") {
    const hash = sha256(bytes).toHex();
    const path = extension === "map.js"
      ? assetPath(extension, hash)
      : "/assets/" + hash + "." + extension;
    const body = new Uint8Array(gzipSync(bytes, { level: 9 }));
    const tag = '"' + hash + '"';
    const headers = {
      "cache-control": "public, max-age=31536000, immutable",
      "content-encoding": "gzip",
      "content-type": extension === "wasm"
        ? "application/wasm"
        : "text/javascript",
      "etag": "W/" + tag,
    };
    assets.set(path, (request) => {
      const matches = request.headers.get("if-none-match")?.split(",").some(
        (value) =>
          value.trim() === "*" || value.trim().replace(/^W\//, "") === tag,
      );
      return matches
        ? new Response(null, { status: 304, headers })
        : new Response(body, { headers });
    });
    return path;
  }

  if (map) publish(map, "map.js");

  // CLIENT-57 needs a single cold response. Keep executable data separate
  // from session JSON and escape script terminators in both module sources.
  if (!cacheAssets) {
    const source = (bytes: Bytes) =>
      new TextDecoder().decode(bytes).replace(/<\/script/gi, "<\\/script");
    const response = prepareResponse(
      undefined,
      '<script id="core" type="application/wasm">' + wasm.toBase64() +
        "</script>" +
        '<script id="worker" type="text/plain">' + source(worker) +
        "</script>" +
        '<script id="client" type="module">' + source(js) + "</script>",
    );
    return { response, assets };
  }
  const response = prepareResponse(
    { wasmUrl: publish(wasm, "wasm"), workerUrl: publish(worker, "js") },
    '<script id="client" type="module" src="' + publish(js, "js") +
      '"></script>',
  );
  return { response, assets };
}

/** Resolves an admitted rows-only server image with the same core the browser runs. */
export async function resolveFirst(
  bytes: Bytes,
  wasm: WebAssembly.Module,
  bindings?: Bytes,
) {
  let message = decodeServerMessage(bytes);
  if (message.kind !== "first" || message.seq !== 1n || message.changes) {
    throw new Error("Expected cold rows");
  }
  if (bindings?.length) {
    const metadata = new FrameWriter("payload");
    metadata.bytes(message.identifiers);
    metadata.bytes(bindings);
    message = { ...message, identifiers: metadata.finish() };
    bytes = encodeMessage(message);
  }
  const core = bindWasmCore(
    (await WebAssembly.instantiate(wasm, {})).exports,
  );
  browserCoreCodec.decodeDelivery(readCoreReply(await core.deliver(bytes)), 1n);
  const changes = readCoreReply(await core.tick(Date.now()));
  return encodeMessage({
    ...message,
    changes: initialChanges(changes),
  });
}
