import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { PendingEventsStore } from "../src/host/pending-events.ts";
import { EngineSession } from "../src/driver/engine.ts";
import {
  DeviceKey,
  parseDid,
  SigningKey,
  welcomeStatement,
} from "../src/identity/mod.ts";
import { RowDriver } from "../src/driver/mod.ts";
import {
  RowClientHost,
  type RowClientHostOptions,
} from "../src/host/row-client-host.ts";
import {
  bindBootstrapKey,
  bindSigningSocket,
  deviceInvitation,
  type RowTransportListener,
  signSocketInvocation,
  WebSocketRowTransport,
} from "../src/host/transport.ts";
import {
  type Bytes,
  decodeClientMessage,
  decodeControl,
  decodeOutcomeQuery,
  decodeResolution,
  decodeServerMessage,
  encodeControl,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  encodeSettled,
  type EventOutcome,
  FrameWriter,
  withoutDelivery,
} from "../src/protocol/mod.ts";
import { reviewMounts } from "../src/protocol/rows.ts";
import type { Change } from "../src/render/change.ts";
import { testDom } from "./dom.ts";
import { Setter, VisibleRows } from "../src/trusted/burst.ts";
import {
  attachSession,
  checkDelivery,
  decodeMicro,
  decodeSigned,
  disclosesDigest,
  initialHead,
  type Review,
  ReviewLabels,
  sessionAnchor,
  sign,
  signInvocation,
  signSave,
  snapshotDigest,
  spaceDigest,
  stepHead,
  templateEvidence,
  verify,
} from "../src/trusted/interaction.ts";

const bytes = (n = 32, b = 0) => new Uint8Array(n).fill(b);
function fixture() {
  const key = new SigningKey(bytes());
  const publicKey = key.publicKey;
  const anchor = sessionAnchor(key.did, bytes(16), bytes(16, 1), publicKey);
  const binding = {
    sessionSlot: 3,
    sessionAnchor: anchor,
    welcome: {
      microMacKey: bytes(32, 7),
      sealAgeMs: 500,
      maxUnsealedFrames: 2,
      maxUnsealedBytes: 1024,
      sealDeadlineMs: 1000,
      renderValidityMs: 100n,
    },
  };
  const target = { instance: bytes(), handler: 1 };
  const space = {
    digest: spaceDigest(publicKey),
    instance: bytes(32, 8),
    planHash: bytes(),
  };
  return { key, publicKey, binding, target, space };
}

function recoveryHost(
  throwOnError = false,
  options?: Pick<
    RowClientHostOptions,
    "recoverEvents" | "onOutcome" | "onUnreturned" | "awaitingOutcome"
  >,
  changes: () => Change[] = () => [],
  delivery?: (bytes: Bytes) => Promise<void> | void,
) {
  const { document, root } = testDom();
  const sent: Bytes[] = [];
  const errors: unknown[] = [];
  const times: (bigint | undefined)[] = [];
  let now = 123;
  const retries = new Set<() => void>();
  let frame: (() => void) | undefined;
  const paint = () => {
    const run = frame;
    frame = undefined;
    run?.();
  };
  const advance = (ms: number) => {
    now += ms;
    for (const run of Array.from(retries)) {
      retries.delete(run);
      run();
    }
  };
  let listener: RowTransportListener;
  const modes: string[] = [];
  const queried = Promise.withResolvers<Bytes>();
  const success = () => {
    const w = new FrameWriter();
    w.u8(0);
    return w.finish();
  };
  const event = {
    kind: "event" as const,
    clientEventId: bytes(32, 4).toHex(),
    space: bytes().toHex(),
    instance: bytes(32, 2).toHex(),
    handler: 1,
    planHash: bytes().toHex(),
    arguments: bytes(2),
    sessionValues: bytes(0),
    createdAtMs: 123,
    dependencies: [],
  };
  const host = new RowClientHost({
    ...options,
    document,
    root,
    onError: (e) => {
      errors.push(e);
      if (throwOnError) throw e;
    },
    sessionId: bytes().toHex(),
    entryCounter: { count() {} },
    transport: {
      welcome: {
        kind: "welcome",
        principal: fixture().key.did,
        interaction: bytes(1),
        expires: 1000n,
        retryWindowMs: 100n,
        token: bytes(),
        renewalNonce: bytes(16),
        limits: { message: 65536, window: 50, eventsPerSecond: 1 },
        serverSignature: bytes(),
      },
      listen(l) {
        listener = l;
        l.connected(true);
        return () => {};
      },
      send(b, created) {
        times.push(created);
        sent.push(b);
        if (b[5] === 24) queried.resolve(b);
        return true;
      },
      close() {},
    },
    core: {
      deliver: (bytes) => delivery?.(bytes)?.then(success) ?? success(),
      submit: success,
      tick: success,
      unsubscribe: success,
    },
    codec: {
      encodeGesture: () => bytes(),
      encodeLocate: () => bytes(),
      decodeLocate: () => [],
      decodeSubmit: () => ({ subId: 1, event, changes: [] }),
      decodeChanges: () => ({ changes: changes() }),
      encodeDelivery: (b, _ordinal, mode) => {
        modes.push(mode);
        return b;
      },
      decodeDelivery: () => [],
    },
    clock: { now: () => now },
    scheduler: {
      requestFrame: (run) => {
        frame = run;
        return () => frame = undefined;
      },
      delay: (run) => {
        retries.add(run);
        return () => retries.delete(run);
      },
    },
  });
  const subscribe = () =>
    host.subscribe({
      subId: 1,
      space: event.space,
      instance: event.instance,
      view: 1,
      parameters: bytes(0),
      window: { cursor: bytes(0), count: 1 },
      includeChanges: false,
    });
  const click = {
    instance: 1,
    subId: 1,
    bindingIndex: 1,
    eventType: "click",
    handles: {},
  };
  const baseline = (seq = 1n) => {
    const request = decodeClientMessage(sent.at(-1)!);
    if (request.kind !== "subscribe") throw new Error("Expected a read");
    listener.receive(encodeMessage({
      kind: "first",
      seq,
      subId: request.subId,
      requestId: request.requestId,
      positions: { space: 1n },
      rows: bytes(0),
      supportRows: bytes(0),
      plans: bytes(0),
      identifiers: bytes(0),
      labels: bytes(0),
    }));
  };
  return {
    baseline,
    modes,
    subscribe,
    click,
    errors,
    host,
    listener: listener!,
    queried,
    event,
    sent,
    times,
    advance,
    paint,
  };
}

describe("D52 session-bound interactions", () => {
  it("keeps short reviewed IDs held on a generation-zero miss without a saved generation", async () => {
    let records: unknown;
    const open = () =>
      new PendingEventsStore("d52", "principal", "tab", {
        read: () => records,
        write: (_key, queue) => {
          records = queue;
        },
        update: (_key, change) => {
          records = change(records);
        },
      });
    const store = open();
    store.track({
      kind: "event",
      clientEventId: "01",
      space: "aa",
      instance: "bb",
      handler: 1,
      arguments: bytes(),
      sessionValues: bytes(0),
      dependencies: [],
      createdAtMs: 100,
      evidence: bytes(),
    }, "Grant");
    expect((await store.persist()).saved).toBe(true);
    const queue = open();
    expect(
      await queue.recover("01", () =>
        Promise.resolve({
          kind: "not-recorded",
          trimmedBeforeMs: 0n,
        })),
    ).toEqual({ kind: "fresh-gesture-required" });
    const restored = open();
    await restored.load();
    restored.replay(() => {
      throw new Error("Replayed stale evidence");
    });
  });

  it("gives a journal the events that never left when the view closes", async () => {
    const { host, listener, event, sent, subscribe, click } = recoveryHost(
      false,
      { recoverEvents: () => Promise.resolve() },
    );
    subscribe();
    host.submit(click);
    listener.connected(false);
    const { clientEventId } = event;
    event.clientEventId = bytes(32, 7).toHex();
    host.submit(click);
    const events = () =>
      sent.map((b) => decodeClientMessage(b)).flatMap((m) =>
        m.kind === "event" ? [m.clientEventId] : []
      );
    expect(events()).toEqual([clientEventId]);
    await host.close();
    expect(events()).toEqual([clientEventId, event.clientEventId]);
  });

  it("gives a journal the events of a view that the server refuses", async () => {
    const { host, listener, event, sent, subscribe, click } = recoveryHost(
      false,
      { recoverEvents: () => Promise.resolve() },
    );
    try {
      subscribe();
      // A sequence gap holds events behind a replacement baseline.
      listener.receive(encodeMessage({
        kind: "frame",
        seq: 2n,
        deltas: [],
        outcomes: [],
        plans: bytes(0),
        identifiers: bytes(0),
        labels: bytes(0),
      }));
      host.submit(click);
      const request = decodeClientMessage(sent.at(-1)!);
      if (request.kind !== "subscribe") throw new Error("Expected a read");
      listener.receive(encodeMessage({
        kind: "refusal",
        seq: 3n,
        subId: 1,
        requestId: request.requestId,
        reason: "refused",
      }));
      expect(decodeClientMessage(sent.at(-1)!)).toMatchObject({
        kind: "event",
        clientEventId: event.clientEventId,
      });
    } finally {
      await host.close();
    }
  });

  const receipt = {
    kind: "undisclosed",
    generation: 1n,
    clientEventId: bytes(32, 4).toHex(),
  } as const;

  it("reports a commit once when its plain receipt arrives while the worker applies the frame", async () => {
    const applied = Promise.withResolvers<void>();
    const drained = Promise.withResolvers<void>();
    const outcomes: EventOutcome[] = [];
    const {
      host,
      listener,
      event,
      subscribe,
      click,
      baseline,
      queried,
      errors,
    } = recoveryHost(
      false,
      {
        onOutcome: (reply) => outcomes.push(reply),
      },
      undefined,
      (bytes) => {
        const message = decodeServerMessage(bytes);
        if (message.kind !== "frame") return;
        if (message.seq === 4n) drained.resolve();
        else return applied.promise;
      },
    );
    try {
      subscribe();
      host.submit(click);
      listener.connected(false);
      listener.connected(true);
      baseline();
      const query = decodeOutcomeQuery(await queried.promise);
      const outcome = {
        kind: "committed",
        clientEventId: event.clientEventId,
        generation: 1n,
        positions: { space: 1n },
        minted: [],
        result: { kind: "value", value: { kind: "unit" } },
      } as const;
      const frame = {
        kind: "frame" as const,
        deltas: [],
        plans: bytes(0),
        identifiers: bytes(0),
        labels: bytes(0),
      };
      listener.receive(
        encodeMessage({ ...frame, seq: 2n, outcomes: [outcome] }),
      );
      listener.receive(encodeSettled({
        kind: "settled",
        seq: 3n,
        requestId: query.requestId,
        state: { kind: "found", outcome },
      }));
      listener.receive(encodeMessage({ ...frame, seq: 4n, outcomes: [] }));
      applied.resolve();
      await drained.promise;
      expect(errors).toEqual([]);
      expect(outcomes).toHaveLength(1);
      expect(outcomes[0]).toMatchObject(outcome);
    } finally {
      applied.resolve();
      await host.close();
    }
  });

  for (const path of ["live", "query", "retry", "gap"]) {
    const lost = path === "query" || path === "gap";
    const name = path === "gap"
      ? "uses the receipt of a press whose frame revealed a sequence gap"
      : path === "retry"
      ? "treats an event sent again by the journal as a live press"
      : lost
      ? "says that a saved action left values which the page did not get"
      : "says nothing where the first answer to an action has no values";
    it(name, async () => {
      let told = 0;
      let changes: Change[] = [];
      let painted = 0;
      const {
        host,
        listener,
        baseline,
        queried,
        event,
        errors,
        subscribe,
        click,
        paint,
        modes,
      } = recoveryHost(false, {
        onUnreturned: () => told++,
        ...(path === "retry"
          ? {
            recoverEvents: () => Promise.resolve(),
            awaitingOutcome: () => false,
          }
          : {}),
      }, () => {
        painted += changes.length;
        return changes;
      });
      const outcome = {
        kind: "committed",
        clientEventId: event.clientEventId,
        generation: 1n,
        positions: { space: 1n },
        minted: [],
        result: { kind: "value", value: { kind: "unit" } },
      } as const;
      try {
        subscribe();
        host.submit(click);
        if (path === "query" || path === "retry") {
          listener.connected(false);
          listener.connected(true);
          baseline();
        }
        if (path === "query") {
          const query = decodeOutcomeQuery(await queried.promise);
          changes = [{ kind: "Unreturned", event: event.clientEventId }];
          listener.receive(encodeSettled({
            kind: "settled",
            seq: 2n,
            requestId: query.requestId,
            state: { kind: "found", outcome },
          }));
        } else {
          changes = [{ kind: "Unreturned", event: event.clientEventId }];
          listener.receive(encodeMessage({
            kind: "frame",
            seq: path === "live" ? 1n : 2n,
            deltas: [],
            outcomes: [outcome],
            plans: bytes(0),
            identifiers: bytes(0),
            labels: bytes(0),
          }));
          if (path === "gap") baseline(3n);
        }
        expect(host.accessForTestingOnly.pendingEventSpace(event.clientEventId))
          .toBeUndefined();
        paint();
        expect(modes.at(-1)).toBe(lost ? "answer" : "live");
        expect(painted).toBe(1);
        expect(told).toBe(lost ? 1 : 0);
        expect(errors).toEqual([]);
      } finally {
        await host.close();
      }
    });
  }

  it("lets a journal ask only after the page subscribed or lost its connection", async () => {
    const asked: number[] = [];
    const ready: Promise<void>[] = [];
    const { host, listener, sent, subscribe, baseline, advance } = recoveryHost(
      false,
      {
        recoverEvents(_settle, newSession, subscribed) {
          expect(newSession).toBe(true);
          const call = subscribed.then(() => void asked.push(sent.length));
          ready.push(call);
          return call;
        },
      },
    );
    subscribe();
    listener.connected(false);
    listener.connected(true);
    const request = decodeClientMessage(sent.at(-1)!);
    if (request.kind !== "subscribe") throw new Error("Expected a read");
    listener.receive(encodeMessage({
      kind: "refusal",
      seq: 1n,
      subId: 1,
      requestId: request.requestId,
      reason: "busy",
      retryAfterMs: 100,
    }));
    await Promise.resolve();
    expect(asked).toEqual([]);
    advance(100);
    baseline(2n);
    await ready[0];
    expect(sent.map((b) => b[5])).toEqual([0, 0, 0]);
    expect(asked).toEqual([3]);
    await host.close();
    await Promise.all(ready);
  });

  it("sends the next action after an outcome that only the journal received", async () => {
    const outcomes: EventOutcome[] = [];
    // The journal has nothing left to ask for.
    const { host, listener, event, sent, subscribe, click } = recoveryHost(
      false,
      {
        recoverEvents: () => Promise.resolve(),
        onOutcome: (outcome) => outcomes.push(outcome),
      },
    );
    try {
      subscribe();
      host.submit(click);
      const { clientEventId } = event;
      listener.connected(false);
      host.settle({ ...receipt, clientEventId });
      listener.connected(true);
      expect(outcomes).toEqual([{ ...receipt, clientEventId }]);
      expect(host.accessForTestingOnly.pendingEventSpace(clientEventId))
        .toBeUndefined();
      event.clientEventId = bytes(32, 7).toHex();
      host.submit(click);
      expect(sent.map((b) => b[5])).toEqual([0, 3, 0, 3]);
    } finally {
      await host.close();
    }
  });

  const missing = { kind: "rejected", reason: { class: "not-found" } } as const;
  for (
    const [result, reply, expected] of [
      ["not-found", missing, missing],
      ["found", { kind: "found", outcome: receipt }, receipt],
      [
        "fresh-gesture-required",
        { kind: "not-recorded", trimmedBeforeMs: 0n },
        { kind: "rejected", reason: { class: "evidence" } },
      ],
      ["unknowable", { kind: "not-recorded", trimmedBeforeMs: 124n }, {
        kind: "rejected",
        reason: { class: "invalid" },
      }],
    ] as const
  ) {
    it(
      "releases same-space writes after the journal reports " + result,
      async () => {
        const store = new PendingEventsStore("server", "actor", "tab");
        const queries: string[] = [];
        const outcomes: EventOutcome[] = [];
        const recovered = Promise.withResolvers<void>();
        const { host, listener, event, sent, subscribe, click } = recoveryHost(
          false,
          {
            onOutcome: (outcome) => outcomes.push(outcome),
            recoverEvents(settle) {
              return store.resume(
                ({ clientEventId }) => {
                  queries.push(clientEventId);
                  return Promise.resolve(reply);
                },
                settle,
                recovered.resolve,
                recovered.reject,
              );
            },
          },
        );
        try {
          subscribe();
          host.submit(click, bytes(16));
          const submitted = decodeClientMessage(sent[1]);
          if (submitted.kind !== "event") throw new Error("Expected a write");
          store.track(submitted, "Review");
          store.flush(() => true, 123);
          listener.connected(false);
          listener.connected(true);
          await recovered.promise;
          const { clientEventId } = event;
          expect(queries).toEqual([clientEventId]);
          expect(store.actions).toEqual([]);
          expect(outcomes).toEqual([{ ...expected, clientEventId }]);
          expect(host.accessForTestingOnly.pendingEventSpace(clientEventId))
            .toBeUndefined();
          event.clientEventId = bytes(32, 7).toHex();
          host.submit(click);
          expect(sent.map((b) => b[5])).toEqual([0, 3, 0, 3]);
          expect(decodeClientMessage(sent.at(-1)!)).toMatchObject({
            clientEventId: event.clientEventId,
          });
        } finally {
          await host.close();
        }
      },
    );
  }

  it("settles both journal commits across an interrupted drain and sends the next same-space write", async () => {
    const store = new PendingEventsStore("server", "actor", "tab");
    const outcomes: EventOutcome[] = [];
    const recovered = Promise.withResolvers<void>();
    const commit = (
      clientEventId: string,
    ): Extract<EventOutcome, { kind: "committed" }> => ({
      kind: "committed",
      clientEventId,
      generation: 1n,
      positions: { space: 1n },
      minted: [],
      result: { kind: "value", value: { kind: "unit" } },
    });
    const { host, listener, event, sent, subscribe, click, errors } =
      recoveryHost(false, {
        recoverEvents(settle) {
          return store.resume(
            ({ clientEventId }) =>
              Promise.resolve({
                kind: "found",
                outcome: commit(clientEventId),
              }),
            settle,
            recovered.resolve,
            recovered.reject,
          );
        },
        onOutcome(outcome) {
          outcomes.push(outcome);
          if (outcomes.length === 1) listener.connected(false);
        },
      });
    const dictionaries = {
      plans: bytes(0),
      identifiers: bytes(0),
      labels: bytes(0),
    };
    const reconnect = () => {
      listener.connected(true);
      const request = decodeClientMessage(sent.at(-1)!);
      if (request.kind !== "subscribe") {
        throw new Error("Expected a subscription");
      }
      listener.receive(encodeMessage({
        kind: "first",
        seq: 1n,
        subId: request.subId,
        requestId: request.requestId,
        positions: { space: 1n },
        rows: bytes(0),
        supportRows: bytes(0),
        ...dictionaries,
      }));
    };
    try {
      subscribe();
      const first = event.clientEventId;
      const second = bytes(32, 5).toHex();
      for (const id of [first, second]) {
        event.clientEventId = id;
        host.submit(click);
        const submitted = decodeClientMessage(sent.at(-1)!);
        if (submitted.kind !== "event") throw new Error("Expected a write");
        store.track(submitted, "Write");
      }
      store.flush(() => true, 123);

      // A sequence gap holds both receipts behind a replacement baseline.
      const frame = {
        kind: "frame",
        seq: 2n,
        deltas: [],
        ...dictionaries,
      } as const;
      listener.receive(encodeMessage({ ...frame, outcomes: [] }));
      await recovered.promise;
      expect(store.actions).toEqual([]);
      expect(outcomes).toEqual([]);
      listener.connected(false);
      reconnect();
      expect(outcomes).toEqual([commit(first)]);
      reconnect();
      expect(outcomes).toEqual([commit(first), commit(second)]);
      for (const id of [first, second]) {
        expect(host.accessForTestingOnly.pendingEventSpace(id)).toBeUndefined();
      }

      const third = bytes(32, 6).toHex();
      event.clientEventId = third;
      host.submit(click);
      const writes = sent.map((b) => decodeClientMessage(b))
        .filter((message) => message.kind === "event");
      expect(writes.map((write) => write.clientEventId)).toEqual([
        first,
        second,
        third,
      ]);
      expect(writes[2].space).toBe(event.space);
      listener.receive(encodeMessage({ ...frame, outcomes: [commit(third)] }));
      expect(outcomes).toEqual([commit(first), commit(second), commit(third)]);
      expect(host.accessForTestingOnly.pendingEventSpace(third))
        .toBeUndefined();
      expect(errors).toEqual([]);
    } finally {
      await host.close();
    }
  });

  it("fences a reviewed gesture queued behind a busy host write", async () => {
    const {
      host,
      listener,
      event,
      sent,
      baseline,
      queried,
      errors,
      advance,
      subscribe,
      click,
    } = recoveryHost();
    try {
      subscribe();
      host.submit(click);
      const first = event.clientEventId;
      listener.receive(
        encodeMessage({
          kind: "frame",
          seq: 1n,
          plans: bytes(0),
          identifiers: bytes(0),
          labels: bytes(0),
          deltas: [],
          outcomes: [{ kind: "busy", clientEventId: first, retryAfterMs: 100 }],
        }),
      );
      event.clientEventId = bytes(32, 7).toHex();
      host.submit(click, bytes(16));
      expect(sent.map((b) => b[5])).toEqual([0, 3]);
      listener.connected(false);
      listener.connected(true);
      baseline();
      const query = decodeOutcomeQuery(await queried.promise);
      expect(query.clientEventId).toBe(first);
      listener.receive(
        encodeSettled({
          kind: "settled",
          seq: 2n,
          requestId: query.requestId,
          state: {
            kind: "found",
            outcome: {
              kind: "undisclosed",
              clientEventId: first,
              generation: 1n,
            },
          },
        }),
      );
      advance(100);
      expect(errors.map(String)).toEqual([
        "Error: fresh-gesture-required for event " + event.clientEventId,
      ]);
      expect(host.accessForTestingOnly.pendingEventSpace(event.clientEventId))
        .toBeUndefined();
      expect(sent.map((b) => b[5])).toEqual([0, 3, 0, 24]);
    } finally {
      await host.close();
    }
  });

  for (const answer of ["refusal", "settled"] as const) {
    it(
      "neither repeats nor drops an event after an unknown " + answer +
        " (T-CONN-19)",
      async () => {
        const {
          errors,
          host,
          listener,
          baseline,
          queried,
          event,
          sent,
          subscribe,
          click,
        } = recoveryHost(false);
        try {
          subscribe();
          host.submit(click, bytes(16));
          listener!.connected(false);
          listener!.connected(true);
          expect(sent.map((b) => b[5])).toEqual([0, 3, 0]);
          baseline();
          const { requestId } = decodeOutcomeQuery(await queried.promise);
          const before = sent.length;
          listener!.receive(
            answer === "refusal"
              ? encodeMessage({
                kind: "refusal",
                seq: 2n,
                subId: 0,
                requestId,
                reason: "refused",
                code: "unknown",
              })
              : encodeSettled({
                kind: "settled",
                seq: 2n,
                requestId,
                state: { kind: "unknown" },
              }),
          );
          expect(errors).toEqual([]);
          expect(sent).toHaveLength(before);
          expect(
            host.accessForTestingOnly.pendingEventSpace(event.clientEventId),
          )
            .toBeDefined();
        } finally {
          await host.close();
        }
      },
    );
  }

  for (const reason of ["fresh-gesture-required", "unknowable", "not-found"]) {
    for (const throws of [false, true]) {
      const suffix = throws ? " when onError throws" : "";
      it("releases the space after " + reason + suffix, async () => {
        const {
          errors,
          host,
          listener,
          baseline,
          queried,
          event,
          sent,
          subscribe,
          click,
        } = recoveryHost(throws);
        try {
          subscribe();
          host.submit(click, bytes(16));
          listener!.connected(false);
          listener!.connected(true);
          expect(sent.map((b) => b[5])).toEqual([0, 3, 0]);
          baseline();
          const query = decodeOutcomeQuery(await queried.promise);
          expect(query.clientEventId).toBe(event.clientEventId);
          const receive = () =>
            listener!.receive(
              reason === "not-found"
                ? encodeMessage({
                  kind: "refusal",
                  seq: 2n,
                  subId: 0,
                  requestId: query.requestId,
                  reason: "refused",
                  code: "not-found",
                })
                : encodeSettled({
                  kind: "settled",
                  seq: 2n,
                  requestId: query.requestId,
                  state: {
                    kind: "not-recorded",
                    trimmedBeforeMs: reason === "unknowable" ? 124n : 0n,
                  },
                }),
            );
          if (throws) expect(receive).toThrow(reason);
          else receive();
          expect(sent.map((b) => b[5])).toEqual([0, 3, 0, 24]);
          expect(
            host.accessForTestingOnly.pendingEventSpace(event.clientEventId),
          )
            .toBeUndefined();
          expect(errors).toHaveLength(1);
          expect(String(errors[0])).toContain(reason);
          event.clientEventId = bytes(32, 7).toHex();
          host.submit(click);
          expect(sent.at(-1)?.[5]).toBe(3);
        } finally {
          await host.close();
        }
      });
    }
  }

  it("recovers a signed installation without resending a settled save", async () => {
    const { host, listener, queried, sent, times } = recoveryHost();
    const { key, publicKey, binding, space } = fixture();
    try {
      const saving = host.savePattern({
        space: parseDid(key.did)!.toHex(),
        entry: "main.tsx",
        modules: new Map([["main.tsx", bytes(4)]]),
        condition: { kind: "first" },
      });
      const save = decodeClientMessage(sent[0]);
      if (save.kind !== "save") throw new Error("Expected save");
      const signed = decodeSigned(
        signSave(save, publicKey, binding, key, 1n, times[0]),
      );
      expect(verify(signed, binding, publicKey, space)).toBe(true);
      listener.connected(false);
      listener.connected(true);
      const query = decodeOutcomeQuery(await queried.promise);
      expect(query.clientEventId).toBe(save.clientEventId);
      listener.receive(encodeSettled({
        kind: "settled",
        seq: 1n,
        requestId: query.requestId,
        state: { kind: "not-recorded", trimmedBeforeMs: 0n },
      }));
      expect(sent[2]).toEqual(sent[0]);
      expect(times[2]).toBe(times[0]);
      // The relay receives only the frame on each replacement socket.
      for (const frame of [sent[0], sent[2]]) {
        const peer = sharedSocket();
        expect(peer.transport.send(frame)).toBe(true);
        expect(decodeSigned(peer.sent[0])).toMatchObject({
          kind: "save",
          createdAtMs: 123n,
        });
        peer.transport.close();
      }
      listener.connected(false);
      listener.connected(true);
      const second = decodeOutcomeQuery(sent[3]);
      listener.receive(encodeSettled({
        kind: "settled",
        seq: 1n,
        requestId: second.requestId,
        state: {
          kind: "found",
          outcome: {
            kind: "committed",
            clientEventId: query.clientEventId,
            generation: 1n,
            positions: { space: 2n },
            minted: [],
            result: { kind: "value", value: { kind: "bytes", value: bytes() } },
          },
        },
      }));
      expect((await saving).kind).toBe("recovered");
      expect(sent.map((b) => b[5])).toEqual([8, 24, 8, 24]);
    } finally {
      await host.close();
    }
  });

  it("retries only the lookup on busy or admitted and holds a save across a gap", async () => {
    const { host, listener, sent, advance } = recoveryHost();
    try {
      const saving = host.savePattern({
        space: bytes().toHex(),
        entry: "main.tsx",
        modules: new Map([["main.tsx", bytes(4)]]),
      });
      listener.connected(false);
      listener.connected(true);
      const query = decodeOutcomeQuery(sent[1]);
      listener.receive(
        encodeMessage({
          kind: "refusal",
          seq: 1n,
          subId: 0,
          requestId: query.requestId,
          reason: "busy",
          retryAfterMs: 70,
        }),
      );
      advance(69);
      expect(sent).toHaveLength(2);
      advance(1);
      listener.receive(
        encodeSettled({
          kind: "settled",
          seq: 2n,
          requestId: decodeOutcomeQuery(sent[2]).requestId,
          state: { kind: "admitted" },
        }),
      );
      advance(100);
      listener.receive(
        encodeSettled({
          kind: "settled",
          seq: 3n,
          requestId: decodeOutcomeQuery(sent[3]).requestId,
          state: {
            kind: "not-recorded",
            generation: 3n,
            journalGapGen: 2n,
            trimmedBeforeMs: 0n,
          },
        }),
      );
      await expect(saving).rejects.toThrow("Save outcome unknown");
      expect(sent.map((b) => b[5])).toEqual([8, 24, 24, 24]);
    } finally {
      await host.close();
    }
  });

  function sharedSocket(linked = false, offers?: readonly string[]) {
    const { key, binding } = fixture();
    const sent: Bytes[] = [];
    const target = new EventTarget();
    let closed = false;
    const socket = Object.assign(target, {
      url: "ws://localhost",
      readyState: WebSocket.OPEN,
      send(bytes: Bytes) {
        sent.push(bytes);
      },
      close() {
        closed = true;
        target.dispatchEvent(new Event("close"));
      },
    }) as WebSocket;
    const spaceKey = new SigningKey(bytes(32, 10));
    const space = parseDid(spaceKey.did)!.toHex();
    bindSigningSocket(
      socket,
      {
        kind: "welcome",
        principal: key.did,
        expires: 60000n,
        renewalNonce: bytes(16),
        retryWindowMs: 100n,
        token: bytes(),
        limits: { message: 65536, window: 50, eventsPerSecond: 1 },
        serverSignature: bytes(0),
        ...(offers && { offers }),
      },
      binding,
      key,
      [],
      linked ? key.did : undefined,
    );
    const transport = new WebSocketRowTransport(socket);
    const deliver = (wire: Bytes) =>
      target.dispatchEvent(
        new MessageEvent("message", { data: wire.slice().buffer }),
      );
    const instance = bytes(32, 1).toHex();
    const event = encodeMessage({
      kind: "event",
      space,
      instance,
      planHash: bytes().toHex(),
      handler: 1,
      arguments: bytes(0),
      sessionValues: bytes(0),
      dependencies: [],
      createdAtMs: 1,
      clientEventId: bytes().toHex(),
    });
    return {
      socket,
      sent,
      transport,
      deliver,
      space,
      instance,
      event,
      publicKey: spaceKey.publicKey,
      address: "cf://localhost/" + spaceKey.did + "/~space",
      closed: () => closed,
    };
  }

  for (
    const { connection, open, answered, asked } of [
      {
        connection: "that is open and answers it",
        open: true,
        answered: true,
        asked: 0,
      },
      {
        connection: "that is open and ends before the answer",
        open: true,
        answered: false,
        asked: 1,
      },
      {
        connection: "that is closed",
        open: false,
        answered: false,
        asked: 1,
      },
    ]
  ) {
    it(`sends an action once that waited for the key of its space when its view closed, on a connection ${connection}`, async () => {
      const peer = sharedSocket();
      const event = decodeClientMessage(peer.event);
      if (event.kind !== "event") throw new Error("Expected event");
      const committed: EventOutcome = {
        kind: "committed",
        clientEventId: event.clientEventId,
        generation: 0n,
        positions: { space: 1n },
        result: { kind: "value", value: { kind: "unit" } },
        minted: [],
      };
      const store = new PendingEventsStore("server", "actor", "tab");
      const engine = new EngineSession(peer.socket);
      const live = new WebSocketRowTransport();
      live.connect(
        peer.socket,
        engine.mount(undefined, (outcome) => {
          store.settle(outcome);
        }),
      );
      store.track(event, "Press");
      store.flush((wire) => live.send(wire), 0);
      const request = decodeResolution(peer.sent[0]);
      if (request.kind !== "resolve") throw new Error("Expected lookup");

      live.close();
      if (!open) Object.assign(peer.socket, { readyState: WebSocket.CLOSED });
      resolved(peer, request.requestId, peer.space, 1n);
      await new Promise((resolve) => setTimeout(resolve));

      const sent = peer.sent.filter((wire) => wire[5] === 41)
        .map((wire) => {
          const event = decodeSigned(wire);
          return event.kind === "event" && event.clientEventId.toHex();
        });
      expect(sent).toEqual(open ? [event.clientEventId] : []);
      if (answered) {
        engine.receive({
          kind: "frame",
          seq: 2n,
          plans: bytes(0),
          identifiers: bytes(0),
          labels: bytes(0),
          deltas: [],
          outcomes: [committed],
        }, bytes(0));
      }
      expect(store.actions).toHaveLength(answered ? 0 : 1);

      // The next session.
      let queries = 0;
      const again: Bytes[] = [];
      const flush = () => {
        store.flush((wire) => {
          again.push(wire);
          return true;
        }, 0);
      };
      store.nextSession();
      await store.resume(
        () => {
          queries++;
          return Promise.resolve(
            open
              ? { kind: "found" as const, outcome: committed }
              : { kind: "not-recorded" as const, trimmedBeforeMs: 0n },
          );
        },
        () => {},
        flush,
        (error) => {
          throw error;
        },
      );
      flush();
      expect(queries).toBe(asked);
      expect(again).toHaveLength(open ? 0 : 1);
      expect(store.actions).toHaveLength(open ? 0 : 1);
      peer.transport.close();
    });
  }

  it("keeps an action to send again when its space is unavailable after its view closed", async () => {
    const peer = sharedSocket();
    const events = [peer.event, peer.event].map((wire, index) => {
      const event = decodeClientMessage(wire);
      if (event.kind !== "event") throw new Error("Expected event");
      return {
        ...event,
        clientEventId: index ? bytes(32).fill(9).toHex() : event.clientEventId,
      };
    });
    const store = new PendingEventsStore("server", "actor", "tab");
    const engine = new EngineSession(peer.socket);
    const live = new WebSocketRowTransport();
    live.connect(
      peer.socket,
      engine.mount(undefined, (outcome) => {
        store.settle(outcome);
      }),
    );
    for (const event of events) store.track(event, "Press");
    store.flush((wire) => live.send(wire), 0);
    expect(store.hasUnsent).toBe(false);
    const request = decodeResolution(peer.sent[0]);
    if (request.kind !== "resolve") throw new Error("Expected lookup");

    live.close();
    peer.deliver(encodeResolution({
      kind: "resolved",
      seq: 1n,
      requestId: request.requestId,
      result: { kind: "unavailable", retryAfterMs: 5 },
    }));
    await new Promise((resolve) => setTimeout(resolve));

    expect(peer.sent.filter((wire) => wire[5] === 41)).toHaveLength(0);
    expect(store.hasUnsent).toBe(true);
    const again: string[] = [];
    store.flush((wire) => {
      const event = decodeClientMessage(wire);
      if (event.kind === "event") again.push(event.clientEventId);
      return true;
    }, Date.now() + 1_000);
    expect(again).toEqual(events.map((event) => event.clientEventId));
    peer.transport.close();
  });

  it("releases a shared signing lookup on cancellation and starts a fresh one", async () => {
    const peer = sharedSocket();
    const event = decodeClientMessage(peer.event);
    if (event.kind !== "event") throw new Error("Expected event");
    const cancel = new AbortController();
    const first = signSocketInvocation(
      peer.socket,
      event,
      false,
      cancel.signal,
    );
    const second = signSocketInvocation(peer.socket, event);
    expect(peer.sent).toHaveLength(1);
    cancel.abort(new Error("Expired"));
    await expect(first).rejects.toThrow("Expired");
    await expect(second).rejects.toThrow("Expired");
    const retry = signSocketInvocation(peer.socket, event);
    expect(peer.sent).toHaveLength(2);
    const request = decodeResolution(peer.sent[1]);
    if (request.kind !== "resolve") throw new Error("Expected lookup");
    resolved(peer, request.requestId);
    expect(decodeSigned(await retry).kind).toBe("event");
    peer.transport.close();
  });

  function described(peer: ReturnType<typeof sharedSocket>, requestId: number) {
    peer.deliver(encodeDescription({
      kind: "described",
      seq: 1n,
      requestId,
      lineage: bytes().toHex(),
      planHash: bytes().toHex(),
      exports: [],
      spaceKey: peer.publicKey,
    }));
  }

  function resolved(
    peer: ReturnType<typeof sharedSocket>,
    requestId: number,
    space = peer.space,
    seq = 2n,
  ) {
    peer.deliver(encodeResolution({
      kind: "resolved",
      seq,
      requestId,
      spaceKey: peer.publicKey,
      result: {
        kind: "found",
        space,
        entity: peer.instance,
        target: { kind: "space" },
        canonical: peer.address,
      },
    }));
  }

  it("ignores unsolicited keys even with other directory requests pending", () => {
    const peer = sharedSocket();
    const { transport, space, instance, sent, event } = peer;
    transport.send(
      encodeDescription({ kind: "describe", requestId: 1, space, instance }),
    );
    transport.send(
      encodeResolution({
        kind: "resolve",
        requestId: 2,
        address: peer.address,
      }),
    );
    described(peer, 2);
    resolved(peer, 1);
    transport.send(event);
    expect(sent.map((b) => b[5])).toEqual([22, 20, 20]);
    transport.close();
  });

  for (const mismatch of [false, true]) {
    it(
      "checks the requested space before learning public coordinates, mismatch " +
        mismatch,
      () => {
        const peer = sharedSocket();
        const { transport, sent, event, closed } = peer;
        const expected = new SigningKey(bytes(32, mismatch ? 11 : 10));
        transport.send(
          encodeResolution({
            kind: "resolve",
            requestId: 1,
            address: "cf://localhost/" + expected.did + "/~space",
          }),
        );
        resolved(peer, 1);
        expect(closed()).toBe(mismatch);
        expect(transport.send(event)).toBe(!mismatch);
        if (!mismatch) expect(decodeSigned(sent[1]).kind).toBe("event");
        transport.close();
      },
    );
  }

  it("sends writes FIFO when a description fills the cache during a private lookup", async () => {
    const peer = sharedSocket();
    const { transport, space, instance, sent, event } = peer;
    const first = decodeClientMessage(event);
    if (first.kind !== "event") throw new Error("Missing event");
    const second = { ...first, clientEventId: bytes(32, 2).toHex() };
    transport.send(
      encodeDescription({ kind: "describe", requestId: 1, space, instance }),
    );
    transport.send(event);
    const lookup = decodeResolution(sent[1]);
    if (lookup.kind !== "resolve") throw new Error("Missing lookup");
    described(peer, 1);
    transport.send(encodeMessage(second));
    expect(sent).toHaveLength(2);
    resolved(peer, lookup.requestId);
    await Promise.resolve();
    expect(
      sent.slice(2).map((wire) => {
        const signed = decodeSigned(wire);
        if (signed.kind !== "event") throw new Error("Expected signed event");
        return signed.clientEventId.toHex();
      }),
    ).toEqual([first.clientEventId, second.clientEventId]);
    transport.close();
  });

  it("asks for a later attempt, on the same connection, while a space cannot be opened", async () => {
    const peer = sharedSocket();
    const { transport, sent, event, closed } = peer;
    const delays: unknown[] = [];
    const failures: Error[] = [];
    transport.listen({
      connected() {},
      receive() {},
      fail: (error) => failures.push(error),
      busy: (request, retryAfterMs) =>
        delays.push([request.clientEventId, retryAfterMs]),
    });
    const lookup = () => {
      const request = decodeResolution(sent.at(-1)!);
      if (request.kind !== "resolve") throw new Error("Missing lookup");
      return request.requestId;
    };
    const first = decodeClientMessage(event);
    if (first.kind !== "event") throw new Error("Missing event");
    const second = { ...first, clientEventId: bytes(32, 2).toHex() };
    transport.send(event);
    transport.send(encodeMessage(second));
    peer.deliver(encodeResolution({
      kind: "resolved",
      seq: 1n,
      requestId: lookup(),
      result: { kind: "unavailable", retryAfterMs: 250 },
    }));
    await new Promise((resolve) => setTimeout(resolve));
    expect(delays).toEqual([
      [first.clientEventId, 250],
      [second.clientEventId, 250],
    ]);
    expect([closed(), failures, sent.length]).toEqual([false, [], 1]);

    transport.send(event);
    expect(sent).toHaveLength(2);
    resolved(peer, lookup());
    await new Promise((resolve) => setTimeout(resolve));
    expect(decodeSigned(sent[2]).kind).toBe("event");
    transport.close();
  });

  it("closes the invitation handshake with its represented socket", async () => {
    const peer = sharedSocket(true);
    const original = Object.getOwnPropertyDescriptor(globalThis, "WebSocket")!;
    let closed = false;
    class Helper extends EventTarget {
      static readonly OPEN = WebSocket.OPEN;
      url = peer.socket.url;
      close() {
        closed = true;
      }
    }
    try {
      Object.defineProperty(globalThis, "WebSocket", {
        configurable: true,
        value: Helper,
      });
      const lookup = deviceInvitation(peer.socket, peer.space, peer.instance);
      expect(closed).toBe(false);
      peer.socket.close();
      await expect(lookup).rejects.toThrow("Session closed");
      expect(closed).toBe(true);
    } finally {
      Object.defineProperty(globalThis, "WebSocket", original);
    }
  });

  it("checks the bootstrap key before signing without a lookup", () => {
    const { socket, transport, sent, event, space, publicKey } = sharedSocket();
    expect(() =>
      bindBootstrapKey(socket, {
        spaceId: space,
        spaceKey: bytes(1952).toHex(),
      })
    ).toThrow("Wrong space key");
    bindBootstrapKey(socket, { spaceId: space, spaceKey: publicKey.toHex() });
    transport.send(event);
    expect(sent).toHaveLength(1);
    expect(decodeSigned(sent[0])).toMatchObject({ spaceId: publicKey });
    transport.close();
  });

  it("signs what the core states only for a server that reads it", () => {
    for (const offers of [undefined, ["event-provenance"]]) {
      const { socket, transport, sent, event, space, publicKey } = sharedSocket(
        false,
        offers,
      );
      bindBootstrapKey(socket, { spaceId: space, spaceKey: publicKey.toHex() });
      const message = decodeClientMessage(event);
      if (message.kind !== "event") throw new Error("Expected event");
      const statement = bytes(25, 1);
      transport.send(encodeMessage({ ...message, statement }));
      const signed = decodeSigned(sent[0]);
      if (signed.kind !== "event") throw new Error("Expected event");
      expect(signed.statement).toEqual(offers && statement);
      transport.close();
    }
  });

  for (const mismatch of [false, true]) {
    const result = mismatch
      ? "rejects a mismatched key"
      : "learns a shared space key";
    it(result + " from the requested description", () => {
      const {
        sent,
        transport,
        deliver,
        space,
        instance,
        event,
        publicKey,
        closed,
      } = sharedSocket();
      transport.send(
        encodeDescription({ kind: "describe", requestId: 1, space, instance }),
      );
      deliver(
        encodeDescription({
          kind: "described",
          seq: 1n,
          requestId: 1,
          lineage: bytes().toHex(),
          planHash: bytes().toHex(),
          exports: [],
          spaceKey: mismatch ? bytes(1952) : publicKey,
        }),
      );
      expect(closed()).toBe(mismatch);
      if (!mismatch) {
        expect(transport.deliverySequence(1n)).toBe(2n);
        transport.send(event);
        expect(decodeSigned(sent[1])).toMatchObject({ spaceId: publicKey });
      }
    });
    it(result + " from a single lookup for concurrent writes", async () => {
      const {
        sent,
        transport,
        deliver,
        space,
        instance,
        event,
        publicKey,
        closed,
      } = sharedSocket();
      transport.listen({
        connected() {},
        receive() {
          throw new Error("Private lookup leaked");
        },
        fail(error) {
          throw error;
        },
      });
      transport.send(event);
      transport.send(
        encodeMessage({
          kind: "save",
          space,
          requestId: 2,
          clientEventId: bytes(32, 2).toHex(),
          lockMode: "init",
          bundle: { entry: "app.ts", modules: new Map([["app.ts", bytes(1)]]) },
        }),
      );
      expect(sent).toHaveLength(1);
      const request = decodeResolution(sent[0]);
      if (request.kind !== "resolve") throw new Error("Expected lookup");
      expect(request.coordinates).toBe(true);
      deliver(encodeResolution({
        kind: "resolved",
        seq: 1n,
        requestId: request.requestId,
        spaceKey: mismatch ? bytes(1952) : publicKey,
        result: {
          kind: "found",
          space,
          entity: instance,
          target: {
            kind: "instance",
            plan: bytes().toHex(),
            lineage: bytes().toHex(),
          },
          canonical: request.address,
        },
      }));
      expect(closed()).toBe(mismatch);
      if (mismatch) {
        expect(sent).toHaveLength(1);
        return;
      }
      await Promise.resolve();
      transport.send(event);
      expect(sent.slice(1).map((b) => decodeSigned(b).kind)).toEqual([
        "event",
        "save",
        "event",
      ]);
      for (const wire of sent.slice(1)) {
        expect(decodeSigned(wire)).toMatchObject({ spaceId: publicKey });
      }
      expect(transport.deliverySequence(1n)).toBe(2n);
    });
  }

  function openDriver(offers: string[]) {
    const { key, binding } = fixture();
    const sent: Bytes[] = [];
    const socket = {
      url: "ws://localhost",
      readyState: WebSocket.OPEN,
      send: (b: Bytes) => {
        sent.push(b);
      },
      close() {},
    } as WebSocket;
    const deliver = (b: Bytes) =>
      socket.onmessage!(
        new MessageEvent("message", { data: b.slice().buffer }),
      );
    const opening = RowDriver.authenticate(
      socket,
      parseDid(key.did)!.toHex(),
      key,
      key.did,
    );
    deliver(
      encodeControl({
        kind: "challenge",
        nonce: bytes(16),
        identity: key.did,
        time: 0n,
        offers,
        requires: [],
      }),
    );
    const open = decodeControl(sent[0]);
    if (open.kind !== "open") throw new Error("Missing open");
    return { key, binding, opening, sent, deliver, open, socket };
  }

  it("fails at open against a server offering only binary D52 evidence", async () => {
    const offers = ["base", "d52"];
    const { opening, sent, deliver, open } = openDriver(offers);
    const missing = open.requires.filter((name) => !offers.includes(name));
    expect(missing).toEqual(["d52-compact"]);
    deliver(encodeControl({
      kind: "refused",
      reason: "features",
      features: missing,
    }));
    await expect(opening).rejects.toThrow("features d52-compact");
    expect(sent).toHaveLength(1);
  });

  function welcomeDriver(offers: string[], bind = true) {
    const { key, binding, opening, sent, deliver, open, socket } = openDriver(
      offers,
    );
    const bindWelcome = bind ? attachSession : (bytes: Bytes) => bytes;
    deliver(bindWelcome(
      encodeControl({
        kind: "welcome",
        offers,
        principal: key.did,
        expires: 60000n,
        renewalNonce: bytes(16, 8),
        retryWindowMs: 100n,
        token: bytes(),
        limits: { message: 65536, window: 50, eventsPerSecond: 1 },
        serverKey: key.publicKey,
        serverSignature: key.signCoseSign1(
          welcomeStatement(open.clientNonce, key.did),
        ),
      }),
      {
        ...binding,
        sessionSlot: 0,
        sessionAnchor: sessionAnchor(
          key.did,
          bytes(16),
          open.clientNonce,
          key.publicKey,
        ),
      },
    ));
    return { opening, sent, key, deliver, socket };
  }

  it("rejects a signed welcome without an interaction binding", async () => {
    const { opening, sent } = welcomeDriver(["base", "d52-compact"], false);
    await expect(opening).rejects.toThrow("Invalid row delivery");
    expect(sent).toHaveLength(1);
  });

  it("rejects a signed welcome that omits the required compact format", async () => {
    const { opening, sent } = welcomeDriver(["base", "d52"]);
    await expect(opening).rejects.toThrow();
    expect(sent).toHaveLength(1);
  });

  for (const acts of [false, true]) {
    it(`signs recovery and grants ${acts ? "with" : "without"} signed-acts and keeps the caller's ID on a lost reply`, async () => {
      const { opening, sent, key, deliver, socket } = welcomeDriver([
        "base",
        "d52",
        "d52-compact",
        ...(acts ? ["signed-acts"] : []),
      ]);
      const driver = await opening;
      const resolving = driver.resolve("cf://localhost/" + key.did + "/~space");
      const instance = bytes(32, 3).toHex();
      const plan = bytes(32, 5).toHex();
      deliver(encodeResolution({
        kind: "resolved",
        seq: 1n,
        requestId: 1,
        result: {
          kind: "found",
          entity: instance,
          space: parseDid(key.did)!.toHex(),
          canonical: "cf://localhost/" + key.did + "/~space",
          target: { kind: "instance", lineage: bytes().toHex(), plan },
        },
      }));
      expect((await resolving).kind).toBe("found");
      expect(await driver.spaceInstance()).toBe(instance);
      const recovering = driver.recover(10n, () => true);
      await Promise.resolve();
      expect(sent.map((b) => b[5])).toEqual([14, 20, 41]);
      const recovery = decodeSigned(sent[2]);
      if (recovery.kind !== "event") throw new Error("Expected recovery event");
      expect(recovery.authority.kind).toBe(
        acts ? "ordinary" : "spaceConfirmation",
      );
      expect(recovery.planHash.toHex()).toBe(plan);
      expect(recovery.target.instance.toHex()).toBe(instance);
      const id = bytes(32, 15).toHex();
      const call = driver.reviewSpace(
        { instance: bytes().toHex(), planHash: bytes().toHex(), handler: 1 },
        bytes(8),
        () => Promise.resolve(true),
        id,
      );
      await Promise.resolve();
      expect(sent).toHaveLength(4);
      socket.onclose!(new CloseEvent("close"));
      await expect(recovering).rejects.toThrow();
      await expect(call).rejects.toThrow();
      const signed = decodeSigned(sent[3]);
      if (signed.kind !== "event") throw new Error("Missing review");
      expect(signed.clientEventId.toHex()).toBe(id);
      expect(signed.authority.kind).toBe(acts ? "space" : "spaceConfirmation");
    });
  }

  it("CONN-26 and CLIENT-112 sign immediately, rotate and retain the predecessor", () => {
    const { key, publicKey, binding, target, space } = fixture();
    const sent: Bytes[] = [];
    let slot = 0;
    const sender = new Setter(
      {
        binding,
        key,
        generation: 7n,
        nextSlot: () => ++slot,
        nextSequence: () => 1n,
        send: (m) => sent.push(m),
      },
      publicKey,
      bytes(),
      target,
    );
    sender.edit(bytes(1, 1), 1);
    expect(sent).toHaveLength(1);
    const event = decodeSigned(sent[0]);
    expect(verify(event, binding, publicKey, space)).toBe(true);
    expect(verify(event, { ...binding, sessionSlot: 1 }, publicKey, space))
      .toBe(false);
    expect(
      verify(event, { ...binding, sessionAnchor: bytes() }, publicKey, space),
    ).toBe(false);
    if (event.kind !== "event") throw new Error("Missing immediate event");
    expect(sender.pending).toHaveLength(1);
    expect(sender.pending[0].sentGeneration).toBe(7n);
    sender.settled(event.clientEventId);
    sender.edit(bytes(1, 2), 2);
    sender.edit(bytes(1, 3), 3);
    const first = decodeMicro(sent[1], 3, binding.welcome.microMacKey);
    const second = decodeMicro(sent[2], 3, binding.welcome.microMacKey);
    expect(() => decodeMicro(sent[2], 3, bytes())).toThrow();
    const head = stepHead(
      stepHead(
        initialHead(binding.sessionAnchor, first.opening!),
        1,
        first.stepBytes,
      ),
      2,
      second.stepBytes,
    );
    const seal = decodeSigned(sent[3]);
    if (seal.kind !== "seal") throw new Error("Missing seal");
    expect(verify(seal, binding, publicKey, space, target)).toBe(true);
    expect(seal.burst.chainHead).toEqual(head);
    sender.edit(bytes(1, 4), 4);
    sender.disconnect();
    expect(
      decodeMicro(sent[4], 3, binding.welcome.microMacKey).opening
        ?.afterBurstId,
    ).toEqual(seal.burst.burstId);
    expect(sender.pending[0].sentGeneration).toBe(7n);
    expect(sender.pending[0].coalescedArgument).toEqual(bytes(1, 3));
    expect(sender.replay()).toEqual(seal.burst.burstId);
    const replay = decodeSigned(sent[5]);
    if (replay.kind !== "event") throw new Error("Missing standalone recovery");
    expect(replay.clientEventId).toEqual(seal.burst.burstId);
    expect(replay.arguments).toEqual(bytes(1, 3));
    expect(verify(replay, binding, publicKey, space)).toBe(true);
    sender.settled(seal.burst.burstId);
    expect(sender.pending).toHaveLength(1);
    sender.replay();
    const successor = decodeSigned(sent[6]);
    if (successor.kind !== "event") throw new Error("Missing successor");
    expect(successor.afterBurstId).toEqual(replay.clientEventId);
    expect(successor.dependencies.length).toBe(0);
  });

  it("CLIENT-112 signs the exported verb separately from a handler with the same ID", () => {
    const { key, publicKey, binding, space, target } = fixture();
    const request = {
      kind: "event" as const,
      instance: target.instance.toHex(),
      handler: 1,
      arguments: bytes(5),
      sessionValues: bytes(0),
      createdAtMs: 50,
      clientEventId: bytes(32, 4).toHex(),
      space: parseDid(key.did)!.toHex(),
      planHash: space.planHash.toHex(),
      dependencies: [],
    };
    for (const owningRow of [undefined, bytes(32, 5)]) {
      const call = decodeSigned(signInvocation(
        { ...request, owningRow },
        publicKey,
        binding,
        key,
        3n,
        1,
        false,
        true,
      ));
      if (call.kind !== "event") throw new Error("Missing invocation");
      expect(call.authority.kind).toBe("export");
      expect(call.target.owningRow).toEqual(owningRow);
      expect(verify(call, binding, publicKey, space)).toBe(true);
      expect(
        verify(
          { ...call, authority: { kind: "ordinary" } },
          binding,
          publicKey,
          space,
        ),
      ).toBe(false);
      const moved = { ...call.target, owningRow: bytes(32, 6) };
      expect(verify({ ...call, target: moved }, binding, publicKey, space))
        .toBe(false);
    }

    const review = decodeSigned(signInvocation(
      { ...request, instance: space.instance.toHex() },
      publicKey,
      binding,
      key,
      4n,
      2,
      true,
      true,
    ));
    expect(review).toMatchObject({ authority: { kind: "space", surface: 1 } });
    expect(verify(review, binding, publicKey, space)).toBe(true);
  });

  it("CLIENT-112 sends the arguments that a device key signed after the caller reuses their buffer", async () => {
    const { key, publicKey, binding, space, target } = fixture();
    const device = (await DeviceKey.generate())!;
    const reused = bytes(5, 1);
    const signing = signInvocation(
      {
        kind: "event",
        instance: target.instance.toHex(),
        handler: 1,
        arguments: reused,
        sessionValues: bytes(0),
        createdAtMs: 50,
        clientEventId: bytes(32, 4).toHex(),
        space: parseDid(key.did)!.toHex(),
        planHash: space.planHash.toHex(),
        dependencies: [],
      },
      publicKey,
      binding,
      device,
      3n,
      0,
    );
    reused.fill(2);

    const event = decodeSigned(await signing);
    if (event.kind !== "event") throw new Error("Missing event");
    expect(event.arguments).toEqual(bytes(5, 1));
    expect(verify(event, binding, device.publicKey, space)).toBe(true);
  });

  it("CLIENT-112 re-signs the logical event on reconnect with its dependencies intact", () => {
    const { key, publicKey, binding, space, target } = fixture();
    const request = {
      kind: "event" as const,
      instance: target.instance.toHex(),
      handler: 1,
      arguments: bytes(5),
      sessionValues: bytes(0),
      createdAtMs: 50,
      clientEventId: bytes(32, 4).toHex(),
      space: parseDid(key.did)!.toHex(),
      planHash: space.planHash.toHex(),
      dependencies: [bytes(16, 6).toHex()],
      statement: bytes(25, 7),
    };
    const later = decodeClientMessage(withoutDelivery(encodeMessage(request)));
    if (later.kind !== "event") throw new Error("Missing event");
    const second = { ...binding, sessionSlot: 4, sessionAnchor: bytes(32, 9) };
    const a = decodeSigned(
      signInvocation(request, publicKey, binding, key, 3n, 0),
    );
    const b = decodeSigned(
      signInvocation(later, publicKey, second, key, 1n, 0),
    );
    if (a.kind !== "event" || b.kind !== "event") {
      throw new Error("Missing event");
    }
    expect(a.statement).toEqual(request.statement);
    expect(b.statement?.toHex()).toEqual("00".repeat(8) + "07".repeat(17));
    expect(a.clientEventId).toEqual(b.clientEventId);
    expect(a.dependencies.toHex()).toEqual(
      "0100000010000000" + request.dependencies[0],
    );
    expect(a.dependencies).toEqual(b.dependencies);
    expect(verify(a, second, publicKey, space)).toBe(false);
    expect(verify(b, second, publicKey, space)).toBe(true);
    expect(
      verify({ ...b, statement: a.statement }, second, publicKey, space),
    ).toBe(false);
    expect(() => signInvocation(request, bytes(1952, 1), second, key, 1n, 0))
      .toThrow();
  });

  it("SPACE-25 signs the reserved verb without a challenge and rejects another target", () => {
    const { key, publicKey, binding, space } = fixture();
    const proof = sign(
      {
        kind: "event",
        sessionSlot: binding.sessionSlot,
        requestId: 1,
        spaceId: publicKey,
        target: { instance: space.instance, handler: 1 },
        authority: {
          kind: "space",
          surface: 1,
          untilMs: 86_400_042n,
          act: { space: parseDid(key.did)!, verb: 1, terms: bytes(12) },
        },
        createdAtMs: 42n,
        eventSeq: 1n,
        planHash: space.planHash,
        arguments: bytes(12),
        dependencies: bytes(0),
        sessionScopeValues: bytes(0),
        clientEventId: bytes(32),
      },
      binding.sessionAnchor,
      key,
    );
    if (proof.kind !== "event") throw new Error("Expected event");
    expect(verify(proof, binding, publicKey, space)).toBe(true);
    expect(
      verify(
        { ...proof, target: { ...proof.target, instance: bytes(32, 4) } },
        binding,
        publicKey,
        space,
      ),
    ).toBe(false);
    expect(
      verify({ ...proof, arguments: bytes(12, 7) }, binding, publicKey, space),
    ).toBe(false);
  });

  it("uses the current parent of a retained window after an insertion", () => {
    const labels = new ReviewLabels();
    const mount = (slot: number, parent = 0) => ({
      step: { template: 1, row: bytes(32, slot).toHex(), slot },
      parent,
      plan: bytes().toHex(),
      windows: [],
    });
    const card = mount(1);
    const child = mount(2, 1);
    labels.mount([card, child]);
    const other = mount(3);
    // The card moves, so the child names its new parent in a fresh entry.
    labels.mount([other, 0, { ...child, parent: 2 }]);
    labels.mount([0, 1, 2]);
    const target = {
      view: 1,
      template: 0,
      columns: new Map(),
      disclosed: {},
      planHash: child.plan,
      path: [card.step, child.step],
    };
    expect(labels.bindings(target)).toEqual([]);
    expect(labels.bindings({ ...target, path: [other.step, child.step] }))
      .toBeUndefined();

    // Removing the other card moves the child back to its first parent.
    const w = new FrameWriter("payload");
    w.u32(1);
    w.u32(7);
    // Positions, time, partition, empty evidence, bindings and floors.
    w.bytes(bytes(3 * 8 + 4 + 3 * 4));
    for (const word of [0xffff_ffff, 2, 0xffff_ffff, 1, 0xffff_fffe, 1, 2, 0]) {
      w.u32(word);
    }
    const mounts = reviewMounts({
      kind: "frame",
      seq: 1n,
      plans: bytes(0),
      labels: bytes(0),
      identifiers: w.finish(),
      deltas: [],
      outcomes: [],
    }).get(7)!;
    labels.mount(mounts);
    // A moved reference must still name a prior window once, in order,
    // and a parent that has already arrived in this delivery.
    expect(() => labels.mount([0, { parent: 1, index: 0 }])).toThrow(TypeError);
    expect(() => labels.mount([0, { parent: 1, index: 2 }])).toThrow(TypeError);
    expect(() => labels.mount([0, { parent: 2, index: 1 }])).toThrow(TypeError);
    labels.mount([0, 1]);
    expect(labels.bindings(target)).toEqual([]);
    expect(labels.bindings({ ...target, path: [other.step, child.step] }))
      .toBeUndefined();
  });

  function confirmedProjection() {
    const labels = new ReviewLabels();
    const row = bytes(32, 6);
    const target = {
      view: 1,
      template: 0,
      planHash: bytes().toHex(),
      columns: new Map([["0", 2]]),
      disclosed: { "0": "Room" },
    };
    const packet = (
      delta: boolean,
      column: number,
      label: number,
      value: string | Bytes | ((w: FrameWriter) => void) = "Room",
    ) => {
      const w = new FrameWriter("payload");
      w.u32(delta ? 1 : 0);
      if (delta) w.u8(3);
      w.u32(1);
      w.u32(1);
      w.u32(0);
      w.u32(delta ? 1 : 2);
      if (!delta) {
        w.u8(3);
        w.u32(0);
        w.blob(bytes(1, 7));
      }
      w.u8(2);
      w.bytes(row);
      w.bool(!delta);
      if (!delta) w.u32(0);
      w.u32(1);
      w.u32(column);
      w.bool(true);
      w.bool(false);
      w.bool(true);
      if (typeof value === "function") value(w);
      else if (typeof value === "string") {
        w.u8(4);
        w.text(value);
      } else {
        w.u8(13);
        w.blob(value);
      }
      w.u32(1);
      w.u32(delta ? 0 : 1);
      w.blob(bytes(1, label));
      w.u32(0);
      return w.finish();
    };
    labels.apply(packet(false, 2, 1), false);
    const pinned = labels.bindings(target)!;
    const digest = snapshotDigest(pinned);
    return { labels, packet, target, pinned, digest };
  }

  it("detects a changed disclosure before a shared paint with unchanged labels", () => {
    const { labels, packet, target, digest } = confirmedProjection();
    const current = () => labels.bindings(target, "confirmed");
    expect(snapshotDigest(current()!)).toEqual(digest);
    labels.apply(packet(true, 3, 1, "Other"), true);
    expect(snapshotDigest(current()!)).toEqual(digest);
    labels.apply(packet(true, 2, 1, "Other"), true);
    expect(current()).toBeUndefined();
    labels.apply(packet(true, 2, 1), true);
    expect(snapshotDigest(current()!)).toEqual(digest);
  });

  it("compares the confirmed principal with the displayed recipient", () => {
    const { labels, packet, target } = confirmedProjection();
    const recipient = "did:peer:alice";
    target.disclosed["0"] = recipient;
    const update = (did: string) => {
      labels.apply(packet(true, 2, 1, new TextEncoder().encode(did)), true);
    };
    update(recipient);
    expect(labels.bindings(target, "confirmed")).toEqual(
      labels.bindings(target),
    );
    update("did:peer:other");
    expect(labels.bindings(target, "confirmed")).toBeUndefined();
  });

  it("compares the scalar inside a confirmed union with the displayed text", () => {
    const { labels, packet, target } = confirmedProjection();
    target.disclosed["0"] = "3";
    const update = (tag: number, payload: (w: FrameWriter) => void) =>
      labels.apply(
        packet(true, 2, 1, (w) => {
          w.u8(11);
          w.u32(tag);
          w.bool(true);
          payload(w);
        }),
        true,
      );
    const number = (value: number) => (w: FrameWriter) => {
      w.u8(3);
      w.f64(value);
    };
    update(0, number(3));
    expect(labels.bindings(target, "confirmed")).toEqual(
      labels.bindings(target),
    );
    update(0, number(4));
    expect(labels.bindings(target, "confirmed")).toBeUndefined();
    update(1, (w) => {
      w.u8(4);
      w.text("3");
    });
    expect(labels.bindings(target, "confirmed")).toBeDefined();
    update(2, (w) => {
      w.u8(9);
      w.u32(0);
    });
    expect(labels.bindings(target, "confirmed")).toBeUndefined();
  });

  it("compares the name of a confirmed literal with the displayed text", () => {
    const { labels, packet, target } = confirmedProjection();
    target.disclosed["0"] = "yellow";
    const cases = new Map([["0", new Map([[0, "green"], [1, "yellow"]])]]);
    const confirmed = () => labels.bindings({ ...target, cases }, "confirmed");
    const update = (tag: number) =>
      labels.apply(
        packet(true, 2, 1, (w) => {
          w.u8(7);
          w.u32(tag);
        }),
        true,
      );
    update(1);
    expect(confirmed()).toEqual(labels.bindings(target));
    expect(labels.bindings(target, "confirmed")).toBeUndefined();
    update(0);
    expect(confirmed()).toBeUndefined();
    update(2);
    expect(confirmed()).toBeUndefined();
  });

  it("uses only checked windows when a review also receives prediction rows", () => {
    const { packet, target, digest } = confirmedProjection();
    const labels = new ReviewLabels();
    function storage(w: FrameWriter) {
      w.u32(1);
      w.bytes(bytes(32, 6));
      w.u64(1n);
      w.u32(2);
      w.bool(true);
      w.u64(1n);
      w.bool(false);
      w.u32(1);
      w.u32(2);
      w.u32(3);
      w.bool(true);
      w.u8(4);
      w.text("Unconfirmed");
    }
    const first = new FrameWriter("payload");
    first.u32(1);
    storage(first);
    first.bytes(packet(false, 2, 1).subarray(4));
    labels.apply(first.finish(), false);
    expect(snapshotDigest(labels.bindings(target)!)).toEqual(digest);
    const storageOnly = new FrameWriter("payload");
    storageOnly.u32(1);
    storageOnly.u8(0);
    storage(storageOnly);
    labels.apply(storageOnly.finish(), true);
    expect(snapshotDigest(labels.bindings(target)!)).toEqual(digest);
    const changes = new FrameWriter("payload");
    changes.u32(3);
    changes.bytes(packet(true, 2, 9).subarray(4));
    changes.u8(1);
    changes.bytes(bytes(36));
    changes.u8(2);
    storage(changes);
    labels.apply(changes.finish(), true);
    expect(snapshotDigest(labels.bindings(target)!)).not.toEqual(digest);
  });

  it("signs the labels of the mounted template when two windows share a view", () => {
    const { labels, packet, target, digest } = confirmedProjection();
    const second = packet(false, 2, 5);
    const delta = new FrameWriter("payload");
    delta.u32(1);
    delta.u8(3);
    delta.u32(1);
    delta.u32(target.view);
    delta.u32(1);
    delta.bytes(second.subarray(16));
    labels.apply(delta.finish(), true);
    const expected = new ReviewLabels();
    expected.apply(second, false);
    const mounted = labels.bindings({ ...target, template: 1 })!;
    expect(snapshotDigest(mounted)).toEqual(
      snapshotDigest(expected.bindings(target)!),
    );
    expect(snapshotDigest(labels.bindings(target)!)).toEqual(digest);
    expect(snapshotDigest(mounted)).not.toEqual(digest);
    expect(labels.bindings({ ...target, template: 2 })).toBeUndefined();
    const { key, publicKey, binding } = fixture();
    const instance = bytes(32, 3).toHex();
    const evidence = templateEvidence(
      { seq: 2n, bindings: mounted },
      { subId: 1, view: 1 },
      { space: 2n },
      JSON.stringify({
        template_hash: bytes().toHex(),
        action_node: "0",
        instance,
        owning_row: instance,
        gesture_time: 10,
        user_inputs: {},
      }),
    );
    const signed = decodeSigned(signInvocation(
      {
        kind: "event",
        handler: 1,
        instance,
        planHash: target.planHash,
        space: parseDid(key.did)!.toHex(),
        clientEventId: bytes().toHex(),
        createdAtMs: 10,
        arguments: bytes(0),
        sessionValues: bytes(0),
        dependencies: [],
        evidence,
      },
      publicKey,
      binding,
      key,
      1n,
      1,
    ));
    expect(signed).toMatchObject({
      authority: {
        kind: "review",
        snapshotDigest: snapshotDigest(expected.bindings(target)!),
      },
    });
  });

  it("keeps confirmed review labels on window replies with and without a cursor", () => {
    const { labels, packet, target, digest } = confirmedProjection();
    const delta = packet(true, 3, 4);
    for (const cursor of [undefined, bytes(32, 8)]) {
      const change = new FrameWriter("payload");
      change.bytes(delta);
      change.bool(cursor !== undefined);
      if (cursor) change.bytes(cursor);
      change.u32(10);
      const payload = change.finish();
      const frame = decodeServerMessage(encodeMessage({
        kind: "frame",
        seq: 2n,
        plans: bytes(0),
        identifiers: bytes(0),
        labels: bytes(0),
        deltas: [{
          subId: 1,
          requestId: 12,
          positions: { space: 2n },
          delta: payload,
        }],
        outcomes: [],
      }));
      if (frame.kind !== "frame") throw new Error("Missing window reply");
      labels.apply(frame.deltas[0].delta, true);
      expect(snapshotDigest(labels.bindings(target)!)).toEqual(digest);
      expect(() => labels.apply(payload.slice(0, -1), true)).toThrow();
      expect(() => labels.apply(new Uint8Array([...payload, 0]), true))
        .toThrow();
    }
  });

  it("pins the disclosed column across unrelated edits and detects a label-only change", () => {
    const { labels, packet, target, pinned, digest } = confirmedProjection();
    labels.apply(packet(true, 3, 4), true);
    expect(snapshotDigest(labels.bindings(target)!)).toEqual(digest);
    labels.apply(packet(true, 2, 5), true);
    expect(snapshotDigest(labels.bindings(target)!)).not.toEqual(digest);
    expect(snapshotDigest(pinned)).toEqual(digest);
  });

  it("CLIENT-65 binds the disclosed labels, delivered sequence and inclusive render lifetime", () => {
    const { key, publicKey, binding, target, space } = fixture();
    const current = [{
      name: bytes(1),
      value: bytes(2),
      label: bytes(1),
      provenance: bytes(1),
      threshold: bytes(1),
    }];
    const review: Review = {
      kind: "review",
      templateHash: bytes(),
      actionNode: 1,
      path: bytes(1),
      instanceHandle: bytes(1),
      rowHandle: bytes(1),
      renderedPositions: bytes(8),
      renderSeq: 5n,
      snapshotDigest: snapshotDigest(current),
      disclosesDigest: disclosesDigest(current),
      inputsDigest: bytes(),
      acts: [],
    };
    const event = sign(
      {
        kind: "event",
        sessionSlot: 3,
        requestId: 1,
        spaceId: publicKey,
        target,
        authority: review,
        createdAtMs: 100n,
        eventSeq: 1n,
        planHash: bytes(),
        arguments: bytes(),
        dependencies: bytes(0),
        sessionScopeValues: bytes(0),
        clientEventId: bytes(16),
      },
      binding.sessionAnchor,
      key,
    );
    expect(verify(event, binding, publicKey, space)).toBe(true);
    const delivery = {
      expected: review,
      renderedAtMs: 5n,
      validUntilMs: 10n + binding.welcome.renderValidityMs,
      actsFor: false,
    };
    expect(checkDelivery(delivery, review, 4n, current)).toBe("invalid");
    expect(checkDelivery(delivery, review, 110n, current)).toBe("valid");
    expect(checkDelivery(delivery, review, 111n, current)).toBe("stale-render");
    expect(checkDelivery(delivery, { ...review, renderSeq: 6n }, 110n, current))
      .toBe("invalid");
    current[0].label[0] = 2;
    expect(checkDelivery(delivery, review, 110n, current)).toBe("invalid");
  });

  it("VIEW-93 keeps trusted rows confirmed while pending edits survive reversion", () => {
    const rows = new VisibleRows("a");
    rows.provisional(1n, { rows: "ab" });
    expect(rows.confirmed).toBe("a");
    expect(rows.visible((r) => r + "c")).toBe("abc");
    rows.provisional(2n);
    expect(rows.visible((r) => r + "c")).toBe("ac");
    expect(() => rows.sealed(1n)).toThrow();
    rows.provisional(3n, { rows: "ad" });
    rows.sealed(3n);
    expect(rows.confirmed).toBe("ad");
  });

  it("VIEW-93 drops late and repeated live edits by their revision alone", () => {
    const rows = new VisibleRows("a");
    rows.provisional(2n, { rows: "ab" });
    for (const late of [1n, 2n]) {
      expect(() => rows.provisional(late, { rows: "late" })).toThrow();
      expect(rows.visible((r) => r)).toBe("ab");
    }
    rows.first("b", { rev: 4n, rows: "bc" });
    expect(() => rows.provisional(3n, { rows: "late" })).toThrow();
    expect(rows.visible((r) => r)).toBe("bc");
  });

  it("CALL-10 holds uncertain actions across a restore gap and requires fresh review on a proven miss", async () => {
    const store = new PendingEventsStore("d52", "principal", "tab", {
      read: () => undefined,
      write: () => {},
      update: () => {},
    });
    for (
      const [id, gen, kind] of [
        ["01", 1n, "unknowable"],
        [
          "02",
          2n,
          "fresh-gesture-required",
        ],
        ["03", undefined, "unknowable"],
        ["04", 0n, "fresh-gesture-required"],
      ] as const
    ) {
      store.track(
        {
          kind: "event",
          clientEventId: id,
          space: "aa",
          instance: "bb",
          handler: 1,
          arguments: bytes(),
          dependencies: [],
          createdAtMs: 100,
          sessionValues: bytes(0),
          evidence: bytes(),
        },
        "Grant",
        gen,
      );
      const result = await store.recover(
        id,
        () =>
          Promise.resolve({
            kind: "not-recorded",
            trimmedBeforeMs: 100n,
            ...(id === "04" ? {} : { generation: 3n, journalGapGen: 2n }),
          }),
      );
      expect(result?.kind).toBe(kind);
    }
  });
});
