/** Times a comment that a program without a page saves on a Topics board. */

import { receive } from "../integration/directory.ts";
import { browserSupport } from "../src/boot/manifest.ts";
import {
  authenticateSocket,
  sessionSocket,
  signSocketInvocation,
} from "../src/host/transport.ts";
import type { Demo } from "./bench-fixtures.ts";
import { type Samples, summarize } from "./bench-stats.ts";
import { topicRows } from "./bench-topics.ts";
import { wireReply } from "./bench-wire.ts";

const SAVES = 5;

/**
 * Saves one comment on each of the board's first topics, each over a new
 * connection, as the Topics command line does. The time runs from the start of
 * the connection to the server's receipt, without network delay. The first save
 * after a server starts also prepares the board for writing, so another save
 * must come before these.
 */
export async function saveSample(demo: Demo, url: string): Promise<Samples> {
  const { signers, space, handlers, root } = demo;
  const handler = handlers["board.ts#comment"];
  const save = async (index: number) => {
    const start = performance.now();
    const socket = await sessionSocket(url, signers.identity);
    try {
      await authenticateSocket(socket, {
        identity: signers.identity,
        key: signers.keys[0],
        core: browserSupport,
      });
      const clientEventId = crypto.getRandomValues(new Uint8Array(32)).toHex();
      const request = await signSocketInvocation(socket, {
        kind: "event",
        clientEventId,
        handler,
        instance: root.instanceId,
        planHash: root.planHash,
        space,
        createdAtMs: Date.now(),
        arguments: topicRows("Saved without a page " + index, {
          relation: demo.topicRelation,
          id: demo.topicIds[index],
        }),
        sessionValues: new Uint8Array(),
        dependencies: [],
      });
      const response = wireReply(() => receive(socket));
      socket.send(request);
      const { reply, end, result } = await response;
      const outcome = result.kind === "frame"
        ? result.outcomes.find((o) => o.clientEventId === clientEventId)
        : undefined;
      if (outcome?.kind !== "committed") {
        throw new Error("Failed save: " + Deno.inspect(outcome ?? result));
      }
      return {
        ms: end - start,
        sentBytes: request.length,
        payloadBytes: request.length + reply.length,
      };
    } finally {
      socket.close();
    }
  };
  const saves = [];
  for (let i = 0; i < SAVES; i++) saves.push(await save(i));
  return {
    [demo.key + ".saveAlone"]: {
      ...saves[0],
      ms: summarize(saves.map(({ ms }) => ms)).medianMs,
    },
  };
}
