/** Launches one development space from compiled directories and built-in fixtures. */

import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, join, resolve } from "@std/path";

import { serve } from "../demo/serve.ts";
import { build } from "./build-browser.ts";

const builtins = new Map([
  [
    "lunch",
    {
      entry: "../../../base/pattern-language/survey/lunch-poll/main.tsx",
      bootstrap: "../demo/lunch-poll.json",
    },
  ],
  [
    "note",
    {
      entry: "../../../patterns/apps/shared-note/main.tsx",
      bootstrap: "../demo/shared-note.json",
    },
  ],
]);

const usage =
  "Usage: space-demo.ts --space NAME [--port PORT] [--data-dir DIR] [--home-root DIR] [--cache-assets] [--dev-origin ORIGIN] [--fixture lunch|note|SLUG]... [SLUG=DIR]...";
const args = parseArgs(Deno.args, {
  string: [
    "_",
    "space",
    "port",
    "data-dir",
    "home-root",
    "dev-origin",
    "fixture",
  ],
  collect: ["dev-origin", "fixture"],
  boolean: ["cache-assets"],
  default: { port: "8090" },
  unknown(arg) {
    if (arg.startsWith("-")) throw new Error(usage);
    return true;
  },
});
if (
  args["data-dir"] === "" || args["home-root"] === "" || !args.space ||
  (!args._.length && !args.fixture.length)
) {
  throw new Error(usage);
}
const fixtures = new Set(args.fixture);
const instances = args._.map((arg) => {
  if (typeof arg !== "string") throw new Error(usage);
  const split = arg.indexOf("=");
  if (split < 1 || split === arg.length - 1) throw new Error(usage);
  const slug = arg.slice(0, split);
  return {
    slug,
    directory: resolve(arg.slice(split + 1)),
    fixture: fixtures.delete(slug),
  };
});
const temp = await Deno.makeTempDir();
try {
  for (const slug of fixtures) {
    const app = builtins.get(slug);
    if (!app) throw new Error("Unknown fixture slug.");
    const directory = join(temp, slug);
    const file = (path: string) => fromFileUrl(new URL(path, import.meta.url));
    await build(
      file(app.entry),
      directory,
      undefined,
      file(app.bootstrap),
      args["cache-assets"],
    );
    instances.push({ slug, directory, fixture: true });
  }
  const path = join(temp, "space.json");
  await Deno.writeTextFile(
    path,
    JSON.stringify({
      listen: "127.0.0.1:" + args.port,
      dev_origins: args["dev-origin"],
      space: args.space,
      data_dir: args["data-dir"] && resolve(args["data-dir"]),
      home_root: args["home-root"] && resolve(args["home-root"]),
      instances,
    }),
  );
  await serve([
    ...(args["cache-assets"] ? ["--cache-assets"] : []),
    path,
  ]);
} finally {
  await Deno.remove(temp, { recursive: true });
}
