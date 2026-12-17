/**
 * Replays a public snapshot into a fresh native Topics browser build.
 * Run with `BUILD_DIR SNAPSHOT [LIMIT]` to provision its signed directory.
 */

import { resolve } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import {
  decodeExecutablePlan,
  parsePlanLock,
} from "@commonfabric/pattern-compiler";
import {
  type Bytes,
  decodeServerMessage,
  FrameReader,
  FrameWriter,
} from "@commonfabric/row-client/protocol";

import { provision } from "../../../../runtime/row-client/demo/serve.ts";
import {
  connectDirectory,
  openSession,
  type SessionSigners,
} from "../../../../runtime/row-client/demo/session.ts";
import { signSocketInvocation } from "../../../../runtime/row-client/src/host/transport.ts";

/** Public fields of a board export needed by the four creation verbs. */
export interface SnapshotTopic {
  id: string;
  numericId: number;
  title: string;
  body: string;
  author: { name: string };
  confidentiality: string;
  comments: { author: { name: string }; body: string; removedAt?: string }[];
  links: {
    url: string;
    kind: string;
    label: string;
    addedBy: { name: string };
    removedAt?: string;
  }[];
  mentions: string[];
}

/** Reads a contiguous filing prefix so generated topic numbers remain stable. */
export async function readTopics(
  path: string,
  limit?: number,
): Promise<SnapshotTopic[]> {
  const { topics }: { topics: SnapshotTopic[] } = JSON.parse(
    await Deno.readTextFile(path),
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
    ) throw new Error(`Expected public topic top/${i + 1}`);
  }
  const keys = new Set(topics.map((t) => t.id));
  const selectedKeys = new Set(selected.map((t) => t.id));
  for (const topic of selected) {
    topic.title = topic.title.trim() || "Untitled #" + topic.numericId;
    if (topic.comments.some((c) => !c.body.trim())) {
      throw new Error("Empty reply on " + topic.id);
    }
    for (const link of topic.links) {
      link.url = link.url.trim();
      if (!/^https?:\/\//i.test(link.url) || !URL.canParse(link.url)) {
        throw new Error("Invalid web link on " + topic.id);
      }
    }
    if (
      new Set(topic.mentions).size !== topic.mentions.length ||
      topic.mentions.some((key) => !keys.has(key) || key === topic.id)
    ) {
      throw new Error("Invalid reference on " + topic.id);
    }
    // A prefix can only link rows minted in that prefix.
    if (selected.length < topics.length) {
      topic.mentions = topic.mentions.filter((key) => selectedKeys.has(key));
    }
  }
  return selected;
}

/** Splits prose into bounded UTF-16 fields for the event codec. */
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
type Verb = "file" | "comment" | "link" | "connect";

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

/** Waits for one receipt on the unsubscribed import socket. */
function receive(socket: WebSocket) {
  return new Promise<string | ArrayBuffer>((resolve, reject) => {
    const controller = new AbortController();
    const options = { signal: controller.signal };
    socket.addEventListener("message", (event) => {
      controller.abort();
      resolve(event.data);
    }, options);
    const fail = () => {
      controller.abort();
      reject(new Error("Import connection failed"));
    };
    socket.addEventListener("close", fail, options);
    socket.addEventListener("error", fail, options);
  });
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
    const data = await receipt;
    if (typeof data === "string") throw new Error("Expected a binary receipt");
    const frame = decodeServerMessage(new Uint8Array(data));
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
) {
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
  // The directory transport renews the lease and consumes control frames
  // independently of the batch receipts on this socket.
  const { socket, metadata } = await connectDirectory(origin, 0, signers);
  try {
    const instance = metadata.instances.find((item: { planHash: string }) =>
      item.planHash === planHash
    );
    if (instance?.rootViewId !== root) {
      throw new Error("Expected the native Topics root view.");
    }
    const submit = async (name: Verb, rows: Field[][]) => {
      const verb = lock.exports.active["verb:entry#Topics." + name];
      const handler = plan.interface.verbs.get(verb)?.handler;
      if (handler === undefined) throw new Error(`Missing verb ${name}`);
      // Keep URL validation, duplicate checks, and WAL frame counts bounded.
      const limit = name === "file" ? 16 : name === "comment" ? 8 : 4;
      const ids: Bytes[] = [];
      for (let i = 0; i < rows.length;) {
        let end = i;
        let units = 0;
        while (end < rows.length && end - i < limit) {
          let size = 0;
          for (const field of rows[end]) {
            if (typeof field === "string") size += field.length;
            if (Array.isArray(field)) {
              for (const chunk of field) size += chunk.length;
            }
          }
          if (end > i && units + size > (name === "file" ? 32000 : 24000)) {
            break;
          }
          units += size;
          end++;
        }
        const batch = rows.slice(i, end);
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
          throw new Error(`${name} batch at ${i}: ${Deno.inspect(outcome)}`);
        }
        if (outcome.minted.length !== batch.length) {
          throw new Error(
            `Expected ${batch.length} minted rows, received ${outcome.minted.length}`,
          );
        }
        outcome.minted.forEach((entry, j) => {
          if (entry.ordinal !== BigInt(j)) {
            throw new Error("Unexpected allocation order");
          }
          ids.push(Uint8Array.fromHex(entry.id));
        });
        i = end;
      }
      console.log(name, ids.length);
      return ids;
    };
    const author = (person: { name: string }) =>
      person.name?.trim() || "Anonymous";
    const ids = await submit(
      "file",
      topics.map((t) => {
        const [body = "", ...continuation] = parts(t.body);
        return [author(t.author), body, continuation, t.title];
      }),
    );
    const byId = new Map(topics.map((t, i) => [t.id, ids[i]]));
    const comments: Field[][] = [],
      links: Field[][] = [],
      mentions: Field[][] = [];
    for (const [i, t] of topics.entries()) {
      for (const c of t.comments) {
        const [text, ...continuation] = parts(c.body.trim());
        comments.push([
          author(c.author),
          continuation,
          !!c.removedAt,
          text,
          ids[i],
        ]);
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
        mentions.push([ids[i], byId.get(key)!]);
      }
    }
    await submit("link", links);
    await submit("connect", mentions);
    await submit("comment", comments);
  } finally {
    socket.close();
  }
}

if (import.meta.main) {
  const [directory, path, limit] = Deno.args;
  if (!directory || !path || Deno.args.length > 3) {
    throw new Error("Expected `BUILD_DIR SNAPSHOT [LIMIT]`.");
  }
  const dir = resolve(directory);
  for await (const entry of Deno.readDir(dir)) {
    if (entry.name === "demo-spaces.json") {
      throw new Error("Choose a fresh Topics build directory.");
    }
  }
  const topics = await readTopics(
    path,
    limit === undefined ? undefined : Number(limit),
  );
  await using resources = new AsyncDisposableStack();
  const { child, ids, signers } = await provision(resources, [{ dir }], dir);
  await seed(child.native + "/spaces/" + ids[0], dir, topics, signers);
}
