/** Launches one development space from slug=directory arguments. */

import { parseArgs } from "@std/cli/parse-args";
import { resolve } from "@std/path";

import { serve } from "../demo/serve.ts";

const usage =
  "Usage: space-demo.ts --space NAME [--port PORT] [--home-root DIR] [--cache-assets] [--dev-origin ORIGIN] [--fixture SLUG]... SLUG=DIR ...";
const args = parseArgs(Deno.args, {
  string: ["_", "space", "port", "home-root", "dev-origin", "fixture"],
  collect: ["dev-origin", "fixture"],
  boolean: ["cache-assets"],
  default: { port: "8090" },
  unknown(arg) {
    if (arg.startsWith("-")) throw new Error(usage);
    return true;
  },
});
if (args["home-root"] === "" || !args.space || !args._.length) {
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
if (fixtures.size) throw new Error("Unknown fixture slug.");
const path = await Deno.makeTempFile();
try {
  await Deno.writeTextFile(
    path,
    JSON.stringify({
      listen: "127.0.0.1:" + args.port,
      dev_origins: args["dev-origin"],
      space: args.space,
      home_root: args["home-root"] && resolve(args["home-root"]),
      instances,
    }),
  );
  await serve(undefined, [
    "--dev-principals",
    "2",
    ...(args["cache-assets"] ? ["--cache-assets"] : []),
    path,
  ]);
} finally {
  await Deno.remove(path);
}
