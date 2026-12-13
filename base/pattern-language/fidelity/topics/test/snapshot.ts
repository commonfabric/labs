/**
 * Replays a public snapshot through the native fidelity plan's development
 * verbs. The survey importer builds a different entry.
 */

import { decodeExecutablePlan } from "../../../../pattern-compiler/src/mod.ts";
import {
  type Bytes,
  decodeServerMessage,
  encodeMessage,
  FrameReader,
  FrameWriter,
} from "@commonfabric/row-client/protocol";

/** Public fields of a board export needed by the four creation verbs. */
interface SnapshotTopic {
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
async function readTopics(
  path: string,
  limit: number,
): Promise<SnapshotTopic[]> {
  const { topics }: { topics: SnapshotTopic[] } = JSON.parse(
    await Deno.readTextFile(path),
  );
  if (topics.length < limit) {
    throw new Error("Expected at least " + limit + " topics.");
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
  const keys = new Set(selected.map((t) => t.id));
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
  }
  return selected;
}

/** Splits prose into bounded UTF-16 fields for the event codec. */
function parts(text: string) {
  const chunks: string[] = [];
  for (let i = 0; i < text.length; i += 32768) {
    chunks.push(text.slice(i, i + 32768));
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

/** Waits for one challenge or receipt on the unsubscribed import socket. */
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
async function seed(origin: string, dir: string, topics: SnapshotTopic[]) {
  const lock = JSON.parse(await Deno.readTextFile(dir + "/instance.lock"));
  const plan = decodeExecutablePlan(
    await Deno.readFile(dir + "/instance.plan"),
  );
  const manifest = JSON.parse(await Deno.readTextFile(dir + "/manifest.json"));
  const relation = lock.relations.active["entry#Topics.topics"];
  const metadata = await (await fetch(origin + "/api/bootstrap")).json();
  const instance = metadata.instances.find((item: { planHash: string }) =>
    item.planHash === manifest.root
  );
  if (
    !instance || instance.rootViewId !== lock.views.active["entry#Topics.[UI]"]
  ) {
    throw new Error("Expected the native Topics root view.");
  }
  const headers = { Origin: origin };
  // The workspace DOM library omits Deno's handshake options.
  const LocalSocket = WebSocket as typeof WebSocket & {
    new (
      url: string,
      options: { headers: HeadersInit; protocols: string[] },
    ): WebSocket;
  };
  const socket = new LocalSocket(origin.replace("http:", "ws:") + "/ws", {
    headers,
    protocols: ["cf-row-v1"],
  });
  socket.binaryType = "arraybuffer";
  try {
    const challenge = await receive(socket);
    if (typeof challenge !== "string") throw new Error("Missing challenge");
    const proof = await fetch(origin + "/auth/dev/0", {
      method: "POST",
      headers: { ...headers, "Content-Type": "application/json" },
      body: challenge,
    });
    if (!proof.ok) throw new Error("Development signer refused the challenge");
    socket.send((await proof.json()).proof);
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
        const clientEventId = crypto.randomUUID().replaceAll("-", "");
        const message = encodeMessage({
          kind: "event",
          clientEventId,
          handler,
          instance: instance.instanceId,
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
          throw new Error(`${name} batch at ${i}: ${JSON.stringify(outcome)}`);
        }
        const allocations = new FrameReader(outcome.allocations, "payload");
        const count = allocations.u32();
        if (count !== batch.length) {
          throw new Error(
            `Expected ${batch.length} allocations, received ${count}`,
          );
        }
        for (let j = 0; j < count; j++) {
          allocations.bytes(32);
          if (allocations.u64() !== BigInt(j)) {
            throw new Error("Unexpected allocation order");
          }
          ids.push(allocations.bytes(32));
        }
        allocations.end();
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

const [origin, dir, path] = Deno.args;
if (!/^http:\/\/127\.0\.0\.1:\d+$/.test(origin) || !dir || !path) {
  throw new Error(
    "Expected loopback origin, build directory and public snapshot.",
  );
}
const topics = await readTopics(path, 4222);
await seed(origin, dir, topics);
