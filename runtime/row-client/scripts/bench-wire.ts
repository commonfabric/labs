/** Times native subscriptions and committed events on an authenticated socket. */

import { receive } from "../integration/directory.ts";
import { browserSupport } from "../src/boot/manifest.ts";
import { authenticateSocket, sessionSocket } from "../src/host/transport.ts";
import {
  decodeServerMessage,
  encodeMessage,
  type EventMessage,
  type ResultValue,
  spaceArguments,
  type SubscribeMessage,
} from "../src/protocol/mod.ts";
import type { Demo } from "./bench-fixtures.ts";
import { burst, checkVotes } from "./bench-stress.ts";
import type { Samples } from "./bench-stats.ts";

const text = (value: string): ResultValue => ({ kind: "text", value });
const detail = (value: string): ResultValue => ({
  kind: "record",
  fields: new Map([[0, text(value)]]),
});

/** Reads the root twice, then submits the pattern's own handler with its compiled field order. */
export async function wire(demo: Demo, url: string, index: number) {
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
    ) => {
      const bytes = encodeMessage(request);
      const response = receive(socket);
      const start = performance.now();
      socket.send(bytes);
      const reply = await response;
      const ms = performance.now() - start;
      const result = decodeServerMessage(reply);
      if (request.kind === "subscribe") {
        if (
          result.kind !== "first" || result.subId !== request.subId ||
          !result.rows.length
        ) throw new Error("Missing first view " + name + " " + result.kind);
      } else {
        const outcome = result.kind === "frame"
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
    };
    await exchange("wake", sub);
    await exchange("read", {
      ...sub,
      subId: 2,
      requestId: 2,
      heldPlanHashes: [root.planHash],
    });
    socket.send(encodeMessage({ kind: "unsubscribe", subId: 2 }));
    const event = (key: string, handler: string, ...args: ResultValue[]) => {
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
        arguments: spaceArguments(new Map(args.map((value, i) => [i, value]))),
        sessionValues: new Uint8Array(),
        dependencies: [],
      });
    };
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
      case "chat":
        await event(
          "commit",
          "rows.tsx#submit",
          { kind: "bool", value: false },
          { kind: "bool", value: false },
          text("Mira"),
          text(title),
        );
        break;
      case "poll":
        if (demo.scenario.kind === "readScale") {
          await checkVotes(demo, url, demo.voteView, demo.scenario.votes);
          break;
        }
        await event("", "entry#join");
        await event("commit", "entry#addOption", detail(title));
        break;
      case "note":
        await event("commit", "entry#appendLine", text(title));
        break;
      case "topics":
        await event("search", "board.ts#search", detail(demo.term));
        break;
    }
    return samples;
  } finally {
    socket.close();
  }
}
