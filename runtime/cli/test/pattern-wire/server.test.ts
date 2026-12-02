/**
 * The pattern-wire server, driven as a client with no browser drives it: a
 * mount answered with the tree, and a press answered with the change.
 */

import { expect } from "@std/expect";
import { resolve } from "@std/path";
import { describe, it } from "@commonfabric/test-support/test";
import type { VDomOp } from "@commonfabric/html/vdom-ops";
import { serve, startPattern } from "../../lib/pattern-wire/server.ts";

const EXAMPLE = resolve(
  import.meta.dirname!,
  "../../lib/pattern-wire/example.tsx",
);

type ServerMessage =
  | { type: "mount"; root: number }
  | { type: "batch"; batchId: number; ops: VDomOp[] };

/** A client's socket, whose next message matching a test is awaited. */
async function connect(port: number) {
  const socket = new WebSocket(`ws://127.0.0.1:${port}/`);
  const arrived: ServerMessage[] = [];
  let wake = () => {};
  socket.onmessage = (frame) => {
    arrived.push(JSON.parse(frame.data));
    wake();
  };
  await new Promise((opened) => socket.onopen = opened);
  return {
    socket,
    send: (message: object) => socket.send(JSON.stringify(message)),
    async next<T extends ServerMessage>(
      test: (message: ServerMessage) => message is T,
    ): Promise<T> {
      for (;;) {
        const index = arrived.findIndex(test);
        if (index >= 0) return arrived.splice(index, 1)[0] as T;
        await new Promise<void>((woken) => wake = woken);
      }
    },
  };
}

const isBatch = (
  message: ServerMessage,
): message is Extract<ServerMessage, { type: "batch" }> =>
  message.type === "batch";

describe("pattern-wire server", {
  sanitizeOps: false,
  sanitizeResources: false,
}, () => {
  it("mounts a pattern's UI and redraws it after a press", async () => {
    const server = serve(await startPattern(EXAMPLE), 0);
    const client = await connect(server.addr.port);
    try {
      client.send({ type: "mount" });
      const mounted = await client.next((m): m is ServerMessage & {
        type: "mount";
      } => m.type === "mount");
      expect(mounted.root).toBe(0);

      const first = await client.next(isBatch);
      // Every value in a batch is plain JSON: it survives the wire unchanged.
      expect(JSON.parse(JSON.stringify(first.ops))).toEqual(first.ops);
      const texts = first.ops.flatMap((op) =>
        op.op === "create-text" ? [op] : []
      );
      expect(texts.map((op) => op.text)).toContain("0");
      const tags = first.ops.flatMap((op) =>
        op.op === "create-element" ? [op.tagName] : []
      );
      expect(tags).toContain("weaver-people");
      const button = first.ops.flatMap((op) =>
        op.op === "create-element" && op.tagName === "cf-button" ? [op] : []
      )[0];
      const click = first.ops.find((op) =>
        op.op === "set-event" && op.nodeId === button.nodeId &&
        op.eventType === "click"
      );
      if (click?.op !== "set-event") {
        throw new Error("no click handler");
      }
      client.send({ type: "applied", batchId: first.batchId });

      const count = texts.find((op) =>
        op.text === "0"
      )!;
      client.send({
        type: "event",
        handlerId: click.handlerId,
        event: { type: "click" },
      });
      const change = await client.next(isBatch);
      expect(change.ops).toContainEqual({
        op: "update-text",
        nodeId: count.nodeId,
        text: "1",
      });
    } finally {
      client.socket.close();
      await server.shutdown();
    }
  });
});
