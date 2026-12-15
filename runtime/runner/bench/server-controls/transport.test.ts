import { expect } from "@std/expect";

import { encodeMemoryBoundary } from "@commonfabric/memory/v2";
import { describe, it } from "@commonfabric/test-support/test";

import { assertOverlap, tap } from "./transport.ts";

describe("transport", () => {
  it("measures the overlap shared by every observed event", () => {
    expect(assertOverlap([
      { event: "a", sentAt: 2, acknowledgedAt: 52 },
      { event: "b", sentAt: 10, acknowledgedAt: 60 },
      { event: "c", sentAt: 30, acknowledgedAt: 80 },
    ], 3)).toBe(22);
  });

  it("refuses a burst with only pairwise overlap", () => {
    expect(() =>
      assertOverlap([
        { event: "a", sentAt: 0, acknowledgedAt: 50 },
        { event: "b", sentAt: 40, acknowledgedAt: 90 },
        { event: "c", sentAt: 80, acknowledgedAt: 130 },
      ], 3)
    ).toThrow("not in flight together");
  });

  it("refuses missing, duplicate, or reversed event boundaries", () => {
    const event = { event: "a", sentAt: 0, acknowledgedAt: 50 };
    expect(() => assertOverlap([event], 2)).toThrow("distinct");
    expect(() => assertOverlap([event, event], 2)).toThrow("distinct");
    expect(() =>
      assertOverlap([
        event,
        { event: "b", sentAt: 60, acknowledgedAt: 50 },
      ], 2)
    ).toThrow("distinct");
  });

  it("correlates overlapping appends on separate WebSocket connections", async () => {
    const pending: { socket: WebSocket; id: string }[] = [];
    const controller = new AbortController();
    const server = Deno.serve({
      hostname: "127.0.0.1",
      port: 0,
      onListen: () => {},
      signal: controller.signal,
    }, (request) => {
      const { response, socket } = Deno.upgradeWebSocket(request);
      socket.addEventListener("message", ({ data }) => {
        pending.push({ socket, id: data === append("a") ? "a" : "b" });
        if (pending.length !== 2) return;
        for (const peer of pending) {
          peer.socket.send(encodeMemoryBoundary({
            type: "response",
            requestId: peer.id,
            ok: { seq: 1 },
          }));
        }
      });
      return response;
    });
    const upstream = new URL(`http://127.0.0.1:${server.addr.port}/`);
    const wires = [tap(upstream), tap(upstream)];
    const start = performance.now();
    const sockets = wires.map((wire) => {
      const url = wire.url;
      url.protocol = "ws:";
      return new WebSocket(url);
    });
    try {
      await Promise.all(
        sockets.map((socket, i) =>
          new Promise<void>((resolve, reject) => {
            socket.addEventListener("open", () =>
              socket.send(append(i ? "b" : "a")), { once: true });
            socket.addEventListener("message", () =>
              resolve(), { once: true });
            socket.addEventListener("error", () =>
              reject(new Error("WebSocket failed")), { once: true });
          })
        ),
      );
      const flights = (await Promise.all(wires.map((wire) => wire.take(start))))
        .flat();
      expect(flights.map(({ event }) => event).sort()).toEqual(["a", "b"]);
      expect(assertOverlap(flights, 2)).toBeGreaterThan(0);
      for (const wire of wires) {
        expect(wire.bytes().toClientBytes).toBeGreaterThan(0);
      }
    } finally {
      for (const socket of sockets) socket.close();
      await Promise.all(wires.map((wire) => wire.close()));
      controller.abort();
      await server.finished;
    }
  });
});

function append(id: string): string {
  return encodeMemoryBoundary({
    type: "transact",
    requestId: id,
    commit: { eventAppends: [{ eventId: id }] },
  });
}
