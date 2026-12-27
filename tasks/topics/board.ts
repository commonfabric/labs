/** Selects a board and joins the rows of a discussion. */

import { dirname } from "@std/path/dirname";
import { fromFileUrl } from "@std/path/from-file-url";
import { join } from "@std/path/join";
import { resolve } from "@std/path/resolve";

import { z } from "zod";

import { sha256 } from "@commonfabric/content-hash";

import type { Topic } from "./topic.ts";

export const launcher = fromFileUrl(new URL("../../bin/cf", import.meta.url));
export const DEFAULT_TOPICS_BOARD =
  "cf://watershed.saga-castor.ts.net/did:peer:3zQmNwKmwFBKtBSM3iCah3MUXD5rC9eqeyHYdvhGq3gZBG2t/cfrow1:0089e3b2e5206a968aa38d045f4343d6743e9c709877bad7332b9c93094f3adc";
export const DEFAULT_TOPICS_DEPLOYMENT =
  "did:peer:3zQmYMJzM1B5uaqe4yVm6pPebWpzMoopFjd82yphzgadYQLC";
export const row = z.string().regex(
  /^cf:\/\/[^/]+\/[^/]+\/cfrow1:[a-f0-9]{64}$/,
);
/** One signed session configuration and its principal-specific storage. */
export interface Board {
  address: string;

  /** The DID of the identity the board is read and written as. */
  viewer: string;
  env: Record<string, string>;
  scope: string;
  path: string;
}

/** The message of anything thrown. */
export function messageOf(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

/** Explains a board whose module is not the one this checkout's client reads. */
export function mismatch(detail: string) {
  return new Error(
    "This checkout's Topics client does not understand the board (" + detail +
      "). The checkout is probably older than the board. Update it, or set" +
      " TOPICS_LABS_ROOT to an up-to-date Labs checkout, and run the command" +
      " again. If the checkout is up to date, the board is older than it.",
  );
}

/** Says when `CF_IDENTITY` names a key other than the one the task signs with. */
export function identityWarning(key?: string, ignored?: string) {
  if (!ignored || (key !== undefined && pathOf(key) === pathOf(ignored))) {
    return;
  }
  return "The Topics task does not sign with CF_IDENTITY (" + ignored + "). " +
    (key ? "It signs with " + key + ". " : "CF_KEY_FILE is not set. ") +
    "Set CF_KEY_FILE to the key to sign with.";
}

/** Reads a reply from cf or the board as `schema` describes it. */
export function understand<T>(schema: z.ZodType<T>, value: unknown): T {
  const result = schema.safeParse(value);
  if (result.success) return result.data;
  const [issue] = result.error.issues;
  throw mismatch(
    issue.message + (issue.path.length ? " at " + issue.path.join(".") : ""),
  );
}

/** Resolves a file passed to a task relative to the caller's directory. */
export function pathOf(file: string) {
  return resolve(Deno.env.get("INIT_CWD") ?? Deno.cwd(), file);
}

/** Selects the same signer and deployment as cf. */
export async function boardFor(identity?: string): Promise<Board> {
  const custom = Deno.env.get("TOPICS_BOARD")?.replace(/\/$/, "");
  const address = custom || DEFAULT_TOPICS_BOARD;
  if (!row.safeParse(address).success) {
    throw new Error(
      "TOPICS_BOARD must be a full cf:// instance address (cf://<host>/<space-did>/cfrow1:<hex>).",
    );
  }
  const key = identity ?? Deno.env.get("CF_KEY_FILE");
  const warning = identityWarning(key, Deno.env.get("CF_IDENTITY"));
  if (warning) console.error(warning);
  const env: Record<string, string> = {};
  if (key) env.CF_KEY_FILE = pathOf(key);
  if (!custom && !Deno.env.get("CF_DEPLOYMENT")) {
    env.CF_DEPLOYMENT = DEFAULT_TOPICS_DEPLOYMENT;
  }
  if (!Deno.env.get("CF_SERVER")) {
    const host = new URL(address).host;
    env.CF_SERVER = (/^(localhost|127\.0\.0\.1|\[::1\])(:|$)/.test(host)
      ? "ws://"
      : "wss://") + host;
  }
  const { did } = understand(
    z.object({ did: z.string() }),
    await cf({ env }, "identity"),
  );
  const scope = JSON.stringify([
    address,
    env.CF_SERVER ?? Deno.env.get("CF_SERVER"),
    env.CF_DEPLOYMENT ?? Deno.env.get("CF_DEPLOYMENT"),
    did,
  ]);
  const id = sha256(new TextEncoder().encode(scope)).toHex();
  const cache = Deno.env.get("XDG_CACHE_HOME") ??
    join(Deno.env.get("HOME")!, ".cache");
  return {
    address,
    viewer: did,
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
    const text = (output || decode.decode(result.stderr)).trim();
    throw new Error("cf " + args[0] + " failed: " + (messageIn(text) ?? text));
  }
  return JSON.parse(output);
}

/** The message of the JSON reply `text` holds, if it holds one. */
function messageIn(text: string) {
  try {
    return z.object({ message: z.string() }).parse(JSON.parse(text)).message;
  } catch {
    return undefined;
  }
}

type Rows = { address: string; value: unknown }[];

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
const edge = z.object({ 0: row, 1: row, 2: z.int().positive(), 3: z.string() });

/** Joins the four projections by permanent row address at a single revision. */
export function assemble([threads, replies, links, mentions]: Rows[]) {
  const topics = new Map<string, Topic>();
  const numbers = new Set<number>();
  for (const { address, value } of threads) {
    const r = understand(thread, value);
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
    const r = understand(reply, value);
    topic(r[4]).comments.push({
      address,
      author: r[0],
      body: r[3] + r[1].join(""),
      sentAt: r[2] * 1000,
    });
  }
  for (const { address, value } of links) {
    const r = understand(link, value);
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
    const r = understand(edge, value);
    const source = topic(r[0]);
    const target = r[1];
    // Imported batches can contain multiple edges to the same destination.
    if (!source.edges[target]) source.mentions.push(target);
    source.edges[target] = address;
    (source.mentionLabels ??= {})[target] = "top/" + r[2] + " " + r[3];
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
