/** Reads complete, revision-consistent discussions through the signed CLI. */

import { dirname } from "@std/path/dirname";
import { fromFileUrl } from "@std/path/from-file-url";
import { join } from "@std/path/join";
import { resolve } from "@std/path/resolve";

import { z } from "zod";

import { sha256 } from "@commonfabric/content-hash";
import { FrameWriter } from "@commonfabric/row-client/protocol";

import { discussion, type Topic } from "./mirror.ts";

const launcher = fromFileUrl(new URL("../../bin/cf", import.meta.url));
const row = z.string().regex(/^cf:\/\/[^/]+\/[^/]+\/cfrow1:[a-f0-9]{64}$/);
const page = z.object({
  status: z.literal("first"),
  generation: z.number(),
  edits: z.array(z.object({
    op: z.enum(["place", "update"]),
    address: row,
    at: z.number().optional(),
    fields: z.record(z.string(), z.unknown()).optional(),
  })),
});
const snapshot = z.object({
  version: z.string(),
  topics: z.array(discussion),
});

/** One signed session configuration and its principal-specific storage. */
export interface Board {
  address: string;
  env: Record<string, string>;
  scope: string;
  path: string;
}

/** Resolves a file passed to a task relative to the caller's directory. */
export function pathOf(file: string) {
  return resolve(Deno.env.get("INIT_CWD") ?? Deno.cwd(), file);
}

/** Selects the same signer and deployment as cf. */
export async function boardFor(identity?: string): Promise<Board> {
  const address = Deno.env.get("TOPICS_BOARD")?.replace(/\/$/, "");
  if (!address || !row.safeParse(address).success) {
    throw new Error(
      "Set TOPICS_BOARD to the full cf:// instance address of the migrated Topics board.",
    );
  }
  const key = identity ?? Deno.env.get("CF_KEY_FILE");
  const env: Record<string, string> = {};
  if (key) env.CF_KEY_FILE = pathOf(key);
  if (!Deno.env.get("CF_SERVER")) {
    const host = new URL(address).host;
    env.CF_SERVER = (/^(localhost|127\.0\.0\.1|\[::1\])(:|$)/.test(host)
      ? "ws://"
      : "wss://") + host;
  }
  const { did } = z.object({ did: z.string() }).parse(
    await cf({ env }, "identity"),
  );
  const scope = JSON.stringify([
    address,
    env.CF_SERVER ?? Deno.env.get("CF_SERVER"),
    Deno.env.get("CF_DEPLOYMENT"),
    did,
  ]);
  const id = sha256(new TextEncoder().encode(scope)).toHex();
  const cache = Deno.env.get("XDG_CACHE_HOME") ??
    join(Deno.env.get("HOME")!, ".cache");
  return {
    address,
    env,
    scope,
    path: join(cache, "commonfabric", "topics", id + ".json"),
  };
}

/** Runs the checkout's client with the user's deployment pin and journal. */
export async function cf(
  board: Pick<Board, "env">,
  ...args: string[]
): Promise<unknown> {
  const result = await new Deno.Command(launcher, {
    args,
    env: board.env,
    stdin: "null",
  }).output();
  const decode = new TextDecoder();
  const output = decode.decode(result.stdout);
  if (!result.success) {
    const error = output || decode.decode(result.stderr);
    throw new Error("cf " + args[0] + " failed. " + error.trim());
  }
  return JSON.parse(output);
}

/** Pairs placements with their single projected field, excluding referenced rows. */
export function rowsOf(data: z.infer<typeof page>) {
  const fields = new Map<string, unknown>();
  const placed = [];
  for (const edit of data.edits) {
    if (edit.op === "place") {
      if (edit.at === undefined) throw new Error("Missing row position.");
      placed.push({ address: edit.address, at: edit.at });
    } else {
      const values = Object.values(edit.fields ?? {});
      if (values.length !== 1 || fields.has(edit.address)) {
        throw new Error("Unexpected Topics projection.");
      }
      fields.set(edit.address, values[0]);
    }
  }
  if (fields.size !== placed.length) {
    throw new Error("Incomplete Topics projection.");
  }
  return placed.sort((a, b) => a.at - b.at).map(({ address }) => ({
    address,
    value: fields.get(address),
  }));
}

// cf read accepts a positional literal list in --parameters. The board
// queries each take a single numeric offset into the stored rows.
function offset(start: number) {
  const writer = new FrameWriter("payload");
  writer.u32(1);
  writer.u8(3);
  writer.f64(start);
  return writer.finish().toHex();
}

const windowResult = z.object({
  0: z.int().nonnegative(),
  1: z.array(z.object({ 0: row, 1: z.record(z.string(), z.unknown()) })),
});

/** Follows the board's next offset even across fully retracted windows. */
export async function readWindows(
  fetchPage: (parameters: string) => Promise<unknown>,
) {
  const rows = [];
  const seen = new Set<string>();
  let start = 0;
  for (;;) {
    const data = page.parse(await fetchPage(offset(start)));
    const result = rowsOf(data);
    if (result.length !== 1) {
      throw new Error("Expected one Topics query result.");
    }
    const { 0: next, 1: batch } = windowResult.parse(result[0].value);
    for (const { 0: address, 1: value } of batch) {
      if (seen.has(address)) {
        throw new Error("A row occurred twice while paging the Topics board.");
      }
      seen.add(address);
      rows.push({ address, value });
    }
    if (!next) return rows;
    if (next <= start) throw new Error("The Topics page did not advance.");
    start = next;
  }
}

// The compiler numbers nested record fields in lexical order. The outer
// projection ID depends on the installation's lock.
const thread = z.object({
  0: z.number(),
  1: z.string(),
  2: z.string(),
  3: z.array(z.string()),
  4: z.number(),
  5: z.int().positive(),
  6: z.string(),
});
const reply = z.object({
  0: z.string(),
  1: z.array(z.string()),
  2: z.number(),
  3: z.string(),
  4: row,
});
const link = z.object({
  0: z.string(),
  1: z.string(),
  2: z.string(),
  3: z.number(),
  4: row,
  5: z.string(),
});
const edge = z.object({ 0: row, 1: row });

async function discussions(board: Board) {
  // A cold space loads the same installation for each signed session.
  // Bound the work in flight while reading a large board.
  const views = [];
  for (const view of ["threads", "replies", "links", "mentions"]) {
    views.push(
      await readWindows((parameters) =>
        cf(
          board,
          "read",
          board.address + "/" + view,
          "--parameters",
          parameters,
        )
      ),
    );
  }
  return assemble(views);
}

type Rows = ReturnType<typeof rowsOf>;

/** Joins the four projections by permanent row address at a single revision. */
export function assemble([threads, replies, links, mentions]: Rows[]) {
  const topics = new Map<string, Topic>();
  const numbers = new Set<number>();
  for (const { address, value } of threads) {
    const r = thread.parse(value);
    if (numbers.has(r[5])) throw new Error("Duplicate Topic number.");
    numbers.add(r[5]);
    topics.set(address, {
      address,
      number: String(r[5]),
      title: r[6],
      body: r[2] + r[3].join(""),
      createdBy: r[1],
      createdAt: r[4] * 1000,
      lastActivityAt: r[0] * 1000,
      comments: [],
      links: [],
      mentions: [],
      edges: {},
    });
  }
  const topic = (id: string) => {
    const result = topics.get(id);
    if (!result) throw new Error("A discussion references a missing Topic.");
    return result;
  };
  for (const { address, value } of replies) {
    const r = reply.parse(value);
    topic(r[4]).comments.push({
      address,
      author: r[0],
      body: r[3] + r[1].join(""),
      sentAt: r[2] * 1000,
    });
  }
  for (const { address, value } of links) {
    const r = link.parse(value);
    topic(r[4]).links.push({
      address,
      addedBy: r[0],
      label: r[1],
      kind: r[2],
      addedAt: r[3] * 1000,
      url: r[5],
    });
  }
  for (const { address, value } of mentions) {
    const r = edge.parse(value);
    const source = topic(r[0]);
    const target = topic(r[1]);
    // Imported batches can contain multiple edges to the same destination.
    if (!source.edges[target.address]) source.mentions.push(target.address);
    source.edges[target.address] = address;
  }
  return [...topics.values()];
}

/** Publishes a complete private file atomically. */
export async function save(path: string, value: unknown) {
  const dir = dirname(path);
  await Deno.mkdir(dir, { recursive: true, mode: 0o700 });
  const tmp = await Deno.makeTempFile({ dir });
  try {
    await Deno.writeTextFile(tmp, JSON.stringify(value));
    await Deno.rename(tmp, path);
  } catch (error) {
    await Deno.remove(tmp);
    throw error;
  }
}

/** Reads a local copy, distinguishing absence from malformed content. */
export async function load(path: string): Promise<unknown> {
  try {
    return JSON.parse(await Deno.readTextFile(path));
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return;
    throw error;
  }
}

async function version(board: Board) {
  const result = page.parse(
    await cf(board, "read", board.address + "/revision"),
  );
  return result.generation + "/" + z.int().parse(rowsOf(result)[0]?.value);
}

/** Checks the live revision before reusing a copy and across all read windows. */
export async function refresh(
  board: Board,
  options: { offline?: boolean; rebuild?: boolean } = {},
): Promise<Topic[]> {
  const cached = options.rebuild
    ? undefined
    : snapshot.optional().parse(await load(board.path));
  if (options.offline) {
    if (!cached) throw new Error("No local copy. Run topics sync first.");
    return cached.topics;
  }
  const start = await version(board);
  if (cached?.version === start) return cached.topics;
  const topics = await discussions(board);
  if (await version(board) !== start) {
    throw new Error("The board changed during sync. Run sync again.");
  }
  await save(board.path, { version: start, topics });
  return topics;
}

/** Follows revisions on one connection, including its initial delivery. */
export async function* updates(board: Board) {
  const stop = new AbortController();
  const child = new Deno.Command(launcher, {
    signal: stop.signal,
    args: ["follow", board.address + "/revision"],
    env: board.env,
    stdout: "piped",
    stdin: "null",
  }).spawn();
  try {
    let pending = "";
    for await (
      const chunk of child.stdout.pipeThrough(new TextDecoderStream())
    ) {
      const lines = (pending + chunk).split("\n");
      pending = lines.pop()!;
      for (const line of lines) {
        z.object({ status: z.enum(["first", "delta"]) }).parse(
          JSON.parse(line),
        );
        yield await refresh(board);
      }
    }
    throw new Error("The Topics subscription ended.");
  } finally {
    stop.abort();
    await child.status;
  }
}
