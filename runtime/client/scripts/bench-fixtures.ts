/** Builds signed, disposable spaces and restarts the release host per sample. */

import { join, resolve } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import { searchText } from "@commonfabric/pattern-language";

import { connectDirectory } from "../demo/session.ts";
import { chatLayout, messages, roomEntry, roomRows } from "./bench-chat.ts";
import { compile, install, type SeedRow, tools } from "./bench-install.ts";
import { checkVotes, type Scenario, seedPoll } from "./bench-stress.ts";
import {
  readTopics,
  seed,
  type SnapshotTopic,
} from "../../../base/pattern-language/topics/test/snapshot.ts";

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
  return {
    topics: generate(200),
    source: "synthetic",
    digest: "synthetic-200",
  };
}

/** Generates public topics with a deterministic search order and cross-references. */
function generate(length: number): SnapshotTopic[] {
  return Array.from({ length }, (_, i) => ({
    numericId: i + 1,
    id: "top/" + (i + 1),
    author: { name: "Taylor" },
    confidentiality: "public",
    title: (i % 2 ? "SQLite" : "Topics") + " meeting " + i,
    body: "Meeting agenda",
    comments: [],
    links: [],
    mentions: i === length - 1 ? ["top/1"] : [],
  }));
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
const chat = roomRows(true);
const entries = {
  home: "system/home/main.tsx",
  chat: "system/fabrichat/main.tsx",
  poll: "apps/lunch-poll/main.tsx",
  note: "apps/shared-note/main.tsx",
  topics: "../base/pattern-language/topics/main.tsx",
};

const emptyRoom = roomRows(false);

/** Compiles the scale variant in a private copy, keeping the room UI and send verb. */
async function windowedChat(temp: string, partitioned: boolean) {
  const dir = join(temp, partitioned ? "partitioned" : "windowed");
  const entry = await roomEntry(dir, 50);
  const path = resolve(entry, "../rows.tsx");
  let changed = await Deno.readTextFile(path);
  if (partitioned) {
    // Each collection requires a distinct row type. An archived top-level
    // message has no thread, quote, deletion or attachment.
    const lengths = ["s.messages.length"];
    for (const i of chatLayout.history.keys()) {
      changed = changed.replace(
        "export interface Chat {",
        `export interface Chat {
        history${i}: Default<Archived${i}[], []>;
        oldBodies${i}: Default<OldBody${i}[], []>;`,
      );
      changed += `
        interface OldBody${i} extends Body {}
        interface Archived${i} {
          room: string;
          body: OldBody${i};
          stamp: string;
          sent: number;
          replies: number;
          edited: boolean;
          status: string;
        }
      `;
      lengths.push("s.history" + i + ".length");
    }
    const main = await Deno.readTextFile(entry);
    const counted = main.replace(
      "<h4>Conversations</h4>",
      `$&<small>{${lengths.join("+")}} messages</small>`,
    );
    if (main === counted) throw new Error("Missing chat header");
    await Deno.writeTextFile(entry, counted);
  }
  await Deno.writeTextFile(path, changed);
  return entry;
}

/** Chooses a new edge available through the first page and title picker. */
function reference(topics: SnapshotTopic[]) {
  const first = topics.slice(0, 50);
  const source = first.find((t) => !t.mentions.length) ?? first[0];
  for (const candidate of first) {
    const term = candidate.title.match(/[\p{L}\p{N}]+/u)?.[0];
    if (!term) continue;
    const hits = searchText(topics, term, {
      fields: (row) => [row.title],
      weights: [1],
      prefix: true,
    });
    const target = hits.slice(0, 10).find(({ row }) =>
      row.numericId !== source.numericId && !source.mentions.includes(row.id)
    )?.row;
    if (target) {
      return { from: source.numericId, to: target.numericId, term };
    }
  }
  throw new Error("No new reference available in the Topics picker");
}

/** Computes the independent ordered search result for each board. */
function search(topics: SnapshotTopic[]) {
  const term = topics.some((t) => /sqlite/i.test(t.body + " " + t.title))
    ? "sqlite"
    : topics[0]?.title.match(/[\p{L}\p{N}]+/u)?.[0] ?? "topics";
  const matches = searchText(topics, term, {
    fields: (row) => [row.title, row.body],
    weights: [2, 1],
    prefix: true,
  }).slice(0, 50).map((hit) => hit.row.numericId);
  if (topics.length && !matches.length) {
    throw new Error("Expected a matching topic");
  }
  return { term, matches, topicCount: topics.length };
}

/** Installs one pristine database per size. Each measured visit restarts on a copy. */
export async function prepare(
  temp: string,
  release: string,
  port: number,
  path?: string,
  quick = false,
  suite = "all",
  rebuild = false,
) {
  const board = await snapshot(path, quick && !path);
  Deno.env.set("ROW_FIXTURE_RELEASE", "1");
  Deno.env.set("CARGO_TARGET_DIR", resolve(release, ".."));
  const build = await tools(temp, release, rebuild);
  const server = join(release, "commonfabric-row-server");
  const poll: SeedRow[] = [];
  const compiled = new Map<string, Awaited<ReturnType<typeof compile>>>();
  async function create(name: keyof typeof entries, scenario: Scenario) {
    const { kind } = scenario;
    const key = name +
      (kind === "core"
        ? ""
        : kind === "burst"
        ? ".burst." + scenario.users + "x" + scenario.rounds
        : kind === "scale"
        ? ".scale." + scenario.size
        : ".readScale." + scenario.votes);
    console.error("Preparing", key);
    const target = name === "chat" && kind === "scale"
      ? scenario.size === 10000 ? "partitioned-chat" : "windowed-chat"
      : name;
    let app = compiled.get(target);
    if (!app) {
      const entry = target !== name
        ? await windowedChat(temp, target === "partitioned-chat")
        : resolve(core, "../../patterns", entries[name]);
      app = await compile(
        join(temp, "build-" + target),
        release,
        entry,
        name === "chat" ? resolve(entry, "../..") : undefined,
      );
      compiled.set(target, app);
    }
    const topics = name === "topics"
      ? (kind === "scale" ? generate(scenario.size) : board.topics)
      : [];
    const users = kind === "burst"
      ? scenario.users
      : kind === "readScale"
      ? Math.ceil(scenario.votes / 14) + 1
      : 2;
    const rows = name === "home"
      ? home
      : name === "chat"
      ? kind === "core"
        ? chat
        : kind === "scale"
        ? [...emptyRoom, ...messages(scenario.size)]
        : emptyRoom
      : name === "poll"
      ? poll
      : [];
    if (name === "chat" || name === "poll") {
      if (!compiled.has("home")) {
        compiled.set(
          "home",
          await compile(
            join(temp, "build-home"),
            release,
            resolve(core, "../../patterns", entries.home),
          ),
        );
      }
      if (!compiled.has("profile")) {
        compiled.set(
          "profile",
          await compile(
            join(temp, "build-profile"),
            release,
            resolve(core, "../../patterns/system/profile/main.tsx"),
          ),
        );
      }
    }
    const installed = await install(
      join(temp, key),
      server,
      port,
      build,
      app,
      rows,
      users,
      name === "chat" || name === "poll" ? compiled.get("home") : undefined,
      name === "chat" || name === "poll" ? compiled.get("profile") : undefined,
    );
    const { space, signers } = installed;
    const optionRelation = name === "poll" ? app.relation("options") : 0;
    const voteView = app.lock.views.active["entry#LunchPoll.votes"];
    let options: string[] = [];
    let root!: { instanceId: string; rootViewId: number; planHash: string };
    const { dir, hash } = app;
    const prepared = await installed.seed(async (url) => {
      const origin = url + "/spaces/" + space;
      if (topics.length) await seed(origin, dir, topics, signers);
      const { socket, metadata } = await connectDirectory(origin, 0, signers);
      socket.close();
      root = metadata.instances[0];
      if (root.planHash !== hash) {
        throw new Error("Unexpected installed root " + name);
      }
      if (name === "poll" && kind !== "core") {
        const votes = kind === "readScale" ? scenario.votes : 0;
        const count = kind === "burst" ? scenario.rounds : 14;
        const context = { ...installed, root, optionRelation };
        options = await seedPoll(context, url, users, count, votes);
        await checkVotes(context, url, voteView, votes);
      }
    });
    return {
      ...installed,
      prepared,
      name,
      key,
      scenario,
      options,
      optionRelation,
      voteView,
      root,
      linked: new Set(
        topics.filter((t) => t.mentions.length).map((t) => t.numericId),
      ),
      topicRelation: topics.length ? app.relation("topics") : 0,
      topicViews: app.lock.views.active,
      reference: topics.length ? reference(topics) : undefined,
      ...search(topics),
    };
  }
  const demos = [];
  if (suite !== "stress" && suite !== "topics") {
    for (const name of ["home", "chat", "poll", "note"] as const) {
      demos.push(await create(name, { kind: "core" }));
    }
  }
  // All suites exercise the real board. A combined run samples it once.
  demos.push(await create("topics", { kind: "core" }));
  if (suite !== "core" && suite !== "topics") {
    const n = quick ? 2 : 10;
    demos.push(await create("poll", { kind: "burst", users: n, rounds: n }));
    for (const votes of quick ? [14] : [74, 296, 1184]) {
      demos.push(await create("poll", { kind: "readScale", votes }));
    }
    demos.push(
      await create("chat", { kind: "burst", users: quick ? 2 : 4, rounds: 2 }),
    );
    for (const size of quick ? [60] : [10, 30, 100, 300, 10000]) {
      demos.push(await create("chat", { kind: "scale", size }));
    }
  }
  if (suite !== "core") {
    for (const size of quick ? [100] : [100, 1000, 10000]) {
      demos.push(await create("topics", { kind: "scale", size }));
    }
  }
  return {
    demos,
    snapshot: {
      source: board.source,
      digest: board.digest,
      count: board.topics.length,
    },
    jsBytes: build.jsBytes,
    wasmBytes: build.wasmBytes,
  };
}

/** One installed root with a private set of viewer credentials. */
export type Demo = Awaited<ReturnType<typeof prepare>>["demos"][number];
