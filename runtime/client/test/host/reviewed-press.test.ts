import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type Attribute,
  type Bytes,
  type Change,
  componentBindings,
  decodeClientMessage,
  encodeMessage,
  type EventArgument,
  type EventMessage,
  type EventOutcome,
  FrameReader,
  FrameWriter,
  type Reason,
  RowClientHost,
  type TemplateRegistration,
} from "../../src/mod.ts";
import type { RenderBatch, SubmitResult } from "../../src/host/core-codec.ts";
import type { RowTransportListener } from "../../src/host/transport.ts";
import { ReviewLabels, snapshotDigest } from "../../src/trusted/interaction.ts";
import type { DomElement } from "../../src/render/dom.ts";
import { testDom } from "../dom.ts";
import { binding, element, key, setHole, template } from "../fixtures.ts";

const none = new Uint8Array();
const plan = "a".repeat(64);
const row = "b".repeat(64);

/** Column of the text field, and of a text beside it. */
type Values = Record<number, string>;

const hex = (text: string) => new TextEncoder().encode(text).toHex();
const eventId = (n: number) => hex("event-" + n);

/** The labeled values of one row, as a first view or as a change of it. */
function rows(values: Values, label: number, change: boolean): Bytes {
  const w = new FrameWriter("payload");
  w.u32(change ? 1 : 0);
  if (change) w.u8(3);
  for (const n of [1, 1, 0, 2]) w.u32(n);
  w.u8(3);
  w.u32(0);
  w.blob(Uint8Array.of(label));
  w.u8(2);
  w.bytes(Uint8Array.fromHex(row));
  w.bool(true);
  w.u32(0);
  const fields = Object.entries(values);
  w.u32(fields.length);
  for (const [column, value] of fields) {
    w.u32(Number(column));
    w.bool(true);
    w.bool(false);
    w.bool(true);
    w.u8(4);
    w.text(value);
    for (const n of [1, 0, 0]) w.u32(n);
  }
  return w.finish();
}

/** Stands in for the browser globals that a direct press reaches. */
function browser(document: unknown) {
  class Localized {
    static readonly tag: string | undefined = undefined;
    static [Symbol.hasInstance](value: unknown) {
      return typeof value === "object" && value !== null &&
        "localName" in value &&
        (this.tag === undefined || value.localName === this.tag);
    }
  }
  class MouseInput extends Event {
    readonly button = 0;
    readonly detail: number;
    constructor(type: string, detail = 1) {
      super(type, { bubbles: true, cancelable: true });
      this.detail = detail;
    }
  }
  class PointerInput extends MouseInput {
    readonly isPrimary = true;
    readonly pointerId = 1;
    readonly pointerType = "mouse";
  }
  const values = {
    document,
    Element: Localized,
    HTMLButtonElement: class extends Localized {
      static override readonly tag = "button";
    },
    KeyboardEvent: class extends Event {},
    MouseEvent: MouseInput,
    PointerEvent: PointerInput,
    navigator: { userActivation: { isActive: true } },
  };
  const before = Object.keys(values).map((name) =>
    [name, Object.getOwnPropertyDescriptor(globalThis, name)] as const
  );
  for (const [name, value] of Object.entries(values)) {
    Object.defineProperty(globalThis, name, { configurable: true, value });
  }
  return {
    PointerInput,
    [Symbol.dispose]() {
      for (const [name, descriptor] of before) {
        if (descriptor) Object.defineProperty(globalThis, name, descriptor);
        else Reflect.deleteProperty(globalThis, name);
      }
    },
  };
}

/** An event as the browser marks one that a person made. */
function trusted(event: Event, target: DomElement): Event {
  return new Proxy(event, {
    get(source, name) {
      if (name === "isTrusted") return true;
      if (name === "eventPhase") return Event.AT_TARGET;
      if (name === "composedPath") return () => [target];
      const value = Reflect.get(source, name, source);
      return typeof value === "function" ? value.bind(source) : value;
    },
  });
}

/**
 * Mounts a page with a text field, a text beside it and a reviewed button that
 * discloses the given columns. The test decides what the core and the server
 * answer.
 */
async function page(
  discloses: readonly number[] = [0],
  reports: "change" | "input" = "input",
  inWorker = false,
) {
  const { document, root } = testDom();
  const globals = browser(document);
  const sent: EventMessage[] = [];
  const refusals: Reason[] = [];
  const errors: unknown[] = [];
  const made = new Map<string, number>();
  const frames = new Set<() => void>();
  let listener: RowTransportListener | undefined;
  let request = 0;
  let now = 1000;

  // The scripted core. A reply names its batch, which the codec looks up.
  const batches: (RenderBatch | SubmitResult)[] = [];
  const reply = (batch: RenderBatch | SubmitResult) => {
    const w = new FrameWriter();
    w.u8(0);
    w.u32(batches.push(batch) - 1);
    const bytes = w.finish();
    return inWorker ? Promise.resolve(bytes) : bytes;
  };
  const batch = (payload: Bytes) =>
    batches[new FrameReader(payload, "payload").u32()];
  const constant = (value: number): Attribute => ({ kind: "Constant", value });
  const edit = {
    ...binding(),
    arguments: new Map<number, EventArgument>([
      [0, { kind: "Payload", name: "value" }],
    ]),
  };
  let templates: TemplateRegistration[] = [{
    key: key(1, plan),
    definition: template({
      kind: "Fragment",
      children: [
        element("input", [], [["value", { kind: "Hole", hole: 0 }]], [
          [reports, edit],
        ]),
        element("b", [{ kind: "Hole", hole: 1 }]),
        element("button", [], [
          ["data-ui-pattern", constant(0)],
          ["data-ui-event-integrity", constant(0)],
          ["data-ui-action", constant(1)],
        ], [["click", {
          ...binding(),
          target: {
            kind: "Reviewed",
            handler: 1,
            node: 3,
            templateHash: row,
            discloses,
          },
        }]]),
      ],
    }, [{ kind: "ComponentProperty", property: "value" }, { kind: "Text" }]),
    constants: new Map([[0, "Letter"], [1, "Send"]]),
  }];
  let changes: Change[] = [{
    kind: "Mount",
    instance: 1,
    templateKey: key(1, plan),
    parent: { kind: "root" },
  }];
  const take = () => {
    const taken = { templates, changes };
    templates = [];
    changes = [];
    return taken;
  };
  /** What the core shows at once for the next events, before any answer. */
  const predictions: Change[][] = [];
  let events = 0;

  /** The gestures that the core has taken, in order. */
  const taken: unknown[] = [];

  /** Events that the next delivery shows as failed. */
  const failed = new Set<string>();

  const host = new RowClientHost({
    document,
    root,
    sessionId: hex("session"),
    transport: {
      welcome: {
        kind: "welcome",
        principal: "viewer",
        interaction: Uint8Array.of(1),
        expires: 1000n,
        retryWindowMs: 100n,
        token: none,
        renewalNonce: none,
        limits: { message: 100_000, window: 100, eventsPerSecond: 10 },
        serverSignature: none,
      },
      listen(next) {
        listener = next;
        next.connected(true);
        return () => {};
      },
      send(bytes) {
        const message = decodeClientMessage(bytes);
        if (message.kind === "event") sent.push(message);
        if (message.kind === "subscribe") request = message.requestId;
        return true;
      },
      close() {},
    },
    core: {
      deliver: () => reply({ changes: [] }),
      submit: (_bytes, createdAtMs) =>
        reply({
          subId: 1,
          event: {
            kind: "event",
            clientEventId: eventId(++events),
            space: plan,
            instance: row,
            handler: 1,
            arguments: none,
            sessionValues: none,
            createdAtMs,
            dependencies: [],
          },
          changes: [...take().changes, ...predictions.shift() ?? []],
        }),
      tick: () => reply(take()),
      unsubscribe: () => reply({ changes: [] }),
    },
    codec: {
      encodeGesture({ payload }) {
        taken.push(payload?.value ?? "press");
        return none;
      },
      decodeSubmit: batch,
      decodeChanges: batch,
      encodeDelivery: (bytes) => bytes,
      decodeDelivery(_payload, _ordinal, cancel) {
        for (const id of failed) {
          failed.delete(id);
          cancel?.(id);
        }
        return [plan];
      },
    },
    entryCounter: { count() {} },
    clock: { now: () => now },
    scheduler: {
      requestFrame(run) {
        frames.add(run);
        return () => frames.delete(run);
      },
      delay: () => () => {},
    },
    renderer: {
      components: { ...componentBindings, register: undefined },
      onRefused: ({ reason }) => refusals.push(reason),
    },
    onInvocation: made.set.bind(made),
    onError: (error) => errors.push(error),
    onRenderIssues: (issues) => issues.length && errors.push(issues),
  });
  host.subscribe({
    subId: 1,
    space: plan,
    instance: row,
    view: 1,
    window: { cursor: none, count: 50 },
    parameters: none,
    includeChanges: false,
  });

  /** Lets every reply of the core arrive. */
  const settled = () => new Promise<void>((resolve) => setTimeout(resolve));

  const labels = new ReviewLabels();
  let seq = 0n;
  const tables = { plans: none, identifiers: none, labels: none };
  const known = new Map<string, string>();
  /** The core sends a value to the page only when it changes. */
  const show = (values: Values) => {
    for (const [hole, value] of Object.entries(values)) {
      if (known.get(hole) === value) continue;
      known.set(hole, value);
      changes.push(setHole(1, Number(hole), value));
    }
  };
  const paint = () => {
    for (const run of frames) {
      frames.delete(run);
      run();
    }
  };
  /** Delivers the whole view, as at the start of a connection. */
  const first = (values: Values) => {
    const view = rows(values, 7, false);
    labels.apply(view, false);
    show(values);
    listener!.receive(encodeMessage({
      kind: "first",
      seq: ++seq,
      subId: 1,
      requestId: request,
      positions: { space: 10n, user: 1n },
      rows: view,
      supportRows: none,
      ...tables,
    }));
    paint();
  };
  first({ 0: "", 1: "$10" });
  await settled();
  paint();
  await settled();
  const [field] = root.elements("input");
  const [button] = root.elements("button");
  const [text] = root.elements("b");
  const pointer = (type: string, detail?: number) =>
    button.dispatch(trusted(new globals.PointerInput(type, detail), button));

  return {
    host,
    sent,
    taken,
    refusals,
    made,
    predictions,
    field,
    text,
    settled,
    paint,
    connected: (value: boolean) => listener!.connected(value),
    later: () => now += 1000,

    /** Types into the field. One that reports `input` does so at once. */
    type(value: string) {
      field.value = value;
      field.dispatch(new Event("input"));
    },

    /** Leaves the field, which then reports `change`. */
    leave: () => field.dispatch(new Event("change")),

    /** Presses the button, with what happens before the person lets go. */
    async press(meanwhile = () => {}) {
      pointer("pointerdown");
      meanwhile();
      pointer("click");
      await settled();
    },

    /** Delivers values and outcomes, and paints them unless told not to. */
    deliver(
      values: Values,
      outcomes: EventOutcome[] = [],
      { label = 7, painted = true } = {},
    ) {
      const change = Object.keys(values).length > 0;
      const delta = rows(values, label, true);
      if (change) labels.apply(delta, true);
      show(values);
      for (const { kind, clientEventId } of outcomes) {
        if (kind !== "committed") failed.add(clientEventId);
      }
      listener!.receive(encodeMessage({
        kind: "frame",
        seq: ++seq,
        deltas: change
          ? [{ subId: 1, positions: { space: 10n + seq, user: 1n }, delta }]
          : [],
        outcomes,
        ...tables,
      }));
      if (painted) paint();
    },

    /** Whether the evidence of an event covers exactly these texts. */
    signs(event: EventMessage | undefined, disclosed: Record<string, string>) {
      const bindings = labels.bindings({
        view: 1,
        template: 0,
        planHash: plan,
        columns: new Map(Object.keys(disclosed).map((n) => [n, Number(n)])),
        disclosed,
      }, "confirmed");
      return !!bindings && !!event?.evidence?.toHex().includes(
        snapshotDigest(bindings).toHex(),
      );
    },

    [Symbol.asyncDispose]: async () => {
      await host.close();
      globals[Symbol.dispose]();
      expect(errors).toEqual([]);
    },
  };
}

const committed = (n: number): EventOutcome => ({
  kind: "committed",
  clientEventId: eventId(n),
  generation: 1n,
  positions: { space: 1n },
  minted: [],
  result: { kind: "value", value: { kind: "unit" } },
});

const refused = (n: number): EventOutcome => ({
  kind: "refused",
  clientEventId: eventId(n),
  generation: 1n,
  reason: { class: "policy" },
});

describe("a press on a reviewed control", () => {
  it("is sent at once when the server holds what the control shows", async () => {
    await using f = await page([1]);
    await f.press();
    expect(f.sent).toHaveLength(1);
    expect(f.signs(f.sent[0], { 1: "$10" })).toBe(true);
    expect(f.refusals).toEqual([]);
  });

  it("waits for the answer to typed text, with the later letters", async () => {
    await using f = await page();
    f.type("Hello");
    await f.press();
    f.type("Hello!");
    expect(f.sent).toHaveLength(1);
    f.deliver({ 0: "Hello" }, [committed(1)]);
    expect(f.sent).toHaveLength(3);
    expect(f.signs(f.sent[1], { 0: "Hello" })).toBe(true);
    expect(f.sent[2].evidence).toBeUndefined();
    expect(f.field.value).toBe("Hello!");
    expect(f.refusals).toEqual([]);
  });

  it("waits in the same way for a core in a worker", async () => {
    await using f = await page([0], "input", true);
    f.type("Hello");
    await f.press();
    f.type("Hello!");
    await f.settled();
    expect(f.sent).toHaveLength(1);
    f.deliver({ 0: "Hello" }, [committed(1)]);
    f.type("Hello!!");
    await f.settled();
    expect(f.taken).toEqual(["Hello", "press", "Hello!", "Hello!!"]);
    expect(f.signs(f.sent[1], { 0: "Hello" })).toBe(true);
    expect(f.sent[2].evidence).toBeUndefined();
    expect(f.refusals).toEqual([]);
  });

  it("shows nothing that a waiting press would do", async () => {
    await using f = await page();
    f.type("Hello");
    f.predictions.push([setHole(1, 1, "Sent")]);
    await f.press();
    f.paint();
    expect(f.text.textContent).toBe("$10");
    f.deliver({ 0: "Hello" }, [committed(1)]);
    expect(f.text.textContent).toBe("Sent");
    expect(f.sent).toHaveLength(2);
  });

  it("is refused when another text took the place of the typed one", async () => {
    await using f = await page();
    f.type("Hello");
    await f.press();
    f.deliver({ 0: "Goodbye" }, [committed(1)]);
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toHaveLength(1);
    expect(f.field.value).toBe("Goodbye");
    await f.press();
    expect(f.signs(f.sent[1], { 0: "Goodbye" })).toBe(true);
  });

  for (const painted of [true, false]) {
    const when = painted ? "after" : "before";
    it(`shows what the core kept of a text when pressed ${when} its paint`, async () => {
      await using f = await page();
      f.type("Hello");
      f.deliver({ 0: "Hello" }, [committed(1)]);
      f.type("Hello ");
      f.deliver({ 0: "Hello" }, [committed(2)], { painted });
      await f.press();
      f.paint();
      expect(f.sent).toHaveLength(2);
      expect(f.refusals).toHaveLength(1);
      expect(f.field.value).toBe("Hello");
      await f.press();
      expect(f.signs(f.sent[2], { 0: "Hello" })).toBe(true);
      expect(f.refusals).toHaveLength(1);
    });
  }

  it("is refused without replacing a text that the server refused", async () => {
    await using f = await page();
    f.type("Hello");
    await f.press();
    f.deliver({}, [refused(1)]);
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toHaveLength(1);
    expect(f.field.value).toBe("Hello");
  });

  it("counts a text that the field reports only because of the press", async () => {
    await using f = await page([0], "change");
    f.type("Hello");
    await f.press(f.leave);
    f.deliver({ 0: "Hello" }, [committed(1)]);
    expect(f.sent).toHaveLength(2);
    expect(f.signs(f.sent[1], { 0: "Hello" })).toBe(true);
    expect(f.refusals).toEqual([]);
  });

  for (const predicted of [true, false]) {
    const by = predicted ? "the core's prediction" : "the server's answer";
    describe(`that makes a field report its text, with ${by}`, () => {
      it("is refused when that changes another disclosed value", async () => {
        await using f = await page([1], "change");
        if (predicted) f.predictions.push([setHole(1, 1, "$1000")]);
        f.type("2");
        await f.press(() => {
          f.leave();
          if (!predicted) {
            f.deliver({ 0: "2", 1: "$1000" }, [committed(1)]);
          }
        });
        expect(f.text.textContent).toBe("$1000");
        expect(f.sent).toHaveLength(1);
        expect(f.refusals).toHaveLength(1);
      });

      it("is refused when that changes the text", async () => {
        await using f = await page([0], "change");
        if (predicted) f.predictions.push([setHole(1, 0, "I pay 1000")]);
        f.type("I pay 10");
        await f.press(f.leave);
        f.deliver({ 0: "I pay 1000" }, [committed(1)]);
        expect(f.field.value).toBe("I pay 1000");
        expect(f.sent).toHaveLength(1);
        expect(f.refusals).toHaveLength(1);
      });
    });
  }

  it("does not disclose a text that the field has not reported", async () => {
    await using f = await page([0], "change");
    f.type("Do not pay");
    await f.press();
    expect(f.sent).toEqual([]);
    expect(f.refusals).toHaveLength(1);
    expect(f.field.value).toBe("Do not pay");
  });

  it("is refused when the label behind the same text changes", async () => {
    await using f = await page([0, 1]);
    f.type("Hello");
    await f.press();
    f.deliver({ 1: "$10" }, [], { label: 8 });
    f.deliver({ 0: "Hello" }, [committed(1)], { label: 8 });
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toHaveLength(1);
  });

  it("is refused when that label changes before the host takes the press", async () => {
    await using f = await page([1], "input", true);
    f.deliver({ 1: "$10" }, [], { label: 8 });
    await f.press();
    await f.settled();
    expect(f.sent).toEqual([]);
    expect(f.refusals).toHaveLength(1);
  });

  it("is refused when the connection breaks while it waits", async () => {
    await using f = await page();
    f.type("Hello");
    await f.press();
    f.connected(false);
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toHaveLength(1);
    expect(f.field.value).toBe("Hello");
  });

  it("ends without a message when the person leaves the view", async () => {
    await using f = await page();
    f.type("Hello");
    await f.press();
    f.host.unmount(1);
    f.paint();
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toEqual([]);
  });

  it("ends a second press without a message when the first removes the control", async () => {
    await using f = await page();
    f.type("Hello");
    await f.press();
    await f.press();
    f.predictions.push([{ kind: "Unmount", instance: 1 }]);
    f.deliver({ 0: "Hello" }, [committed(1)]);
    expect(f.sent).toHaveLength(2);
    expect(f.refusals).toEqual([]);
  });

  it("takes a second press that the first leaves possible", async () => {
    await using f = await page();
    f.type("Hello");
    await f.press();
    await f.press();
    f.deliver({ 0: "Hello" }, [committed(1)]);
    expect(f.sent).toHaveLength(3);
    expect(f.signs(f.sent[2], { 0: "Hello" })).toBe(true);
  });

  it("gives its event the time at which the person pressed", async () => {
    await using f = await page();
    f.type("Hello");
    await f.press();
    f.later();
    f.deliver({ 0: "Hello" }, [committed(1)]);
    expect([...f.made]).toEqual([[eventId(1), 1000], [eventId(2), 1000]]);
  });
});
