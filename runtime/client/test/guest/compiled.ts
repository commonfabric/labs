/** Drives a compiled list over the SDK port with a headless receiving window. */

import { expect } from "@std/expect";

import {
  connect,
  type GuestUpdate,
} from "@commonfabric/pattern-language/guest";

import { createGuestBridge } from "../../src/guest/bridge.ts";
import {
  compiledGuestHost,
  type SubmitGuest,
} from "../../src/guest/compiled.ts";
import type { InstanceRef } from "../../src/render/change.ts";
import type { GuestNode } from "../../src/render/ir.ts";
import { browserFrameScheduler } from "../../src/host/scheduler.ts";

interface Item {
  name: string;
  count: number;
}

interface Contract {
  inputs: { items: Item[] };
  verbs: { bump: { item: Item } };
}

const session = {
  viewer: "did:example:viewer",
  bounds: {
    eventsPerSecond: 100,
    queuedEvents: 2,
    window: 2,
    presencePerSecond: 20,
    presenceBytes: 64,
  },
};

/** Pages to the second duplicate, checking that only its current handle dispatches. */
export async function bumpSecond(
  node: GuestNode,
  instance: InstanceRef,
  index: number,
  values: ReadonlyMap<number, unknown>,
  submit: SubmitGuest,
) {
  let sends = 0;
  async function mount() {
    const lifetime = new AbortController();
    const host = compiledGuestHost(
      session,
      node,
      instance,
      index,
      values,
      (event, signal) => {
        sends++;
        return submit({ ...event, subId: 1 }, signal);
      },
      lifetime.signal,
    );
    const bridge = createGuestBridge({
      ...host,
      scheduler: {
        ...browserFrameScheduler,
        requestFrame(draw) {
          queueMicrotask(draw);
          return () => {};
        },
      },
    });
    let port: MessagePort;
    bridge.attach({
      postMessage(_data, _origin, ports) {
        port = ports[0];
      },
    });
    const conn = await connect<Contract>({
      source: {
        get parent() {
          return port;
        },
        addEventListener(type, receive) {
          receive(
            new MessageEvent(type, {
              source: port,
              ports: [port],
              data: { kind: "guest-port" },
            }),
          );
        },
        removeEventListener() {},
      },
    });
    return {
      conn,
      [Symbol.dispose]() {
        lifetime.abort();
        conn.close();
        bridge.close();
      },
    };
  }

  const previous = await (async () => {
    using frame = await mount();
    return frame.conn.rowId(frame.conn.inputs.items![1]);
  })();
  using frame = await mount();
  const { conn } = frame;
  const items = conn.inputs.items!;
  expect(items).toHaveLength(2);
  expect(items[0]).toEqual(items[1]);
  const first = conn.rowId(items[0]);
  const second = conn.rowId(items[1]);
  expect(first).not.toBe(second);
  expect(previous).not.toBe(second);
  const invalid = {
    kind: "refused",
    class: "invalid",
    reason: "Invalid guest call",
  };
  expect(await conn.verbs.bump({ item: previous })).toEqual(invalid);
  const moved = Promise.withResolvers<GuestUpdate>();
  conn.onChange(moved.resolve);
  conn.window(items, 1, 1);
  await moved.promise;
  expect(items).toHaveLength(1);
  expect(conn.rowId(items[0])).toBe(second);
  expect(await conn.verbs.bump({ item: first })).toEqual(invalid);
  expect(sends).toBe(0);
  const outcome = await conn.verbs.bump({ item: conn.rowId(items[0]) });
  expect(sends).toBe(1);
  return outcome;
}
