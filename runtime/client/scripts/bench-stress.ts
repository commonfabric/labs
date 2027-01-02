/** Seeds signed poll and room sessions and times concurrent durable receipts. */

import { receive } from "../integration/directory.ts";
import { browserSupport } from "../src/boot/manifest.ts";
import { RowDriver } from "../src/driver/mod.ts";
import {
  authenticateSocket,
  sessionSocket,
  signSocketInvocation,
} from "../src/host/transport.ts";
import {
  type Bytes,
  decodeServerMessage,
  encodeMessage,
  type EventMessage,
  FrameReader,
  FrameWriter,
  type ResultValue,
  spaceArguments,
} from "../src/protocol/mod.ts";
import { reviewSend } from "./bench-chat.ts";
import type { Demo } from "./bench-fixtures.ts";
import type { Sample, Samples } from "./bench-stats.ts";

/** A benchmark case has its own parked space and an unambiguous history key. */
export type Scenario =
  | { kind: "core" }
  | { kind: "burst"; users: number; rounds: number }
  | { kind: "readScale"; votes: number }
  | { kind: "scale"; size: number };

const text = (value: string): ResultValue => ({ kind: "text", value });
const args = (...values: ResultValue[]) =>
  spaceArguments(new Map(values.map((v, i) => [i, v])));
const detail = (value: string) =>
  args({ kind: "record", fields: new Map([[0, text(value)]]) });
/** The handler takes a color enum followed by a typed option row reference. */
export function vote(relation: number, option: string, color: number) {
  const writer = new FrameWriter();
  writer.u32(2);
  writer.u32(0);
  writer.u8(7);
  writer.u32(color);
  writer.u32(1);
  writer.u8(10);
  writer.u32(relation);
  writer.bytes(Uint8Array.fromHex(option));
  return new FrameReader(writer.finish()).rest();
}

/** Counts today's votes by option in the ranking's display order. */
export function tally(options: number, votes: number, extra = false) {
  return Array.from({ length: options }, (_, i) => {
    const green = Math.floor(votes / options) + Number(i < votes % options) +
      Number(extra && !i);
    return "Place " + (i + 1) + ": " + green + " green, 0 yellow, 0 red";
  });
}

type Space = Pick<
  Demo,
  "space" | "signers" | "handlers" | "root" | "optionRelation" | "chat"
>;

/** Opens the page before starting the concurrent sends. */
async function writer(
  demo: Space,
  url: string,
  user: number,
  resources: AsyncDisposableStack,
  sends = 0,
) {
  const { identity, keys } = demo.signers;
  const label = (demo.optionRelation ? "Voter " : "Member ") + (user + 1);
  const socket = await sessionSocket(url, identity);
  resources.defer(() => socket.close());
  await authenticateSocket(socket, {
    identity,
    key: keys[user],
    core: browserSupport,
  });
  const actions: Awaited<ReturnType<typeof reviewSend>>[] = [];
  const response = receive(socket);
  socket.send(encodeMessage({
    kind: "subscribe",
    requestId: 1,
    subId: 1,
    space: demo.space,
    instance: demo.root.instanceId,
    view: demo.root.rootViewId,
    parameters: new Uint8Array(),
    window: { cursor: new Uint8Array(), count: 50 },
    heldPlanHashes: [],
    includeChanges: false,
    // A voter only needs the options that it names. Changes of other voters
    // would count towards the size of its receipts.
    once: !sends,
  }));
  const first = decodeServerMessage(await response);
  if (first.kind !== "first") throw new Error("Expected the page of a writer");
  for (let i = 0; i < sends; i++) {
    actions.push(reviewSend(demo, user, first));
  }
  const pending = new Map<
    string,
    {
      start: number;
      size: number;
      disarm: () => void;
      resolve: (value: { sample: Sample; ids: string[] }) => void;
      reject: (error: Error) => void;
    }
  >();
  let failure: Error | undefined;
  const fail = (error: Error) => {
    failure ??= error;
    for (const item of pending.values()) {
      item.disarm();
      item.reject(failure);
    }
    pending.clear();
  };
  socket.onerror = () => fail(new Error("Writer socket failed"));
  socket.onclose = () => fail(new Error("Missing durable receipt"));
  socket.onmessage = ({ data }) => {
    const now = performance.now();
    try {
      const frame = decodeServerMessage(new Uint8Array(data));
      if (frame.kind !== "frame") {
        throw new Error("Unexpected writer response " + frame.kind);
      }
      for (const outcome of frame.outcomes) {
        const item = pending.get(outcome.clientEventId);
        if (!item || outcome.kind !== "committed") {
          throw new Error(
            label + " failed " + Deno.inspect(outcome),
          );
        }
        item.disarm();
        pending.delete(outcome.clientEventId);
        item.resolve({
          sample: {
            ms: now - item.start,
            sentBytes: item.size,
            payloadBytes: item.size + data.byteLength / frame.outcomes.length,
          },
          ids: outcome.minted.map((m) => m.id),
        });
      }
    } catch (error) {
      fail(error instanceof Error ? error : new Error(String(error)));
    }
  };
  return async (handler: string, values?: Bytes) => {
    let event: EventMessage;
    if (values === undefined) {
      const send = actions.shift();
      if (!send) throw new Error("Missing review for room send");
      event = send(handler);
    } else {
      event = {
        kind: "event",
        handler: demo.handlers[handler],
        arguments: values,
        space: demo.space,
        instance: demo.root.instanceId,
        planHash: demo.root.planHash,
        createdAtMs: Date.now(),
        clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
        sessionValues: new Uint8Array(),
        dependencies: [],
      };
    }
    if (!Number.isInteger(event.handler)) {
      throw new Error("Missing handler " + handler);
    }
    const bytes = await signSocketInvocation(socket, event);
    return new Promise<{ sample: Sample; ids: string[] }>((resolve, reject) => {
      if (failure || socket.readyState !== WebSocket.OPEN) {
        reject(failure ?? new Error("Writer socket closed"));
        return;
      }
      const deadline = AbortSignal.timeout(120000);
      const timeout = () => fail(new Error("Missing receipt for " + handler));
      deadline.addEventListener("abort", timeout);
      pending.set(event.clientEventId, {
        disarm: () => deadline.removeEventListener("abort", timeout),
        start: performance.now(),
        size: bytes.length,
        resolve,
        reject,
      });
      socket.send(bytes);
    });
  };
}

/** Creates ballot options once and retains their server-minted row identities. */
export async function seedPoll(
  demo: Space,
  url: string,
  users: number,
  options: number,
  votes: number,
) {
  await using resources = new AsyncDisposableStack();
  const host = await writer(demo, url, 0, resources);
  await host("entry#join", args(text("Voter 1")));
  const ids: string[] = [];
  for (let i = 1; i <= options; i++) {
    const result = await host("entry#addOption", detail("Place " + i));
    if (result.ids.length !== 1) throw new Error("Missing option ID");
    ids.push(result.ids[0]);
  }
  const voter = async (index: number) => {
    await using sessions = new AsyncDisposableStack();
    const cast = index === 0 ? host : await writer(demo, url, index, sessions);
    if (index) await cast("entry#join", args(text("Voter " + (index + 1))));
    // The final voter is reserved for the measured vote on a read-scale board.
    for (let i = 0; i < options && index * options + i < votes; i++) {
      await cast("entry#cast", vote(demo.optionRelation, ids[i], 0));
    }
  };
  for (let start = 0; start < users; start += 5) {
    await Promise.all(
      Array.from(
        { length: Math.min(users - start, 5) },
        (_, i) => voter(start + i),
      ),
    );
  }
  return ids;
}

/** Verifies the number of distinct vote occurrences on a separate read. */
export async function checkVotes(
  demo: Space,
  url: string,
  view: number,
  count: number,
) {
  const driver = await RowDriver.connectDirectory(
    url,
    demo.signers.keys[0],
    demo.signers.identity,
    demo.space,
  );
  try {
    const result = await driver.read(view, {
      instance: demo.root.instanceId,
      window: { count: count + 1, cursor: new Uint8Array() },
    });
    const update = result.edits.find((e) => e.kind === "update");
    const votes = update?.fields.values().next().value?.value;
    if (
      votes?.kind !== "array" || votes.items.length !== count ||
      result.hasMore ||
      new Set(votes.items.map((item) => {
          if (item?.kind !== "ref") throw new Error("Missing vote reference");
          return item.value;
        })).size !== count
    ) throw new Error("Unexpected vote count, expected " + count);
  } finally {
    await driver.close();
  }
}

/** Measures concurrent writes after each room member has sent a first message. */
export async function burst(
  demo: Demo,
  url: string,
  observe?: (expected: string[]) => Promise<() => Promise<Sample>>,
) {
  if (demo.scenario.kind !== "burst") throw new Error("Expected a burst");
  const { users, rounds } = demo.scenario;
  const poll = demo.name === "poll";
  await using resources = new AsyncDisposableStack();
  const sessions: Awaited<ReturnType<typeof writer>>[] = [];
  for (let i = 0; i < users; i++) {
    sessions.push(await writer(demo, url, i, resources, poll ? 0 : rounds + 1));
  }
  const samples: Samples = {};
  if (!poll) {
    await Promise.all(sessions.map((submit, i) => submit("Joined " + i)));
  }
  const messages = Array.from(
    { length: users * rounds },
    (_, i) => "Burst message [" + i + "]",
  );
  const expected = poll ? tally(rounds, users * rounds) : messages;
  const painted = await observe?.(expected);
  const start = performance.now();
  const epoch = performance.timeOrigin + start;
  const results = await Promise.all(messages.map((message, i) => {
    const user = i % users;
    const option = (user + Math.floor(i / users)) % rounds;
    return poll
      ? sessions[user](
        "entry#cast",
        vote(demo.optionRelation, demo.options[option], 0),
      )
      : sessions[user](message);
  }));
  const elapsed = performance.now() - start;
  const commits = results.map((r) => r.sample);
  const prefix = demo.key + ".";
  samples[prefix + "settle"] = {
    ms: elapsed,
    sentBytes: commits.reduce((n, v) => n + v.sentBytes, 0),
    payloadBytes: commits.reduce((n, v) => n + v.payloadBytes, 0),
  };
  samples[prefix + "commit"] = commits;
  if (painted) {
    const peer = await painted();
    samples[prefix + "peer"] = { ...peer, ms: peer.ms - epoch };
  }
  if (poll) await checkVotes(demo, url, demo.voteView, users * rounds);
  return samples;
}
