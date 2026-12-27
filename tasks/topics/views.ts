/** The live windows exported by the interactive Topics pattern. */

import { z } from "zod";

import { tokenize } from "@commonfabric/pattern-language/tokenizer";

import { assemble, row, understand } from "./board.ts";
import type { Session } from "./session.ts";
import type { Listing } from "./topic.ts";

const delivery = z.object({
  status: z.enum(["first", "delta"]),
  edits: z.array(z.object({
    op: z.enum(["place", "remove", "update"]),
    address: row,
    at: z.int().nonnegative().optional(),
    fields: z.record(z.string(), z.unknown()).optional(),
    removed: z.array(z.number()).optional(),
  })),
});
type Fields = Record<string, unknown>;

/** A cf window only retains placed rows. Referenced addresses need no slots. */
export class Window {
  #order: string[] = [];
  #fields = new Map<string, Fields>();

  apply(value: unknown) {
    const { status, edits } = understand(delivery, value);
    if (status === "first") {
      this.#fields.clear();
      this.#order = [];
    }
    for (const e of edits) {
      if (e.op === "update") {
        const fields = this.#fields.get(e.address) ?? {};
        for (const key of e.removed ?? []) delete fields[key];
        this.#fields.set(e.address, Object.assign(fields, e.fields));
        continue;
      }
      const at = this.#order.indexOf(e.address);
      if (at >= 0) this.#order.splice(at, 1);
      if (e.op === "remove") this.#fields.delete(e.address);
      else this.#order.splice(understand(z.int(), e.at), 0, e.address);
    }
    return this.#order.map((address) => {
      const fields = this.#fields.get(address);
      if (!fields) throw new Error("Incomplete Topics projection.");
      return fields;
    });
  }
}

function single(fields: Fields) {
  const values = Object.values(fields);
  if (values.length !== 1) throw new Error("Expected one projected field.");
  return values[0];
}

function scalar(view: Window, value: unknown) {
  const rows = view.apply(value);
  if (rows.length !== 1) throw new Error("Expected one Topics result.");
  return single(rows[0]);
}

const summary = z.object({
  0: z.number(),
  1: row,
  2: z.string(),
  3: z.int(),
  4: z.number(),
  5: z.int().positive(),
  6: z.string(),
});
function listing(value: unknown): Listing {
  const r = understand(summary, value);
  return {
    lastActivityAt: r[0] * 1000,
    address: r[1],
    createdBy: r[2],
    comments: r[3],
    createdAt: r[4] * 1000,
    number: String(r[5]),
    title: r[6],
  };
}

/** Receives the visible activity page in server order. */
export async function* activity(
  session: Pick<Session, "follow">,
  signal?: AbortSignal,
  after?: string,
) {
  const view = new Window();
  for await (
    const reply of session.follow("activity", undefined, signal, after)
  ) yield view.apply(reply).map(listing);
}

const indexes = ["matches", "replies", "resources"];

/** Show direct hits promptly. An empty result needs all three baselines. */
export async function watchSearch(
  session: Pick<Session, "follow">,
  query: string,
  signal: AbortSignal,
  receive: (items: Listing[]) => void,
) {
  if (signal.aborted) return;
  const batches = new Map<string, Listing[]>();
  const stop = new AbortController();
  const until = AbortSignal.any([signal, stop.signal]);
  // A full window of direct hits leaves no slots for replies or links.
  const more = Promise.withResolvers<void>();
  try {
    await Promise.all(indexes.map(async (name) => {
      if (name !== "matches") await more.promise;
      if (until.aborted) return;
      const view = new Window();
      try {
        for await (const reply of session.follow(name, query, until)) {
          batches.set(
            name,
            view.apply(reply).map((fields) => listing(single(fields))),
          );
          if (until.aborted) return;
          if (name === "matches" && batches.get(name)!.length < 50) {
            more.resolve();
          }
          const hits = merge(indexes.map((key) => batches.get(key) ?? []));
          if (
            batches.size === indexes.length ||
            (batches.has("matches") && hits.length)
          ) receive(hits);
        }
      } finally {
        if (name === "matches") more.resolve();
      }
    }));
  } finally {
    stop.abort();
  }
}

/** Keeps the best occurrence per thread, prioritizing direct matches. */
export async function search(
  session: Pick<Session, "read">,
  text: string,
  similar = false,
) {
  if (!text.trim()) {
    return new Window().apply(await session.read("activity")).slice(0, 50).map(
      listing,
    );
  }
  const query = similar ? relatedTerms(text) : text;
  const read = async (view: string) =>
    new Window().apply(await session.read(view, query)).map((fields) =>
      listing(single(fields))
    );
  const direct = await read(similar ? "related" : "matches");
  if (similar || direct.length === 50) return direct;
  return merge([direct, ...await Promise.all(indexes.slice(1).map(read))]);
}

function merge(batches: Listing[][]) {
  const hits = new Map<string, Listing>();
  for (const hit of batches.flat()) {
    if (!hits.has(hit.address)) hits.set(hit.address, hit);
  }
  return [...hits.values()].slice(0, 50);
}

/** A bounded any-word query lets the board's index do the ranking. */
export function relatedTerms(text: string) {
  const terms = new Set<string>();
  for (const { term } of tokenize(text)) {
    if (
      term.length >= 3 &&
      !/^(the|are|this|that|and|for|with|from|have|would|can|when|not|what|into|but|was|you|our|has|its|will|should)$/
        .test(term)
    ) terms.add(term);
    if (terms.size === 32) break;
  }
  return [...terms].join(" ") || text.slice(0, 256);
}

const lookup = z.object({
  0: z.array(z.object({ 0: row, 1: z.int().positive() })),
});

/** Only address fragments require traversing the board's row identifiers. */
export async function numberOf(session: Pick<Session, "read">, ref: string) {
  const number = /^(?:top\/|#)?([0-9]{1,16})$/.exec(ref)?.[1];
  if (number && Number.isSafeInteger(+number) && +number > 0) return +number;
  const id = /^(?:cfrow1:)?([0-9a-f]{8,64})$/i.exec(ref)?.[1]?.toLowerCase();
  if (!id && !row.safeParse(ref).success) {
    throw new Error("Invalid Topic reference.");
  }
  let hit: number | undefined;
  for (let start = 0;; start += 512) {
    const batch = understand(
      lookup,
      scalar(new Window(), await session.read("lookup", start)),
    )[0];
    for (const entry of batch) {
      if (entry[0] !== ref && !(id && entry[0].slice(-64).includes(id))) {
        continue;
      }
      if (hit) throw new Error("Ambiguous Topic reference.");
      if (!id || id.length === 64) return entry[1];
      hit = entry[1];
    }
    if (batch.length < 512) break;
  }
  if (!hit) throw new Error("No matching Topic on this board.");
  return hit;
}

const rows = z.array(z.object({ 0: row, 1: z.record(z.string(), z.unknown()) }))
  .transform((items) =>
    items.map((item) => ({ address: item[0], value: item[1] }))
  );
// The compiler numbers the fields of detail alphabetically.
const page = z.object({ 0: rows, 1: rows, 2: rows, 3: z.int(), 4: rows })
  .transform((data) => ({
    links: data[0],
    mentions: data[1],
    replies: data[2],
    revision: data[3],
    threads: data[4],
  }));

/** A later board revision superseded an incomplete page. */
export class ConcurrentEdit extends Error {}

async function complete(
  session: Pick<Session, "read">,
  number: number,
  first: unknown,
) {
  const data = understand(page, first);
  const groups = [data.threads, data.replies, data.links, data.mentions];
  let current = data;
  for (
    let start = 128;
    [current.links, current.mentions, current.replies].some((batch) =>
      batch.length === 128
    );
    start += 128
  ) {
    current = understand(
      page,
      scalar(new Window(), await session.read("detail", { number, start })),
    );
    if (current.revision !== data.revision) {
      throw new ConcurrentEdit(
        "The discussion changed while paging. Read it again.",
      );
    }
    for (const item of current.replies) data.replies.push(item);
    for (const item of current.links) data.links.push(item);
    for (const item of current.mentions) data.mentions.push(item);
  }
  const [topic] = assemble(groups);
  if (!topic || Number(topic.number) !== number) {
    throw new Error("No matching Topic on this board.");
  }
  return topic;
}

/** Reads one discussion without opening any unrelated Topic bodies. */
export async function discussion(
  session: Pick<Session, "read">,
  ref: string,
) {
  const number = await numberOf(session, ref);
  const reply = await session.read("detail", { number, start: 0 });
  return complete(session, number, scalar(new Window(), reply));
}

/** Follows a selected discussion until another selection supersedes it. */
export async function* observe(
  session: Pick<Session, "read" | "follow">,
  number: number,
  signal?: AbortSignal,
) {
  const view = new Window();
  for await (
    const reply of session.follow("detail", { number, start: 0 }, signal)
  ) {
    try {
      yield await complete(session, number, scalar(view, reply));
    } catch (error) {
      // The new revision is already queued on this subscription.
      if (!(error instanceof ConcurrentEdit)) throw error;
    }
  }
}
