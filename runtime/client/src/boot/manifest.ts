/** Publication and independent hosting of an immutable browser build. */

import { sha256 } from "@commonfabric/content-hash";

import support from "../../../core/browser-support.json" with { type: "json" };
import type { Bytes, CoreSupport } from "../protocol/mod.ts";

const encoder = new TextEncoder();
const digest = /^[0-9a-f]{64}$/;

/** Execution capabilities of the browser core produced by the build script. */
export const browserSupport: CoreSupport = support;

const types = {
  "commonfabric_core_wasm.wasm": "application/wasm",
  "index.html": "text/html;charset=utf-8",
  "main.js": "text/javascript",
  "map.js": "text/javascript",
  "worker.js": "text/javascript",
};

/** Logical file names in a standalone browser directory. */
type Name = keyof typeof types;

/** A resource hashed over its decoded HTTP representation. */
export interface BuildFile {
  /** Standalone file name. */
  name: Name;
  /** Absolute path on the embedding origin. */
  path: string;
  /** Lowercase digest of the uncompressed bytes. */
  sha256: string;
  /** Uncompressed byte count. */
  length: number;
  /** Media type supplied by both hosts. */
  contentType: string;
}

/** Canonical inventory, in file name order, of one engine build. */
export interface BuildManifest extends CoreSupport {
  /** Diagnostic identifier derived from the inventory. */
  identifier: string;
  /** Every public file, including the core. */
  files: BuildFile[];
}

/** Returns the content address used by the native server and embedding hosts. */
export function assetPath(name: Name | "build-manifest.json", hash: string) {
  return "/assets/" + hash + "/" + name;
}

/** Creates the manifest in a fixed field order independent of input order. */
export function buildManifest(
  resources: Record<Exclude<Name, "map.js">, Bytes> & { "map.js"?: Bytes },
  { formats, profiles } = browserSupport,
): BuildManifest {
  const files = (Object.keys(types) as Name[]).filter((name) =>
    name !== "map.js" || resources[name]
  ).map((name) => {
    const bytes = resources[name]!;
    const hash = sha256(bytes).toHex();
    return {
      name,
      path: assetPath(name, hash),
      sha256: hash,
      length: bytes.length,
      contentType: types[name],
    };
  });
  const inventory = { formats, profiles, files };
  const identifier = sha256(encoder.encode(JSON.stringify(inventory))).toHex();
  return { identifier, ...inventory };
}

/** Validates the entire inventory before following any resource path. */
function parseManifest(bytes: Bytes): BuildManifest {
  const m: BuildManifest = JSON.parse(new TextDecoder().decode(bytes));
  const names = Object.keys(types).filter((name) =>
    name !== "map.js" || m?.files?.length === Object.keys(types).length
  );
  if (
    !m || typeof m.identifier !== "string" || !m.identifier ||
    !Array.isArray(m.formats) || !m.formats.length ||
    !m.formats.every((n) => Number.isInteger(n) && n > 0 && n <= 0xffffffff) ||
    !Array.isArray(m.profiles) || !m.profiles.length ||
    !m.profiles.every((p) => typeof p === "string" && digest.test(p)) ||
    !Array.isArray(m.files) || m.files.length !== names.length ||
    !m.files.every((f, i) =>
      f && f.name === names[i] && f.contentType === types[f.name] &&
      typeof f.sha256 === "string" && digest.test(f.sha256) &&
      f.path === assetPath(f.name, f.sha256) &&
      Number.isSafeInteger(f.length) && f.length > 0
    )
  ) throw new Error("Invalid build manifest");
  return m;
}

/** Mirrors a complete verified build, or just the startup files for a running page. */
export async function loadBuild(
  url: URL,
  request = fetch,
  scope: "startup" | "complete" = "complete",
) {
  if (
    url.pathname !== "/build-manifest.json" &&
    !/^\/assets\/[a-f0-9]{64}\/build-manifest\.json$/.test(url.pathname)
  ) {
    throw new Error("Invalid build manifest location");
  }
  const resources = new Map<string, () => Response>();
  const read = async (path: string) => {
    const response = await request(new URL(path, url.origin), {
      credentials: "omit",
      redirect: "error",
      cache: path === "/build-manifest.json" ? "no-store" : "default",
    });
    if (!response.ok) throw new Error("Build resource unavailable");
    return new Uint8Array(await response.arrayBuffer());
  };
  const publish = (path: string, bytes: Bytes, type: string) => {
    resources.set(path, () =>
      new Response(bytes, {
        headers: {
          "content-type": type,
          "cache-control": "public, max-age=31536000, immutable",
          "x-content-type-options": "nosniff",
        },
      }));
  };
  const bytes = await read(url.pathname);
  const path = assetPath("build-manifest.json", sha256(bytes).toHex());
  if (url.pathname !== "/build-manifest.json" && url.pathname !== path) {
    throw new Error("Build manifest digest mismatch");
  }
  const manifest = parseManifest(bytes);
  publish(path, bytes, "application/json");
  await Promise.all(manifest.files.map(async (file) => {
    if (scope === "startup" && file.name === "map.js") return;
    const data = await read(file.path);
    if (data.length !== file.length || sha256(data).toHex() !== file.sha256) {
      throw new Error("Build file length or digest mismatch");
    }
    publish(file.path, data, file.contentType);
  }));
  const paths = new Map(manifest.files.map((f) => [f.name, f.path]));
  const index = paths.get("index.html")!;
  return {
    manifest,
    /** Uses the bytes just verified, without a second network request. */
    file(name: Name) {
      const resource = resources.get(paths.get(name)!);
      if (!resource) throw new Error("File outside the loaded build");
      return resource();
    },
    serve(request: Request) {
      const { pathname } = new URL(request.url);
      const target = pathname === "/"
        ? index
        : pathname === "/build-manifest.json"
        ? path
        : pathname;
      const resource = resources.get(target);
      if (!resource) return new Response(null, { status: 404 });
      const response = resource();
      if (pathname === "/") {
        // As the server sends a page (CLIENT-146).
        response.headers.set("cache-control", "no-cache");
        response.headers.set("vary", "*");
      } else if (pathname !== target) {
        response.headers.set("cache-control", "no-store");
      }
      return response;
    },
  };
}
