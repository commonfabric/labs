/** Resolves a configured space into exact document routes and a viewer index. */

import { resolve } from "@std/path";

/** A compiled directory and its presentation in the development space. */
export interface Instance {
  /** Path component below the space. */
  slug: string;

  /** Optional display title. */
  name?: string;

  /** Build output relative to the space manifest. */
  directory: string;

  /** Whether bootstrap rows need the extended fixture loader. */
  fixture?: boolean;
}

function slug(value: string) {
  if (typeof value !== "string" || !/^[a-z0-9][a-z0-9_-]*$/i.test(value)) {
    throw new Error("Expected a space or instance slug.");
  }
  return value;
}

/** Validates the complete path table before any native process starts. */
export function spaceRoutes(
  base: string,
  space: string,
  instances: Instance[],
) {
  if (!Array.isArray(instances) || !instances.length) {
    throw new Error("Expected at least one instance.");
  }
  const prefix = "/" + slug(space) + "/";
  const paths = new Set<string>();
  return instances.map(({ slug: id, name, directory, fixture }) => {
    const path = prefix + slug(id);
    if (paths.has(path)) throw new Error("Duplicate instance path " + path);
    paths.add(path);
    if (
      !directory || typeof directory !== "string" ||
      (name !== undefined && (typeof name !== "string" || !name.trim())) ||
      (fixture !== undefined && typeof fixture !== "boolean")
    ) {
      throw new Error("Invalid instance at " + path);
    }
    return { path, name: name ?? id, dir: resolve(base, directory), fixture };
  });
}

/** Lists only configured paths. A viewer change regenerates every link. */
export function spaceIndex(
  space: string,
  routes: readonly { path: string; name: string }[],
  count: number,
  viewer: number,
) {
  const options = Array.from(
    { length: count },
    (_, i) =>
      `<option value="${i}"${
        i === viewer ? " selected" : ""
      }>Viewer ${i}</option>`,
  );
  const links = routes.map(({ path, name }) =>
    `<li><a href="${path}?viewer=${viewer}">${
      name.replaceAll("&", "&amp;").replaceAll("<", "&lt;")
    }<span aria-hidden="true">→</span></a></li>`
  );
  return new Response(
    `<!doctype html>
<html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="icon" href="data:,"><title>${space}</title>
<style>
body{font:1rem/1.5 system-ui;background:#f5f7fa;color:#192c42;margin:0}
main{max-width:36rem;margin:8vh auto;padding:1.25rem}
header{display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap}
h1{overflow-wrap:anywhere}select,a{font:inherit;padding:.65rem 1rem;border:1px solid #ccd6df;border-radius:.6rem;background:white}
ul{list-style:none;padding:0}a{display:block;color:#175aaa;text-decoration:none;margin:.65rem 0;overflow-wrap:anywhere}
a:hover,a:focus{border-color:currentColor}a span{float:right}
</style>
<main><header><h1>${space}</h1><form method="get">
<select name="viewer" aria-label="Development identity" onchange="this.form.requestSubmit()">${
      options.join("")
    }</select>
</form></header><nav><ul>${links.join("")}</ul></nav></main></html>`,
    {
      headers: {
        "content-type": "text/html;charset=utf-8",
        "cache-control": "private, no-store",
        "referrer-policy": "no-referrer",
        "x-dns-prefetch-control": "off",
      },
    },
  );
}
