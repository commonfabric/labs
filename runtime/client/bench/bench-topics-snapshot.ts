/** Replays a public board into a fresh instance of the Topics application. */

import { resolve } from "@std/path";

import { z } from "zod";

import { sha256 } from "@commonfabric/content-hash";
import { debugStr } from "@commonfabric/data-model";
import {
  decodeExecutablePlanForTestingOnly as decodeExecutablePlan,
  parsePlanLockForTestingOnly as parsePlanLock,
} from "@commonfabric/pattern-language/for-testing-only";

import {
  connectDirectory,
  openSession,
  type SessionSigners,
} from "../demo/session.ts";
import { receive } from "../integration/directory.ts";
import { signSocketInvocation } from "../src/host/transport.ts";
import {
  type Bytes,
  decodeServerMessage,
  FrameReader,
  FrameWriter,
} from "../src/protocol/mod.ts";

/** Both imports and benchmarks compile the same Topics entry point. */
export const topicsEntry = resolve(
  import.meta.dirname!,
  "../../../patterns/apps/topics/ui.tsx",
);

const person = z.object({
  name: z.string().nullish().transform((name) => name ?? ""),
});
const removedAt = z.union([z.string(), z.number()]).nullish();
const topicSchema = z.object({
  id: z.string(),
  numericId: z.int(),
  title: z.string(),
  body: z.string(),
  author: person,
  confidentiality: z.string(),
  comments: z.array(z.object({
    author: person,
    body: z.string(),
    removedAt,
    sentAt: z.number().optional(),
  })),
  links: z.array(z.object({
    url: z.string(),
    kind: z.string(),
    label: z.string(),
    addedBy: person,
    removedAt,
  })),
  mentions: z.array(z.string()),
});

/** Public fields of a board export needed by the four creation verbs. */
export type SnapshotTopic = z.infer<typeof topicSchema>;

/** Reads a public snapshot, rejecting invalid rows for reproducible benchmarks. */
export async function readTopics(
  path: string,
  limit?: number,
  invalid: "reject" | "skip" = "reject",
): Promise<SnapshotTopic[]> {
  return parseTopics(await Deno.readTextFile(path), limit, invalid);
}

/** Selects a contiguous prefix so the server assigns the original numbers. */
export function parseTopics(
  text: string,
  limit?: number,
  invalid: "reject" | "skip" = "reject",
): SnapshotTopic[] {
  const { topics } = z.object({ topics: z.array(topicSchema) }).parse(
    JSON.parse(text),
  );
  if (
    limit !== undefined &&
    (!Number.isSafeInteger(limit) || limit < 1 || limit > topics.length)
  ) {
    throw new Error("Choose a positive limit within the snapshot.");
  }
  const selected = topics.sort((a, b) => a.numericId - b.numericId).slice(
    0,
    limit,
  );
  for (const [i, topic] of selected.entries()) {
    if (
      topic.numericId !== i + 1 || topic.id !== "top/" + topic.numericId ||
      topic.confidentiality !== "public"
    ) {
      throw new Error(
        debugStr`Expected public topic $quote${"top/" + (i + 1)}`,
      );
    }
  }
  const keys = new Set(topics.map((t) => t.id));
  const selectedKeys = new Set(selected.map((t) => t.id));
  let skippedLinks = 0, skippedMentions = 0, skippedComments = 0;
  for (const topic of selected) {
    topic.title = topic.title.trim() || "Untitled #" + topic.numericId;
    const comments = topic.comments.filter((c) => c.body.trim() !== "");
    if (invalid === "reject" && comments.length !== topic.comments.length) {
      throw new Error(debugStr`Empty reply on $quote${topic.id}`);
    }
    skippedComments += topic.comments.length - comments.length;
    topic.comments = comments;
    const links = topic.links.filter((link) => {
      link.url = link.url.trim();
      return /^https?:\/\/[^/\s]+[^\s]*$/i.test(link.url) &&
        URL.canParse(link.url);
    });
    if (invalid === "reject" && links.length !== topic.links.length) {
      throw new Error(debugStr`Invalid web link on $quote${topic.id}`);
    }
    skippedLinks += topic.links.length - links.length;
    topic.links = links;
    const mentions = [...new Set(topic.mentions)].filter((key) =>
      keys.has(key) && key !== topic.id
    );
    if (invalid === "reject" && mentions.length !== topic.mentions.length) {
      throw new Error(debugStr`Invalid reference on $quote${topic.id}`);
    }
    // References to valid topics outside the prefix have no minted target.
    const selectedMentions = mentions.filter((key) => selectedKeys.has(key));
    skippedMentions += topic.mentions.length - selectedMentions.length;
    topic.mentions = selectedMentions;
  }
  if (invalid === "skip") {
    console.log({ skippedLinks, skippedMentions, skippedComments });
  }
  return selected;
}

/** Splits prose into the 32,768-unit continuation fields used by Topics. */
function parts(text: string) {
  const chunks: string[] = [];
  for (let i = 0; i < text.length;) {
    let end = Math.min(text.length, i + 32768);
    // Each field is encoded and rendered independently.
    if (text.codePointAt(end - 1)! > 0xffff) end--;
    chunks.push(text.slice(i, end));
    i = end;
  }
  return chunks;
}

type Field = string | boolean | string[] | Bytes;
type Verb = "file" | "comment" | "link" | "mention";

/** Encodes the ABI record argument with one array of records in field order. */
function argument(rows: Field[][], relation: number) {
  const writer = new FrameWriter();
  writer.u32(1);
  writer.u32(0);
  writer.u8(8);
  writer.list(rows, (row) => {
    writer.u8(9);
    writer.u32(row.length);
    row.forEach((value, index) => {
      writer.u32(index);
      if (typeof value === "string") {
        writer.u8(4);
        writer.text(value);
      } else if (typeof value === "boolean") {
        writer.u8(1);
        writer.bool(value);
      } else if (Array.isArray(value)) {
        writer.u8(8);
        writer.list(value, (part) => {
          writer.u8(4);
          writer.text(part);
        });
      } else {
        writer.u8(10);
        writer.u32(relation);
        writer.bytes(value);
      }
    });
  });
  return new FrameReader(writer.finish()).rest();
}

/** Honors server backpressure while preserving the original event identity. */
async function sendBatch(
  socket: WebSocket,
  message: Bytes,
  clientEventId: string,
) {
  for (let attempt = 0;; attempt++) {
    const receipt = receive(socket);
    socket.send(message);
    const frame = decodeServerMessage(await receipt);
    const outcome = frame.kind === "frame" ? frame.outcomes[0] : undefined;
    if (
      outcome?.clientEventId !== clientEventId || outcome.kind !== "busy" ||
      attempt === 5
    ) return outcome;
    await new Promise((resolve) => setTimeout(resolve, outcome.retryAfterMs));
  }
}

/** Submits ordered batches and uses only committed row IDs for later edges. */
export async function seed(
  origin: string,
  dir: string,
  topics: SnapshotTopic[],
  signers: SessionSigners,
): Promise<string[]> {
  const lock = parsePlanLock(
    await Deno.readTextFile(resolve(dir, "instance.lock")),
  );
  const bytes = await Deno.readFile(resolve(dir, "instance.plan"));
  const plan = decodeExecutablePlan(bytes);
  const planHash = sha256(bytes).toHex();
  const relation = lock.relations.active["entry#Topics.topics"];
  const root = lock.views.active["entry#Topics.[UI]"];
  if (relation === undefined || root === undefined) {
    throw new Error("Expected the native Topics lock.");
  }
  // Demand the view on the empty space so both search indexes are maintained
  // incrementally. A cold rebuild after a full import can exceed the WAL budget.
  const initial = await openSession(origin, 0, {
    hash: planHash,
    rootViewId: root,
  }, signers);
  initial.socket.close();
  // A separate socket receives receipts without UI subscription deltas.
  const { socket, metadata } = await connectDirectory(origin, 0, signers);
  try {
    const instance = metadata.instances.find((item: { planHash: string }) =>
      item.planHash === planHash
    );
    if (instance?.rootViewId !== root) {
      throw new Error("Expected the native Topics root view.");
    }
    return await replayTopics(topics, async (name, batch, offset) => {
      const verb = lock.exports.active["verb:entry#Topics." + name];
      if (!plan.interface.verbs.has(verb)) {
        throw new Error(debugStr`Missing verb $quote${name}`);
      }
      const clientEventId = crypto.getRandomValues(new Uint8Array(32))
        .toHex();
      const message = await signSocketInvocation(socket, {
        kind: "event",
        clientEventId,
        handler: verb,
        instance: instance.instanceId,
        planHash,
        space: metadata.spaceId,
        createdAtMs: Date.now(),
        arguments: argument(batch, relation),
        sessionValues: new Uint8Array(),
        dependencies: [],
      });
      const outcome = await sendBatch(socket, message, clientEventId);
      if (
        outcome?.clientEventId !== clientEventId ||
        outcome.kind !== "committed"
      ) {
        throw new Error(
          debugStr`Failed $quote${name} batch at ${offset} with $quote,long${outcome}`,
        );
      }
      if (outcome.minted.length !== batch.length) {
        throw new Error(
          debugStr`Expected ${batch.length} minted rows, received ${outcome.minted.length}`,
        );
      }
      return outcome.minted.map((entry, j) => {
        if (entry.ordinal !== BigInt(j)) {
          throw new Error("Unexpected allocation order");
        }
        return entry.id;
      });
    });
  } finally {
    socket.close();
  }
}

/** Files topics before their edges and returns committed IDs in filing order. */
export async function replayTopics(
  topics: SnapshotTopic[],
  commit: (name: Verb, batch: Field[][], offset: number) => Promise<string[]>,
): Promise<string[]> {
  /**
   * Keeps each signed event within the execution and storage budgets. Rows
   * with different `times` go in separate events.
   */
  async function submit(name: Verb, rows: Field[][], times?: number[]) {
    const ids: string[] = [];
    for (let i = 0; i < rows.length;) {
      // The mention handler scans existing edges to prevent duplicates.
      // Leave headroom for lookups under the event instruction limit.
      const limit = name === "mention"
        ? Math.max(1, Math.min(4, Math.floor(9400 / (i + 24))))
        : { file: 48, comment: 32, link: 24 }[name];
      let end = i, units = 0;
      while (
        end < rows.length && end - i < limit && times?.[end] === times?.[i]
      ) {
        let size = 0;
        for (const field of rows[end]) {
          if (typeof field === "string") size += field.length;
          if (Array.isArray(field)) {
            for (const chunk of field) size += chunk.length;
          }
        }
        if (end > i && units + size > (name === "file" ? 110000 : 94000)) {
          break;
        }
        units += size;
        end++;
      }
      for (const id of await commit(name, rows.slice(i, end), i)) ids.push(id);
      i = end;
    }
    console.log(name, ids.length);
    return ids;
  }

  const author = (person: { name: string }) =>
    person.name.trim() || "Anonymous";
  const minted = await submit(
    "file",
    topics.map((t) => {
      const [body = "", ...continuation] = parts(t.body);
      return [author(t.author), body, continuation, t.title];
    }),
  );
  const ids = minted.map((id) => Uint8Array.fromHex(id));
  const byId = new Map(topics.map((t, i) => [t.id, ids[i]]));
  const comments: { sentAt: number; row: Field[] }[] = [];
  const links: Field[][] = [];
  const mentions: Field[][] = [];
  for (const [i, t] of topics.entries()) {
    for (const c of t.comments) {
      const [text, ...continuation] = parts(c.body.trim());
      comments.push({
        sentAt: c.sentAt ?? 0,
        row: [author(c.author), continuation, !!c.removedAt, text, ids[i]],
      });
    }
    for (const l of t.links) {
      links.push([
        author(l.addedBy),
        l.label,
        l.kind,
        !!l.removedAt,
        ids[i],
        l.url,
      ]);
    }
    for (const key of t.mentions) {
      const target = byId.get(key);
      if (!target) {
        throw new Error(debugStr`Unknown mention target on $quote${t.id}`);
      }
      mentions.push([ids[i], target]);
    }
  }
  await submit("link", links);
  await submit("mention", mentions);
  // Replies interleave across discussions in the order they were sent. The
  // server gives all replies of one event the same activity time.
  comments.sort((a, b) => a.sentAt - b.sentAt);
  await submit(
    "comment",
    comments.map(({ row }) => row),
    comments.map(({ sentAt }) => sentAt),
  );
  return minted;
}
