/**
 * Imports a public board into a fresh local space using the row server's
 * development signer. The snapshot supplies display names. The authenticated
 * importer owns the new audits and the server supplies their timestamps.
 */

import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, resolve } from "@std/path";

import {
  decodeExecutablePlan,
  parsePlanLock,
} from "../../../base/pattern-compiler/src/mod.ts";
import {
  type Bytes,
  decodeServerMessage,
  encodeMessage,
  FrameReader,
  FrameWriter,
} from "../src/protocol/mod.ts";
import { build } from "./build-browser.ts";

const root = fromFileUrl(new URL("../../../", import.meta.url));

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
  ) throw new Error("Choose a positive limit within the snapshot.");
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
  let skippedLinks = 0, skippedMentions = 0, skippedComments = 0;
  for (const topic of selected) {
    topic.title = topic.title.trim() || "Untitled #" + topic.numericId;
    const comments = topic.comments.filter((c) => c.body.trim() !== "");
    skippedComments += topic.comments.length - comments.length;
    topic.comments = comments;
    const links = topic.links.filter((link) => {
      link.url = link.url.trim();
      return /^https?:\/\/[^/\s]+[^\s]*$/i.test(link.url) &&
        URL.canParse(link.url);
    });
    skippedLinks += topic.links.length - links.length;
    topic.links = links;
    const mentions = [...new Set(topic.mentions)].filter((key) =>
      keys.has(key) && key !== topic.id
    );
    skippedMentions += topic.mentions.length - mentions.length;
    topic.mentions = mentions;
  }
  console.log({ skippedLinks, skippedMentions, skippedComments });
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

/** Submits ordered batches and uses only committed row IDs for later edges. */
async function seed(origin: string, dir: string, topics: SnapshotTopic[]) {
  const lock = parsePlanLock(
    await Deno.readTextFile(resolve(dir, "instance.lock")),
  );
  const relation = lock.relations.active["entry#Topics.topics"];
  const plan = decodeExecutablePlan(
    await Deno.readFile(resolve(dir, "topics.plan")),
  );
  const verbs = new Map(
    [...plan.interface.verbs.values()].map((v) => [v.name.current, v.handler]),
  );
  const metadata = await (await fetch(origin + "/api/bootstrap")).json();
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
      const handler = verbs.get(name);
      if (handler === undefined) throw new Error(`Missing verb ${name}`);
      const ids: Bytes[] = [];
      for (let i = 0; i < rows.length;) {
        let end = i;
        let units = 0;
        while (end < rows.length && end - i < (name === "file" ? 16 : 32)) {
          let size = 0;
          for (const field of rows[end]) {
            if (typeof field === "string") size += field.length;
            if (Array.isArray(field)) {
              for (const chunk of field) size += chunk.length;
            }
          }
          if (end > i && units + size > (name === "file" ? 40000 : 55000)) {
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
          instance: metadata.instances[0].instanceId,
          planHash: metadata.instances[0].planHash,
          space: metadata.spaceId,
          createdAtMs: Date.now(),
          arguments: argument(batch, relation),
          sessionValues: new Uint8Array(),
          dependencies: [],
        });
        const receipt = receive(socket);
        socket.send(message);
        const data = await receipt;
        if (typeof data === "string") {
          throw new Error("Expected a binary receipt");
        }
        const frame = decodeServerMessage(new Uint8Array(data));
        const outcome = frame.kind === "frame" ? frame.outcomes[0] : undefined;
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
    await submit("comment", comments);
    await submit("link", links);
    await submit("mention", mentions);
  } finally {
    socket.close();
  }
}

/** Installs the plan, imports through authenticated events and optionally exercises the live space. */
export async function importTopics(
  dir: string,
  topics: SnapshotTopic[],
  exercise?: (origin: string) => Promise<void>,
  compiler: "ts" | "rust" = "ts",
) {
  const database = resolve(dir, "space.sqlite");
  await Deno.mkdir(dir, { recursive: true });
  for await (const _entry of Deno.readDir(dir)) {
    throw new Error("Choose a fresh output directory.");
  }
  const [, ...args] = await build(
    resolve(root, "base/pattern-language/survey/topics/ui.tsx"),
    dir,
    "127.0.0.1:0",
    resolve(root, "runtime/row-client/demo/topics.json"),
    false,
    undefined,
    compiler,
  );
  const config = args.at(-1)!;
  const plan = resolve(dir, "topics.plan");
  await Deno.rename(resolve(dir, "instance.plan"), plan);
  const settings = JSON.parse(await Deno.readTextFile(config));
  await Deno.writeTextFile(
    config,
    JSON.stringify({ ...settings, database, plans: [plan] }, null, 2),
  );
  const core = resolve(root, "runtime/core");
  const status = await new Deno.Command("cargo", {
    cwd: core,
    args: ["build", "--locked", "--release", "-p", "commonfabric-core-server"],
  }).spawn().status;
  if (!status.success) throw new Error("Server build failed");
  const command = resolve(core, "target/release/commonfabric-row-server");
  const server = new Deno.Command(command, { args, stderr: "piped" }).spawn();
  const stream = server.stderr.pipeThrough(new TextDecoderStream());
  try {
    let log = "";
    for await (const chunk of stream.values({ preventCancel: true })) {
      log += chunk;
      if (/listening on 127\.0\.0\.1:\d+\n/.test(log)) break;
    }
    const address = log.match(/listening on (127\.0\.0\.1:\d+)/)?.[1];
    if (!address) throw new Error(log);
    const origin = "http://" + address;
    const drain = stream.pipeTo(
      new WritableStream({
        write(text) {
          console.error(text.trimEnd());
        },
      }),
    );
    try {
      const start = performance.now();
      await seed(origin, dir, topics);
      console.log({ importMs: performance.now() - start });
      await exercise?.(origin);
    } finally {
      server.kill("SIGTERM");
      await drain;
    }
  } finally {
    await server.status;
    const file = await Deno.stat(database).catch(() => undefined);
    if (file) console.log({ sqliteBytes: file.size });
  }
  if (!exercise) console.log([command, ...args].join(" "));
}

if (import.meta.main) {
  const { snapshot, out, limit, compiler } = parseArgs(Deno.args, {
    string: ["snapshot", "out", "limit", "compiler"],
    default: { compiler: "ts" },
  });
  if (compiler !== "rust" && compiler !== "ts") {
    throw new Error("Expected `--compiler=rust` or `--compiler=ts`.");
  }
  if (!snapshot || !out) {
    throw new Error("Expected --snapshot FILE --out DIR [--limit N]");
  }
  await importTopics(
    out,
    await readTopics(snapshot, limit === undefined ? undefined : Number(limit)),
    undefined,
    compiler,
  );
}
