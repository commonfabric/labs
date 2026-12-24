/**
 * Imports a public board into a fresh local space using the row server's
 * signed directory. The snapshot supplies display names. The authenticated
 * importer owns the new audits and the server supplies their timestamps.
 */

import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, resolve } from "@std/path";

import { provision } from "../demo/serve.ts";
import {
  readTopics as readSnapshot,
  seed,
  type SnapshotTopic,
  topicsEntry,
} from "../bench/bench-topics-snapshot.ts";
import { build } from "./build-browser.ts";
import { spaceDatabase } from "./space-path.ts";

export type { SnapshotTopic };

const root = fromFileUrl(new URL("../../../", import.meta.url));

/** Drops unusable comments, links and mentions during standalone imports. */
export function readTopics(path: string, limit?: number) {
  return readSnapshot(path, limit, "skip");
}

/** Installs the plan, imports through authenticated events and optionally exercises the live space. */
export async function importTopics(
  dir: string,
  topics: SnapshotTopic[],
  exercise?: (
    origin: string,
    credentials: (viewer: number) => Promise<string>,
  ) => Promise<void>,
) {
  await Deno.mkdir(dir, { recursive: true });
  for await (const _entry of Deno.readDir(dir)) {
    throw new Error("Choose a fresh output directory.");
  }
  const args = await build(
    topicsEntry,
    dir,
    "127.0.0.1:0",
    resolve(root, "runtime/client/demo/topics.json"),
  );
  const core = resolve(root, "runtime/core");
  const binaries = Deno.env.get("CF_TEST_BIN_DIR");
  if (!binaries) {
    const status = await new Deno.Command("cargo", {
      cwd: core,
      args: [
        "build",
        "--locked",
        "--release",
        "--workspace",
        "--bin",
        "commonfabric-row-server",
      ],
    }).spawn().status;
    if (!status.success) throw new Error("Server build failed");
  }
  const command = resolve(
    binaries ?? resolve(core, "target/release"),
    "commonfabric-row-server",
  );
  let space: string;
  {
    await using resources = new AsyncDisposableStack();
    const { child, ids, signers } = await provision(
      resources,
      [{ dir }],
      dir,
      command,
    );
    space = ids[0];
    const start = performance.now();
    await seed(child.native + "/spaces/" + space, dir, topics, signers);
    console.log({ importMs: performance.now() - start });
    await exercise?.(child.native, async (viewer) => {
      const key = await Deno.readFile(
        resolve(dir, "viewer-" + viewer + ".seed"),
      );
      return JSON.stringify({
        seed: key.toHex(),
        identity: signers.identity,
        space,
      });
    });
  }
  const file = await Deno.stat(spaceDatabase(dir, space));
  console.log({ sqliteBytes: file.size });
  if (!exercise) console.log(args.join(" "));
}

if (import.meta.main) {
  const usage = "Expected --snapshot FILE --out DIR [--limit N]";
  const { snapshot, out, limit } = parseArgs(Deno.args, {
    string: ["snapshot", "out", "limit"],
    unknown() {
      throw new Error(usage);
    },
  });
  if (!snapshot || !out) throw new Error(usage);
  await importTopics(
    out,
    await readTopics(snapshot, limit === undefined ? undefined : Number(limit)),
  );
}
