import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type Bytes,
  decodeClientMessage,
  encodeMessage,
  type FirstMessage,
  type RefusalMessage,
} from "../protocol/mod.ts";
import { EngineView } from "./engine.ts";

const empty = new Uint8Array();
const subId = 0x10000;
const sub = {
  subId,
  space: "01".repeat(32),
  instance: "02".repeat(32),
  view: 1,
  includeChanges: false,
  parameters: empty,
  window: { cursor: empty, count: 65536 },
};

/** A view on a socket that records what the view sends. */
function openingView() {
  const sent: Bytes[] = [];
  const socket = {
    readyState: Number(WebSocket.OPEN),
    send: (bytes: Bytes) => sent.push(bytes),
  } as unknown as WebSocket;
  let request = 0;
  const view = new EngineView(socket, subId, () => ++request, () => {});
  const receive = (message: FirstMessage | RefusalMessage) =>
    view.receive(message, encodeMessage(message));
  const busy = (requestId: number) =>
    receive({
      kind: "refusal",
      seq: 1n,
      subId,
      requestId,
      reason: "busy",
      retryAfterMs: 50,
    });
  const first = (requestId: number) =>
    receive({
      kind: "first",
      seq: 2n,
      subId,
      requestId,
      positions: { space: 1n, generation: 1n },
      rows: empty,
      plans: empty,
      identifiers: empty,
      supportRows: empty,
      labels: empty,
    });
  return { view, sent, busy, first };
}

describe("EngineView", () => {
  it("subscribes again after the named delay when the server is busy", async () => {
    using time = new FakeTime();
    const { view, sent, busy, first } = openingView();
    const start = Date.now();
    const screen = view.open(sub);
    for (let asked = 1; asked < 3; asked++) {
      expect(sent).toHaveLength(asked);
      busy(1);
      time.tick(49);
      expect(sent).toHaveLength(asked);
      time.tick(1);
      // The same request, with the time of this sending.
      expect(decodeClientMessage(sent[asked])).toEqual({
        ...decodeClientMessage(sent[0]),
        sentAtMs: start + 50 * asked,
      });
    }
    first(1);
    expect((await screen).requestId).toBe(1);
    // The worker gets the baseline and no refusal.
    const delivered: Bytes[] = [];
    view.listen((bytes) => delivered.push(bytes));
    const request = decodeClientMessage(sent[0]);
    expect(request.kind === "subscribe" && view.adopt(request)).toBe(true);
    expect(delivered).toHaveLength(1);
  });

  it("repeats a subscription that the server opened itself once it is known", async () => {
    using time = new FakeTime();
    const { view, sent, busy, first } = openingView();
    const screen = view.expectFirst(3);
    busy(3);
    time.tick(200);
    expect(sent).toHaveLength(0);
    view.repeatWith({ ...sub, requestId: 3, heldPlanHashes: [] });
    const request = decodeClientMessage(sent[0]);
    expect(request).toMatchObject({ kind: "subscribe", subId, requestId: 3 });
    first(3);
    expect((await screen).requestId).toBe(3);
  });

  it("does not subscribe again after it is closed", async () => {
    using time = new FakeTime();
    const { view, sent, busy } = openingView();
    const screen = view.open(sub);
    busy(1);
    view.close();
    await expect(screen).rejects.toThrow("Engine connection closed");
    time.tick(100);
    expect(sent.map((bytes) => decodeClientMessage(bytes).kind))
      .toEqual(["subscribe", "unsubscribe"]);
  });

  it("gives up when the server refuses the view", async () => {
    const { view } = openingView();
    const screen = view.open(sub);
    const refusal: RefusalMessage = {
      kind: "refusal",
      seq: 1n,
      subId,
      requestId: 1,
      reason: "refused",
    };
    view.receive(refusal, encodeMessage(refusal));
    await expect(screen).rejects.toThrow("Pattern subscription refused");
  });
});
