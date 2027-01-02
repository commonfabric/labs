/** Times native subscriptions and committed events on an authenticated socket. */

import { receive } from "../integration/directory.ts";
import { browserSupport } from "../src/boot/manifest.ts";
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
  type ResultValue,
  spaceArguments,
  type SubscribeMessage,
} from "../src/protocol/mod.ts";
import { projectionEdits } from "../src/protocol/rows.ts";
import { reviewSend } from "./bench-chat.ts";
import { mentionTarget, switches } from "./bench-discussion.ts";
import type { Demo } from "./bench-fixtures.ts";
import type { Samples } from "./bench-stats.ts";
import { burst, checkVotes } from "./bench-stress.ts";
import { checkTopic, citeTopic, topicRows } from "./bench-topics.ts";

const text = (value: string): ResultValue => ({ kind: "text", value });
const detail = (value: string): ResultValue => ({
  kind: "record",
  fields: new Map([[0, text(value)]]),
});

/** Times the reply to the sole outstanding request, excluding follow traffic. */
export async function wireReply(next: () => Promise<Bytes>) {
  for (;;) {
    const reply = await next();
    const end = performance.now();
    const result = decodeServerMessage(reply);
    // Closing a peer can publish a delta before this socket's receipt.
    if (result.kind === "frame" && !result.outcomes.length) continue;
    return { reply, end, result };
  }
}

/** Reads the root twice, then submits the pattern's own handler with its compiled field order. */
export async function wire(
  demo: Demo,
  url: string,
  index: number,
) {
  const { signers, space, handlers, root, name } = demo;
  if (demo.scenario.kind === "burst") return await burst(demo, url);
  const socket = await sessionSocket(url, signers.identity);
  const samples: Samples = {};
  try {
    await authenticateSocket(socket, {
      identity: signers.identity,
      key: signers.keys[0],
      core: browserSupport,
    });
    const sub: SubscribeMessage = {
      kind: "subscribe",
      space,
      instance: root.instanceId,
      view: root.rootViewId,
      subId: 1,
      requestId: 1,
      parameters: new Uint8Array(),
      heldPlanHashes: [],
      window: { cursor: new Uint8Array(), count: 50 },
      includeChanges: false,
    };
    const exchange = async (
      key: string,
      request: SubscribeMessage | EventMessage,
      connection = socket,
    ) => {
      const bytes = request.kind === "event"
        ? await signSocketInvocation(connection, request)
        : encodeMessage(request);
      const response = wireReply(() => receive(connection));
      const start = performance.now();
      connection.send(bytes);
      const { reply, end, result } = await response;
      const ms = end - start;
      if (request.kind === "subscribe") {
        if (
          result.kind !== "first" || result.subId !== request.subId ||
          !result.rows.length
        ) throw new Error("Missing first view " + name + " " + result.kind);
      } else {
        const outcome = result.kind === "frame" && result.outcomes.length === 1
          ? result.outcomes.find((o) =>
            o.clientEventId === request.clientEventId
          )
          : undefined;
        if (outcome?.kind !== "committed") {
          throw new Error(
            "Failed " + name + " " + key + " " +
              Deno.inspect(outcome ?? result),
          );
        }
        if (
          key && result.kind === "frame" &&
          !result.deltas.some((delta) => delta.delta.length)
        ) throw new Error("Missing delta for " + name + "." + key);
      }
      if (key) {
        samples[demo.key + "." + key] = {
          ms,
          sentBytes: bytes.length,
          payloadBytes: bytes.length + reply.length,
        };
      }
      return result;
    };
    const first = await exchange("wake", sub);
    await exchange("read", {
      ...sub,
      subId: 2,
      requestId: 2,
      heldPlanHashes: [root.planHash],
    });
    socket.send(encodeMessage({ kind: "unsubscribe", subId: 2 }));
    const submit = (
      key: string,
      handler: string,
      args: Bytes,
      connection = socket,
    ) => {
      if (!Object.hasOwn(handlers, handler)) {
        throw new Error("Missing handler " + handler);
      }
      return exchange(key, {
        kind: "event",
        clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
        handler: handlers[handler],
        instance: root.instanceId,
        planHash: root.planHash,
        space,
        createdAtMs: Date.now(),
        arguments: args,
        sessionValues: new Uint8Array(),
        dependencies: [],
      }, connection);
    };
    const event = (key: string, handler: string, ...args: ResultValue[]) =>
      submit(
        key,
        handler,
        spaceArguments(new Map(args.map((value, i) => [i, value]))),
      );
    const title = "Wire " + index;
    switch (name) {
      case "home":
        await event(
          "commit",
          "model.ts#renameSpace",
          text("garden"),
          text(title),
        );
        break;
      case "chat": {
        if (first?.kind !== "first") throw new Error("Expected room baseline");
        const send = reviewSend(demo, 0, first);
        await exchange("commit", send(title));
        break;
      }
      case "poll":
        if (demo.scenario.kind === "readScale") {
          await checkVotes(demo, url, demo.voteView, demo.scenario.votes);
          break;
        }
        await event("", "entry#join", text("Voter 1"));
        await event("commit", "entry#addOption", detail(title));
        break;
      case "note":
        await event("commit", "entry#appendLine", text(title));
        break;
      case "topics": {
        const number = (value: number): ResultValue => ({
          kind: "number",
          value,
        });
        const list = (index: number) =>
          demo.topicViews["entry#Topics.[UI]/list/" + index];
        if (first.kind !== "first") throw new Error("Missing Topics baseline");
        const activity = projectionEdits(first.rows, false, "review").find((
          window,
        ) => window.view === list(0) && window.template === 1);
        const numbers = activity?.edits.flatMap((edit) =>
          edit.kind === "place" ? [demo.topicIds.indexOf(edit.id) + 1] : []
        );
        const [source, other] = switches(demo.topics, numbers ?? []);
        const from = source.numericId;
        const to = mentionTarget(demo.topics, source).target.numericId;
        const select = async (topic: number, connection = socket, key = "") => {
          const frame = await submit(
            key,
            "board.ts#selectTopic",
            spaceArguments(new Map([[0, number(topic)]])),
            connection,
          );
          if (frame?.kind !== "frame") {
            throw new Error("Missing topic selection");
          }
          return frame;
        };
        const write = async (key: string, handler: string, values: Bytes) => {
          const frame = await submit(key, "board.ts#" + handler, values);
          const outcome = frame.kind === "frame" && frame.outcomes[0];
          if (
            frame.kind !== "frame" || !outcome ||
            outcome.kind !== "committed" || outcome.minted.length !== 1
          ) {
            throw new Error("Expected one new Topics row for " + key);
          }
          return { frame, id: outcome.minted[0].id };
        };

        const verifySelection = async (key: string, topic: number) => {
          const frame = await select(topic, socket, key);
          checkTopic(frame, list(2), demo.topicIds[topic - 1], {
            0: topic,
            1: demo.topics[topic - 1].title,
          });
        };
        await verifySelection("switchCold", from);
        await verifySelection("switchNext", other.numericId);
        await verifySelection("switchWarm", from);
        const edge = await write(
          "reference",
          "citeTopic",
          citeTopic(from, demo.topicRelation, demo.topicIds[to - 1]),
        );

        checkTopic(edge.frame, list(5), edge.id, { 1: to });
        checkTopic(await select(to), list(6), edge.id, { 0: from });
        const peer = await sessionSocket(url, signers.identity);
        try {
          await authenticateSocket(peer, {
            identity: signers.identity,
            key: signers.keys[1],
            core: browserSupport,
          });
          await exchange("", sub, peer);
          checkTopic(await select(from, peer), list(5), edge.id, { 1: to });
          checkTopic(await select(to, peer), list(6), edge.id, { 0: from });
        } finally {
          peer.close();
        }
        await event("search", "board.ts#setQuery", detail(demo.term));
        // A matching board search keeps the card visible across tied timestamps.
        const heading = "WireTopic" + index;
        await event("", "board.ts#setQuery", detail(heading));
        const added = await write("add", "file", topicRows(heading));
        const topic = demo.topicCount + 1;
        const found = (comments: number) =>
          `#${topic} ${heading} · ${comments} comments`;
        checkTopic(added.frame, list(1), added.id, {
          0: "#" + topic,
          1: topic,
          2: found(0),
        });
        await select(topic);
        const comment = await write(
          "comment",
          "comment",
          topicRows(title, { relation: demo.topicRelation, id: added.id }),
        );
        checkTopic(
          comment.frame,
          list(1),
          added.id,
          { 2: found(1) },
          "update",
        );
        checkTopic(comment.frame, list(9), comment.id, { 3: title });
        break;
      }
    }
    return samples;
  } finally {
    socket.close();
  }
}
