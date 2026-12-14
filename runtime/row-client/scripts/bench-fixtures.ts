/** Builds five signed, disposable spaces and restarts the release host per sample. */

import { dirname, join, resolve } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import { searchText } from "@commonfabric/pattern-language";
import { rows } from "@commonfabric/pattern-language/fidelity/fabrichat";

import { connectDirectory } from "../demo/session.ts";
import { provision } from "../demo/serve.ts";
import { run, withServer } from "../integration/browser.ts";
import {
  readTopics,
  seed,
  type SnapshotTopic,
} from "../../../base/pattern-language/fidelity/topics/test/snapshot.ts";

/** Cargo workspace for the server, compiler and workload targets. */
export const core = resolve(import.meta.dirname!, "../../core");

/** Returns the latest board export and a content identity for baseline matching. */
async function snapshot(path?: string, quick = false) {
  const dir = join(Deno.env.get("HOME") ?? ".", "cf-snapshots");
  if (!path) {
    const files = [];
    try {
      for await (const item of Deno.readDir(dir)) {
        if (item.isFile && /^topics-board.*\.json$/.test(item.name)) {
          const file = join(dir, item.name);
          files.push({
            file,
            time: (await Deno.stat(file)).mtime?.getTime() ?? 0,
          });
        }
      }
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
    }
    path = files.sort((a, b) => b.time - a.time)[0]?.file;
  }
  if (path) {
    const bytes = await Deno.readFile(path);
    const limit = quick
      ? Math.min(100, JSON.parse(new TextDecoder().decode(bytes)).topics.length)
      : undefined;
    const topics = await readTopics(path, limit);
    if (topics.length < 50) throw new Error("At least 50 topics are required");
    return {
      topics,
      source: "snapshot",
      digest: sha256(bytes).toHex(),
    };
  }
  console.error("No Topics snapshot found. Using 200 synthetic public topics.");
  const topics: SnapshotTopic[] = Array.from({ length: 200 }, (_, i) => ({
    numericId: i + 1,
    id: "top/" + (i + 1),
    author: { name: "Taylor" },
    confidentiality: "public",
    title: (i % 2 ? "SQLite" : "Topics") + " meeting " + i,
    body: "Meeting agenda",
    comments: [],
    links: [],
    mentions: [],
  }));
  return { topics, source: "synthetic", digest: "synthetic-200" };
}

const home = [
  {
    relation: "/PerSpace",
    subject: 0,
    fields: { owner: { context: "principal" } },
  },
  {
    relation: "directory",
    id: "header",
    private: true,
    singleton: false,
    fields: { label: "Garden" },
  },
  {
    relation: "spaces",
    id: "garden",
    private: true,
    singleton: false,
    fields: { name: "Garden", did: "garden", role: "owner", membershipId: "" },
  },
];
const chat = [
  ...rows.map((row) => ({ ...row, singleton: false })),
  {
    relation: "/PerUser",
    fields: { profile: { 0: "Mira", 1: { context: "principal" } } },
    attest: ["profile"],
  },
];
const entries = {
  home: "system/home/main.tsx",
  chat: "system/fabrichat/main.tsx",
  poll: "apps/lunch-poll/main.tsx",
  note: "apps/shared-note/main.tsx",
  topics: "../base/pattern-language/fidelity/topics/main.tsx",
};

/** Prepares the shared browser build using the repository's standalone builder. */
async function compile(temp: string, target: string) {
  // The standalone builder invokes unprofiled Cargo builds and links its
  // verifier with rustc. Scope the release defaults to that subprocess.
  const path = Deno.env.get("PATH")!;
  for (const tool of ["cargo", "rustc"]) {
    const flags = tool === "cargo"
      ? 'if [ "$1" = build ]; then shift; set -- build --release "$@"; fi'
      : 'set -- -O "$@"';
    await Deno.writeTextFile(
      join(temp, tool),
      `#!/bin/sh
${flags}
PATH="$BENCH_PATH" exec ${tool} "$@"
`,
      { mode: 0o700 },
    );
  }
  const results = await Promise.allSettled(
    Object.entries(entries).map(async ([name, entry]) => {
      const dir = join(temp, name);
      let bootstrap = join(
        import.meta.dirname!,
        "../demo",
        entry.split("/")[1] + ".json",
      );
      if (name === "home" || name === "chat") {
        bootstrap = dir + ".json";
        await Deno.writeTextFile(
          bootstrap,
          JSON.stringify({ rows: name === "home" ? home : chat }),
        );
      }
      const result = await new Deno.Command(Deno.execPath(), {
        args: [
          "run",
          "-A",
          "--frozen",
          join(import.meta.dirname!, "build-browser.ts"),
          resolve(core, "../../patterns-row", entry),
          dir,
          "--compiler=rust",
          ...(name === "note" || name === "topics"
            ? []
            : ["--bootstrap", bootstrap]),
        ],
        env: {
          PATH: temp + ":" + path,
          BENCH_PATH: path,
          CARGO_TARGET_DIR: target,
        },
        stderr: "inherit",
      }).output();
      if (!result.success) throw new Error("Build failed for " + name);
      return { name, dir };
    }),
  );
  return results.map((result) => {
    if (result.status === "rejected") throw result.reason;
    return result.value;
  });
}

/** Installs each root through the real signed directory. All database writes stay in temp. */
export async function prepare(
  temp: string,
  release: string,
  port: number,
  path?: string,
  quick = false,
) {
  const { topics, source, digest } = await snapshot(path, quick && !path);
  const term = topics.some((t) => /sqlite/i.test(t.body + " " + t.title))
    ? "sqlite"
    : topics[0].title.match(/[\p{L}\p{N}]+/u)?.[0] ?? "topics";
  const matches = searchText(topics, term, {
    fields: (row) => [row.title, row.body],
    weights: [2, 1],
    prefix: true,
  }).slice(0, 50).map((hit) => hit.row.numericId);
  if (!matches.length) throw new Error("Expected a matching topic");
  const server = join(release, "commonfabric-row-server");
  Deno.env.set("ROW_FIXTURE_RELEASE", "1");
  Deno.env.set("CARGO_TARGET_DIR", dirname(release));
  const routes = await compile(temp, dirname(release));
  await using resources = new AsyncDisposableStack();
  const sourceDir = join(temp, "parked");
  await Deno.mkdir(sourceDir);
  const data = join(temp, "sample");
  const { child, ids, signers } = await provision(
    resources,
    routes,
    sourceDir,
    server,
  );
  const demos = [];
  for (const [i, { name, dir }] of routes.entries()) {
    const space = ids[i];
    if (name === "topics") {
      console.error("Seeding", topics.length, source, "topics");
      await seed(child.native + "/spaces/" + space, dir, topics, signers);
    }
    const lock = JSON.parse(
      await Deno.readTextFile(join(dir, "instance.lock")),
    );
    const config = join(dir, "server.json");
    const listen = "127.0.0.1:" + port;
    await Deno.writeTextFile(
      config,
      JSON.stringify({
        listen,
        static_dir: join(dir, "public"),
        data_dir: data,
      }),
    );
    const handlers: Record<string, number> = lock.handlers.active;
    const { socket, metadata } = await connectDirectory(
      child.native + "/spaces/" + space,
      0,
      signers,
    );
    socket.close();
    const root: { instanceId: string; rootViewId: number; planHash: string } =
      metadata.instances[0];
    demos.push({
      name,
      space,
      root,
      signers,
      handlers,
      term,
      matches,
      topicCount: topics.length,
      async serve(visit: (url: string) => Promise<void>) {
        await run("cp", [
          Deno.build.os === "darwin" ? "-cR" : "-R",
          sourceDir,
          data,
        ]);
        try {
          await withServer(
            server,
            ["--compile-mode", "in-process", config],
            async (host) => {
              if (host !== listen) {
                throw new Error("Unexpected benchmark server address");
              }
              await visit("http://" + host);
            },
            { CF_ROW_SIGNING_SEED_FILE: join(data, "deployment.seed") },
          );
        } finally {
          await Deno.remove(data, { recursive: true });
        }
      },
      async credentials(viewer: number) {
        const seed =
          (await Deno.readFile(join(sourceDir, "viewer-" + viewer + ".seed")))
            .toHex();
        return JSON.stringify({ seed, identity: signers.identity, space });
      },
    });
  }
  const size = async (file: string) =>
    (await Deno.stat(join(routes[0].dir, "public", file))).size;
  return {
    demos,
    snapshot: { source, digest, count: topics.length },
    jsBytes: await size("main.js") + await size("worker.js"),
    wasmBytes: await size("commonfabric_core_wasm.wasm"),
  };
}

/** One installed root with a private set of viewer credentials. */
export type Demo = Awaited<ReturnType<typeof prepare>>["demos"][number];
