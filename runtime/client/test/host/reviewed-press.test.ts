import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";
import { forwardActivation } from "@commonfabric/ui-handles";

import {
  type Attribute,
  type Bytes,
  type Change,
  componentBindings,
  decodeClientMessage,
  decodeServerMessage,
  encodeMessage,
  type EventArgument,
  type EventMessage,
  type EventOutcome,
  FrameReader,
  FrameWriter,
  type Reason,
  type RenderEvent,
  RowClientHost,
  type TemplateNode,
  type TemplateRegistration,
} from "../../src/mod.ts";
import type { RenderBatch, SubmitResult } from "../../src/host/core-codec.ts";
import type { RowTransportListener } from "../../src/host/transport.ts";
import { KeptPlans } from "../../src/host/kept-plans.ts";
import { EngineSession } from "../../src/driver/engine.ts";
import { writePlanTable } from "../../src/protocol/plan-table.ts";
import { signedSocket } from "../session.fixture.ts";
import { readEnvelope } from "../../src/protocol/binary.ts";
import { ReviewLabels, snapshotDigest } from "../../src/trusted/interaction.ts";
import { gesturePayload } from "../../src/trusted/review.ts";
import { testDom, trusted } from "../dom.ts";
import {
  binding,
  element,
  key,
  listNode,
  setHole,
  template,
} from "../fixtures.ts";

const none = new Uint8Array();
const plan = "a".repeat(64);
const row = "b".repeat(64);

/** Key of a list row, as the server names it. */
const listRow = "c".repeat(64);
const list = { instance: 1, list: 0 };

/** Kind of the message with which the host ends the core's session. */
const endSession = 0x47;

/** Column of the text field, and of a text beside it. */
type Values = Record<number, string>;

const hex = (text: string) => new TextEncoder().encode(text).toHex();
const eventId = (n: number) => hex("event-" + n);

/**
 * The labeled values of one row, as a first view or as a change of it. They
 * belong to the view itself, or to a row of its list.
 */
function rows(
  values: Values,
  label: number,
  change: boolean,
  inList = false,
): Bytes {
  const w = new FrameWriter("payload");
  w.u32(change ? 1 : 0);
  if (change) w.u8(3);
  for (const n of [1, 1, inList ? listNode.windowId : 0, 2]) w.u32(n);
  w.u8(3);
  w.u32(0);
  w.blob(Uint8Array.of(label));
  w.u8(2);
  w.bytes(Uint8Array.fromHex(inList ? listRow : row));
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

/** What the evidence of a press says about the page that it was made on. */
function readEvidence(evidence: Bytes) {
  const r = new FrameReader(evidence, "payload");
  r.u8();
  const time = Number(r.u64());
  r.u8();
  r.bytes(32);
  r.u32();
  r.blob();
  r.blob();
  const owningRow = r.blob().toHex();
  const positions = new FrameReader(r.blob(), "payload");
  return {
    time,
    owningRow,
    positions: { space: positions.u64(), user: positions.u64() },
    seq: r.u64(),
    digest: r.bytes(32).toHex(),
  };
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
  class KeyInput extends Event {
    readonly key = "Enter";
    readonly repeat = false;
    readonly isComposing = false;
  }
  const values = {
    document,
    Element: Localized,
    HTMLButtonElement: class extends Localized {
      static override readonly tag = "button";
    },
    HTMLInputElement: class extends Localized {
      static override readonly tag = "input";
    },
    KeyboardEvent: KeyInput,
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
    KeyInput,
    PointerInput,
    [Symbol.dispose]() {
      for (const [name, descriptor] of before) {
        if (descriptor) Object.defineProperty(globalThis, name, descriptor);
        else Reflect.deleteProperty(globalThis, name);
      }
    },
  };
}

/** One delivery of the view. */
interface Held {
  readonly seq: bigint;
  readonly positions: { readonly space: bigint; readonly user: bigint };
}

interface PageOptions {
  /** The core answers later. */
  readonly inWorker?: boolean;

  /** A trusted surface confirms each press, at once or in the test's time. */
  readonly confirmed?: boolean | "later";

  /**
   * The page is that of the shell and has a reviewed form. The shell confirms
   * the form's `submit`, and takes a press of the button without that.
   */
  readonly withForm?: boolean;

  /** The core works out the event of a press while its dialog is open. */
  readonly prepares?: boolean;

  /** The page also has a list, whose rows have two reviewed buttons. */
  readonly withList?: boolean;

  /** The handler of the field writes to another space than the page's. */
  readonly elsewhere?: boolean;

  /** The page also has a field that names what stands beside the first one. */
  readonly withName?: boolean;

  /** The page also has a message input that names the same text. */
  readonly withMessage?: boolean;

  /** Until its answer, a press of the button shows the text of the field. */
  readonly withPending?: boolean;

  /**
   * The page draws the server's changes with this price, and the core keeps the
   * delivery until the test calls `render()`. The delivery holds "$10".
   */
  readonly drawn?: string;

  /** The price in the page's URL, which the page keeps in step with its own. */
  readonly linked?: string;

  /** Reads the first delivery as a session does, before the host gets it. */
  readonly receive?: (first: Bytes) => Bytes;

  /** The table of plans in the first delivery. */
  readonly plans?: Bytes;
}

/**
 * Mounts a page with a text field, a text beside it and a reviewed button that
 * discloses the given columns. The test decides what the core and the server
 * answer.
 */
async function page(
  discloses: readonly number[] = [0],
  reports: "change" | "input" = "input",
  {
    inWorker,
    confirmed,
    withForm,
    prepares,
    withList,
    elsewhere,
    withName,
    withMessage,
    withPending,
    drawn,
    linked,
    receive = (first) => first,
    plans = none,
  }: PageOptions = {},
) {
  const { document, root } = testDom();
  const globals = browser(confirmed && !withForm ? undefined : document);

  /** What the trusted surface showed for each press. */
  const confirmations: Record<string, unknown>[] = [];

  /** What ends each of the open confirmations that the test answers. */
  const dialogs: { confirm(): void; cancel(): void }[] = [];
  const sent: EventMessage[] = [];
  const refusals: Reason[] = [];
  const errors: unknown[] = [];
  const made = new Map<string, number>();

  /** How many pages old the oldest waiting gesture was at each paint. */
  const waited: number[] = [];

  /** How many pages old each gesture was when the core got it. */
  const overtaken: number[] = [];
  const frames = new Set<() => void>();

  /** What the page does 150 ms after a press, as long as it waits. */
  const signs = new Set<() => void>();
  let listener: RowTransportListener | undefined;
  let request = 0;
  let now = 1000;

  // The scripted core. A reply names its batch, which the codec looks up.
  const batches: (RenderBatch | SubmitResult)[] = [];
  const reply = (batch?: RenderBatch | SubmitResult) => {
    const w = new FrameWriter();
    w.u8(0);
    if (batch) w.u32(batches.push(batch) - 1);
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
  const surface: [string, Attribute][] = [
    ["data-ui-pattern", constant(0)],
    ["data-ui-event-integrity", constant(0)],
    ["data-ui-action", constant(1)],
  ];
  const target = (node: number, discloses: readonly number[]) =>
    ({
      kind: "Reviewed",
      handler: 1,
      node,
      templateHash: row,
      discloses,
    }) as const;
  const reviewed = (
    node: number,
    holes: readonly number[],
    attributes: [string, Attribute][] = [],
  ) =>
    element("button", [], [...surface, ...attributes], [
      ["click", { ...binding(), target: target(node, holes) }],
    ]);
  const name: TemplateNode = {
    kind: "Component",
    component: "cf-input",
    properties: new Map(surface),
    events: new Map([["cf-submit", { ...edit, target: target(7, [1]) }]]),
    children: [],
  };
  const message: TemplateNode = {
    kind: "Component",
    component: "cf-message-input",
    properties: new Map(surface),
    events: new Map([["cf-send", {
      ...binding(),
      arguments: new Map<number, EventArgument>([
        [0, { kind: "Payload", name: "message" }],
      ]),
      target: target(8, [1]),
    }]]),
    children: [],
  };
  const parameter: TemplateNode = {
    kind: "Component",
    component: "cf-url-param",
    properties: new Map<string, Attribute>([
      ["name", constant(2)],
      ["value", { kind: "Hole", hole: 1 }],
    ]),
    events: new Map([["cf-change", {
      ...binding(),
      arguments: new Map<number, EventArgument>([
        [0, { kind: "Payload", name: "value" }],
      ]),
      prediction: { kind: "SessionLocal" },
    }]]),
    children: [],
  };
  const constants = new Map([[0, "Letter"], [1, "Send"], [2, "price"]]);
  const screen: TemplateRegistration[] = [{
    key: key(1, plan),
    definition: template({
      kind: "Fragment",
      children: [
        element("input", [], [["value", { kind: "Hole", hole: 0 }]], [
          [reports, edit],
        ]),
        element("b", [{ kind: "Hole", hole: 1 }]),
        reviewed(
          3,
          discloses,
          withPending
            ? [["data-pending-group", constant(0)], ["data-pending-text", {
              kind: "Hole",
              hole: 2,
            }]]
            : [],
        ),
        ...withPending
          ? [element("span", [], [["data-pending-output", constant(0)]])]
          : [],
        ...withForm
          ? [
            element("form", [], surface, [
              ["submit", { ...binding(), target: target(9, discloses) }],
            ]),
          ]
          : [],
        ...withList ? [listNode] : [],
        ...withName ? [name] : [],
        ...withMessage ? [message] : [],
        ...linked ? [parameter] : [],
      ],
    }, [
      { kind: "ComponentProperty", property: "value" },
      { kind: "Text" },
      { kind: "Attribute" },
    ]),
    constants,
  }, {
    key: key(2, plan),
    definition: template({
      kind: "Fragment",
      children: [
        element("i", [{ kind: "Hole", hole: 0 }]),
        reviewed(5, [0]),
        reviewed(6, [0]),
      ],
    }, [{ kind: "Text" }]),
    constants,
  }];
  const mount: Change = {
    kind: "Mount",
    instance: 1,
    templateKey: key(1, plan),
    parent: { kind: "root", subId: 1 },
  };
  let templates = screen;
  let changes: Change[] = [
    mount,
    ...withPending ? [setHole(1, 2, "")] : [],
  ];

  /** Lets a core that keeps the first delivery take it. */
  const worker = Promise.withResolvers<void>();
  const take = () => {
    const taken = { templates, changes };
    templates = [];
    changes = [];
    return taken;
  };
  /** What the core shows at once for the next events, before any answer. */
  const predictions: Change[][] = [];
  let events = 0;

  /** Keeps the core's replies to gestures back. */
  let replies: Promise<void> | undefined;

  /** The gestures that the core has taken, in order. */
  const taken: unknown[] = [];

  /** The tables of plans that the core has been given. */
  const given: Bytes[] = [];

  /**
   * The type of each event that passed `submit()`, and whether its element was
   * still shown when its turn came. An event of a person has no such answer.
   */
  const submitted: { type: string; shown?: boolean }[] = [];

  /** Overrides `submit()`, as the page does that shows a history of actions. */
  class ObservedHost extends RowClientHost {
    override submit(
      event: RenderEvent,
      evidence?: Bytes,
      current?: () => boolean,
    ) {
      const seen: typeof submitted[number] = { type: event.eventType };
      submitted.push(seen);
      super.submit(
        event,
        evidence,
        current && (() => seen.shown = current()),
      );
    }
  }

  /** Events that the next delivery shows as failed. */
  const failed = new Set<string>();

  /** The newest delivery of the view when each event was sent. */
  const heldAt = new Map<string, Held>();
  let held: Held = { seq: 0n, positions: told };

  const tick = (_now: number, behind = 0) => {
    waited.push(behind);
    return reply(take());
  };

  const deliver = (bytes: Bytes) => {
    if (readEnvelope(bytes).kind === 4) {
      const message = decodeServerMessage(bytes);
      if (message.kind === "first") given.push(message.plans);
    }
    // A new session has no values of its own to return.
    const taken = reply(
      readEnvelope(bytes).kind === endSession ? undefined : { changes: [] },
    );
    return drawn ? worker.promise.then(() => taken) : taken;
  };

  const host = new ObservedHost({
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
        if (message.kind === "event") {
          sent.push(message);
          heldAt.set(message.clientEventId, held);
        }
        if (message.kind === "subscribe") request = message.requestId;
        return true;
      },
      close() {},
    },
    core: {
      deliver,
      deliverAndTick: inWorker
        ? async function (bytes, now, behind) {
          return [
            await deliver(bytes),
            await tick(now, behind),
          ];
        }
        : undefined,
      canPrepare: () => !!prepares,
      submit(_bytes, createdAtMs, mode, dispatched) {
        const event: EventMessage = {
          kind: "event",
          clientEventId: eventId(events + 1),
          statement: new Uint8Array(25),
          space: elsewhere ? row : plan,
          instance: row,
          handler: 1,
          arguments: none,
          sessionValues: none,
          createdAtMs,
          dependencies: [],
        };
        if (mode === "prepare") return reply({ subId: 1, event, changes: [] });
        events++;
        if (prepares) dispatched?.();
        const made = reply({
          subId: 1,
          event,
          changes: [...take().changes, ...predictions.shift() ?? []],
        });
        return replies ? replies.then(() => made) : made;
      },
      tick,
      unsubscribe: () => reply({ changes: [] }),
    },
    codec: {
      encodeGesture({ payload }, behind = 0) {
        overtaken.push(behind);
        taken.push(payload?.value ?? payload?.message ?? "press");
        return none;
      },
      encodeLocate: () => none,
      decodeLocate: () => [],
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
      delay(run, ms) {
        if (ms === 150) {
          signs.add(run);
          return () => signs.delete(run);
        }
        // Nothing that these tests expect waits for a real delay.
        const timer = ms ? undefined : setTimeout(run);
        return () => clearTimeout(timer);
      },
    },
    renderer: {
      components: { ...componentBindings, register: undefined },
      urlParameters: { read: () => linked, write() {} },
      onRefused: ({ reason }) => refusals.push(reason),
    },
    ...confirmed
      ? {
        confirmReview(review) {
          confirmations.push(review.disclosed_bindings);
          const proof = {
            payload: gesturePayload(review, {}, now),
            key: none,
            signature: none,
          };
          if (confirmed !== "later") return Promise.resolve(proof);
          const { promise, resolve, reject } = Promise.withResolvers<
            typeof proof
          >();
          dialogs.push({
            confirm: () => resolve(proof),
            cancel: () => reject(new Error("Canceled")),
          });
          return promise;
        },
      }
      : {},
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
    held = { ...held, seq: ++seq };
    let list: Bytes | undefined;
    const drawing = seq === 1n ? drawn : undefined;
    show(drawing ? { ...values, 1: drawing } : values);
    if (drawing) {
      const w = new FrameWriter("payload");
      w.u32(batches.push(take()) - 1);
      list = w.finish();
    }
    listener!.receive(receive(encodeMessage({
      kind: "first",
      changes: list,
      seq,
      subId: 1,
      requestId: request,
      positions: held.positions,
      rows: view,
      supportRows: none,
      ...tables,
      plans,
    })));
    paint();
  };
  first({ 0: "", 1: "$10" });
  await settled();
  paint();
  await settled();
  const [field] = root.elements("input");
  const pointer = (type: string, target: typeof field, detail?: number) =>
    target.dispatch(trusted(new globals.PointerInput(type, detail), target));

  return {
    host,
    sent,
    taken,
    given,
    submitted,
    refusals,
    made,
    waited,
    overtaken,
    predictions,
    confirmations,
    dialogs,
    change: (next: Change) => changes.push(next),

    /** Lets the next event show a new row, under a key of the core's own. */
    addRow(text: string) {
      predictions.push([
        {
          kind: "Mount",
          instance: 2,
          templateKey: key(2, plan),
          parent: { kind: "list-item", list },
        },
        { kind: "ListInsert", list, key: "draft", item: 2 },
        setHole(2, 0, text),
      ]);
    },

    field,
    get text() {
      return root.elements("b")[0];
    },
    settled,
    paint,

    /**
     * Has the core take the first delivery. It renders the same screen as the
     * server, or replaces it with the values that were delivered.
     */
    async render(replaces = false) {
      if (replaces) {
        known.clear();
        templates = screen;
        changes = [{ kind: "Unmount", instance: 0 }, mount];
        show({ 0: "", 1: "$10" });
        changes.push({ kind: "Baseline" });
      }
      worker.resolve();
      await settled();
      paint();
      await settled();
    },

    /** Enters a message as the component sends it, or returns that it cannot. */
    async send(text: string) {
      const [target] = root.elements("cf-message-input");
      Object.assign(target, { matches: () => false });
      const down = new globals.KeyInput("keydown", {
        bubbles: true,
        cancelable: true,
      });
      target.dispatch(trusted(down, target));
      if (down.defaultPrevented) return false;
      const component = Object.assign(new EventTarget(), {
        dispatchEvent: (event: Event) => target.dispatch(event),
      });
      const send = new CustomEvent("cf-send", { detail: { message: text } });
      Object.defineProperty(send, "currentTarget", { value: component });
      forwardActivation(component, trusted(down, component), send);
      await settled();
      return true;
    },
    connected: (value: boolean) => listener!.connected(value),

    /** Gets the view again on a new connection. */
    async reconnect(values: Values) {
      listener!.connected(true);
      await settled();
      seq = 0n;
      first(values);
      await settled();
    },
    later: () => now += 1000,

    /** Whether a button has the sign of a press that waits, 150 ms later. */
    marked(index = 0) {
      for (const run of signs) if (signs.delete(run)) run();
      return root.elements("button")[index].getAttribute("aria-busy") ===
        "true";
    },

    /** What the page shows of a press that has no answer yet. */
    get pending() {
      const [output] = root.elements("span");
      return output.getAttribute("aria-busy") === "true"
        ? output.textContent
        : undefined;
    },

    /** Types into the field. One that reports `input` does so at once. */
    type(value: string) {
      field.value = value;
      field.dispatch(new Event("input"));
    },

    /** Makes a gesture that has nothing to do with the field. */
    unrelated() {
      host.submit({
        instance: 1,
        subId: 1,
        bindingIndex: 0,
        eventType: "click",
        handles: {},
        payload: { value: "Unrelated" },
      });
    },

    /** Leaves the field, which then reports `change`. */
    leave: () => field.dispatch(new Event("change")),

    /** Enters a name, which is the input of a press that shows the old one. */
    async enter(value: string, restore?: () => void) {
      const [target] = root.elements("cf-input");
      const component = Object.assign(new EventTarget(), {
        dispatchEvent: (event: Event) => target.dispatch(event),
      });
      const down = Object.assign(new Event("keydown", { cancelable: true }), {
        key: "Enter",
        repeat: false,
        isComposing: false,
      });
      const submit = new CustomEvent("cf-submit", {
        detail: { value, restore },
      });
      Object.defineProperty(submit, "currentTarget", { value: component });
      forwardActivation(component, trusted(down, component), submit);
      await settled();
    },

    /**
     * Presses the button, or a later one of the page, with what happens before
     * the person lets go.
     */
    async press(meanwhile: () => void | Promise<void> = () => {}, index = 0) {
      const target = root.elements("button")[index];
      pointer("pointerdown", target);
      const done = meanwhile();
      if (done) await done;
      pointer("click", target);
      await settled();
    },

    /** Keeps the core's replies to gestures back until the result is called. */
    holdReplies() {
      const { promise, resolve } = Promise.withResolvers<void>();
      replies = promise;
      return () => {
        replies = undefined;
        resolve();
      };
    },

    /** Submits the reviewed form, as its button or Enter in a field does. */
    async submitForm() {
      const [form] = root.elements("form");
      form.dispatch(trusted(new Event("submit", { cancelable: true }), form));
      await settled();
    },

    /** Delivers values and outcomes, and paints them unless told not to. */
    deliver(
      values: Values,
      outcomes: EventOutcome[] = [],
      { label = 7, painted = true, inList = false } = {},
    ) {
      const change = Object.keys(values).length > 0;
      const delta = rows(values, label, true, inList);
      if (change) labels.apply(delta, true);
      if (!inList) show(values);
      seq++;
      if (change) held = { seq, positions: told };
      for (const { kind, clientEventId } of outcomes) {
        if (kind !== "committed") failed.add(clientEventId);
      }
      listener!.receive(encodeMessage({
        kind: "frame",
        seq,
        deltas: change ? [{ subId: 1, positions: held.positions, delta }] : [],
        outcomes,
        ...tables,
      }));
      if (painted) paint();
    },

    /** Delivers what an event left in the tab, whose rows follow later. */
    deliverTabValues(outcomes: EventOutcome[] = [], tag = 4) {
      const w = new FrameWriter("payload");
      w.u32(1);
      w.u8(tag);
      w.blob(none);
      held = { seq: ++seq, positions: { ...told } };
      listener!.receive(encodeMessage({
        kind: "frame",
        seq,
        deltas: [{
          subId: 1,
          positions: held.positions,
          delta: w.finish(),
        }],
        outcomes,
        ...tables,
      }));
      paint();
    },

    /**
     * Expects the evidence of an event to cover exactly these texts, as the
     * newest delivery held them when the event was sent.
     */
    expectSigned(
      event: EventMessage | undefined,
      disclosed: Record<string, string>,
      { time = 1000, inList = false } = {},
    ) {
      const bindings = labels.bindings({
        view: 1,
        template: inList ? listNode.windowId : 0,
        owningRow: inList ? listRow : undefined,
        planHash: plan,
        columns: new Map(Object.keys(disclosed).map((n) => [n, Number(n)])),
        disclosed,
      }, "confirmed");
      if (!bindings || !event?.evidence) throw new Error("Nothing is signed");
      expect(readEvidence(event.evidence)).toEqual({
        time,
        owningRow: inList ? listRow : row,
        ...heldAt.get(event.clientEventId),
        digest: snapshotDigest(bindings).toHex(),
      });
    },

    [Symbol.asyncDispose]: async () => {
      await host.close();
      globals[Symbol.dispose]();
      expect(errors).toEqual([]);
    },
  };
}

/** What the server tells every client in place of a position (CLIENT-15). */
const told = { space: 2n ** 53n - 1n, user: 2n ** 53n - 1n };

/** The outcome of an event that the server committed. */
const committed = (n: number): EventOutcome => ({
  kind: "committed",
  clientEventId: eventId(n),
  generation: 1n,
  positions: told,
  minted: [],
  result: { kind: "value", value: { kind: "unit" } },
});

const refused = (n: number): EventOutcome => ({
  kind: "refused",
  clientEventId: eventId(n),
  generation: 1n,
  reason: { class: "label" },
});

describe("a press on a reviewed control", () => {
  it("is sent at once when the server holds what the control shows", async () => {
    await using f = await page([1]);
    await f.press();
    expect(f.sent).toHaveLength(1);
    f.expectSigned(f.sent[0], { 1: "$10" });
    expect(f.refusals).toEqual([]);
  });

  it("shows the newer value after a refusal when the person restored the text", async () => {
    await using f = await page([0], "change");
    f.deliver({ 0: "mine" });
    f.type("mine!");
    f.type("mine");
    f.deliver({ 0: "theirs" });
    await f.press();
    expect(f.sent).toEqual([]);
    expect(f.refusals).toHaveLength(1);
    expect(f.field.value).toBe("theirs");
    await f.press();
    f.expectSigned(f.sent[0], { 0: "theirs" });
  });

  it("waits for the answer to a text that the person restored", async () => {
    await using f = await page([0], "change");
    f.predictions.push([setHole(1, 0, "Hello")]);
    f.type("Hello");
    f.leave();
    await f.settled();
    f.type("Hello!");
    f.type("Hello");
    await f.press();
    expect(f.sent).toHaveLength(1);
    f.deliver({ 0: "Hello" }, [committed(1)]);
    expect(f.sent).toHaveLength(2);
    f.expectSigned(f.sent[1], { 0: "Hello" });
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
    f.expectSigned(f.sent[1], { 0: "Hello" });
    expect(f.sent[2].evidence).toBeUndefined();
    expect(f.field.value).toBe("Hello!");
    expect(f.refusals).toEqual([]);
  });

  it("tells a core in a worker how old it is at each paint", async () => {
    await using f = await page([0], "input", { inWorker: true });
    f.type("Hello");
    await f.press();
    // Other changes give the page a new number before the answer arrives. The
    // core gets and paints each one in a single call while no frame is due.
    for (const price of ["$11", "$12"]) {
      f.paint();
      f.waited.length = 0;
      f.change({ kind: "Baseline" });
      f.deliver({ 1: price });
      await f.settled();
      expect(f.waited).toEqual([price === "$11" ? 0 : 1]);
    }
    f.deliver({ 0: "Hello" }, [committed(1)]);
    await f.settled();
    await f.settled();
    expect(f.waited).not.toContain(0);
    expect(f.sent).toHaveLength(2);
    expect(f.refusals).toEqual([]);
  });

  it("sends the values of the page that has the typed text", async () => {
    await using f = await page([0]);
    f.type("Hello");
    await f.press();
    expect(f.sent).toHaveLength(1);
    // The typed text also changes what the button passes to its handler.
    f.change({ kind: "Baseline" });
    f.deliver({ 0: "Hello" }, [committed(1)]);
    f.paint();
    await f.settled();
    expect(f.sent).toHaveLength(2);
    expect(f.overtaken).toEqual([0, 0]);
    expect(f.refusals).toEqual([]);
  });

  it("waits in the same way for a core in a worker", async () => {
    await using f = await page([0], "input", { inWorker: true });
    f.type("Hello");
    await f.press();
    f.type("Hello!");
    await f.settled();
    expect(f.sent).toHaveLength(1);
    f.deliver({ 0: "Hello" }, [committed(1)]);
    await f.settled();
    await f.settled();
    expect(f.sent).toHaveLength(3);
    f.type("Hello!!");
    await f.settled();
    expect(f.taken).toEqual(["Hello", "press", "Hello!", "Hello!!"]);
    f.expectSigned(f.sent[1], { 0: "Hello" });
    expect(f.sent[2].evidence).toBeUndefined();
    expect(f.refusals).toEqual([]);
  });

  for (const inWorker of [false, true]) {
    const where = inWorker ? " with a core in a worker" : "";
    it(`marks the button until the answer${where}`, async () => {
      await using f = await page([0], "input", { inWorker });
      f.type("Hello");
      await f.press();
      expect(f.sent).toHaveLength(1);
      expect(f.marked()).toBe(true);
      f.deliver({ 0: "Hello" }, [committed(1)]);
      await f.settled();
      await f.settled();
      expect(f.sent).toHaveLength(2);
      expect(f.marked()).toBe(true);
      f.deliver({}, [committed(2)]);
      await f.settled();
      expect(f.marked()).toBe(false);
    });

    it(`ends the sign of a press that it refuses${where}`, async () => {
      await using f = await page([0], "input", { inWorker });
      f.type("Hello");
      await f.press();
      expect(f.marked()).toBe(true);
      // The page has to paint this before it can refuse the press.
      f.deliver({ 1: "$20" }, [], { painted: false });
      f.connected(false);
      await f.settled();
      await f.settled();
      expect(f.refusals).toHaveLength(1);
      expect(f.marked()).toBe(false);
    });
  }

  it("marks the button of a gesture that waits behind another", async () => {
    await using f = await page([0], "input", { withList: true });
    f.addRow("Bread");
    f.unrelated();
    f.deliver({}, [committed(1)]);
    f.type("Hello");
    await f.press();
    await f.press(undefined, 1);
    expect(f.sent).toHaveLength(2);
    expect([f.marked(0), f.marked(1)]).toEqual([true, true]);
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

  for (const drawn of [undefined, "$10"]) {
    const what = drawn ? "the server's drawing" : "a slow worker";
    it(`shows the text typed just before it on ${what}`, async () => {
      await using f = await page([1], "input", {
        inWorker: true,
        withPending: true,
        drawn,
      });
      f.predictions.push([setHole(1, 0, "Hello"), setHole(1, 2, "Hello")]);
      f.type("Hello");
      await f.press();
      if (drawn) {
        expect(f.pending).toBeUndefined();
        await f.render();
      }
      expect(f.taken).toEqual(["Hello", "press"]);
      expect(f.sent).toHaveLength(2);
      expect(f.pending).toBe("Hello");
      f.type("Next");
      await f.settled();
      expect(f.pending).toBe("Hello");
      f.deliver({}, [committed(1), committed(2)]);
      await f.settled();
      expect(f.pending).toBeUndefined();
    });
  }

  it("is refused when another text took the place of the typed one", async () => {
    await using f = await page();
    f.type("Hello");
    await f.press();
    f.deliver({ 0: "Goodbye" }, [committed(1)]);
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toHaveLength(1);
    expect(f.field.value).toBe("Goodbye");
    await f.press();
    f.expectSigned(f.sent[1], { 0: "Goodbye" });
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
      f.expectSigned(f.sent[2], { 0: "Hello" });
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
    f.expectSigned(f.sent[1], { 0: "Hello" });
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
    await using f = await page([1], "input", { inWorker: true });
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

  it("gives a sent text back when the connection breaks while it waits", async () => {
    await using f = await page([0], "input", { withName: true });
    f.type("Hello");
    f.predictions.push([setHole(1, 1, "$20")]);
    f.unrelated();
    f.paint();
    let restored = 0;
    await f.enter("New", () => restored++);
    expect(restored).toBe(0);
    f.connected(false);
    expect(f.sent).toHaveLength(2);
    expect(f.refusals).toHaveLength(1);
    expect(restored).toBe(1);
  });

  it("gives no text back to a view that ends while it waits", async () => {
    await using f = await page([0], "input", { withName: true });
    f.type("Hello");
    f.predictions.push([setHole(1, 1, "$20")]);
    f.unrelated();
    f.paint();
    let restored = 0;
    await f.enter("New", () => restored++);
    f.host.unmount(1);
    f.paint();
    expect(f.sent).toHaveLength(2);
    expect(f.refusals).toEqual([]);
    expect(restored).toBe(0);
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

  for (const typed of [true, false]) {
    const first = typed ? "waited itself" : "was sent at once";
    describe(`made again before the first one's answer, when that ${first}`, () => {
      /** Presses twice, and returns the number of the first press's event. */
      async function twice(f: Awaited<ReturnType<typeof page>>) {
        if (typed) f.type("Hello");
        await f.press();
        await f.press();
        if (typed) f.deliver({ 0: "Hello" }, [committed(1)]);
        return typed ? 2 : 1;
      }
      const shown = { 0: typed ? "Hello" : "" };

      it("is sent once the answer leaves it possible", async () => {
        await using f = await page();
        const n = await twice(f);
        expect(f.sent).toHaveLength(n);
        f.deliver({ 1: "$10" }, [committed(n)]);
        expect(f.sent).toHaveLength(n + 1);
        f.expectSigned(f.sent[n], shown);
      });

      it("ends without a message when the first changed what it shows", async () => {
        await using f = await page();
        const n = await twice(f);
        f.deliver({ 0: "Another" }, [committed(n)]);
        expect(f.sent).toHaveLength(n);
        expect(f.refusals).toEqual([]);
        await f.press();
        f.expectSigned(f.sent[n], { 0: "Another" });
      });

      it("ends the third in the same way", async () => {
        await using f = await page();
        const n = await twice(f);
        await f.press();
        f.deliver({ 0: "Another" }, [committed(n)]);
        expect(f.sent).toHaveLength(n);
        expect(f.refusals).toEqual([]);
      });

      it("is sent at once after another gesture between the two", async () => {
        await using f = await page();
        if (typed) f.type("Hello");
        await f.press();
        f.unrelated();
        await f.press();
        if (typed) f.deliver({ 0: "Hello" }, [committed(1)]);
        const n = typed ? 4 : 3;
        expect(f.sent).toHaveLength(n);
        f.expectSigned(f.sent[n - 1], shown);
      });

      it("is refused when the connection breaks before the answer", async () => {
        await using f = await page();
        const n = await twice(f);
        f.type("Later");
        const before = f.taken.length;
        f.connected(false);
        expect(f.sent).toHaveLength(n);
        expect(f.refusals).toHaveLength(1);
        expect(f.taken.slice(before)).toEqual(["Later"]);
      });
    });
  }

  it("waits for a first one that the worker has yet to answer", async () => {
    await using f = await page([0], "input", { inWorker: true });
    await Promise.all([f.press(), f.press()]);
    f.paint();
    await f.settled();
    f.paint();
    await f.settled();
    expect(f.sent).toHaveLength(1);
    f.deliver({ 0: "Another" }, [committed(1)]);
    f.paint();
    await f.settled();
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toEqual([]);
  });

  it("ends without a message after a first one that the server refused", async () => {
    await using f = await page([1]);
    await f.press();
    await f.press();
    f.deliver({ 1: "$20" }, [refused(1)]);
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toEqual([]);
  });

  it("keeps the server fault of the first press", async () => {
    await using f = await page([1]);
    await f.press();
    await f.press();
    f.deliver({ 1: "$20" }, [
      { kind: "fault", clientEventId: eventId(1), generation: 1n },
    ]);
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toEqual([]);
  });

  it("is refused when the server did not disclose the first outcome", async () => {
    await using f = await page([1]);
    await f.press();
    await f.press();
    f.deliver({ 1: "$20" }, [
      { kind: "undisclosed", clientEventId: eventId(1), generation: 1n },
    ]);
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toHaveLength(1);
  });

  it("does not wait for an earlier one that showed something else", async () => {
    await using f = await page([1]);
    await f.press();
    f.deliver({ 1: "$20" });
    await f.press();
    expect(f.sent).toHaveLength(2);
    f.expectSigned(f.sent[1], { 1: "$20" });
  });

  it("does not wait for an earlier one with another input", async () => {
    await using f = await page([0], "input", { withName: true });
    await f.enter("New");
    await f.enter("Newer");
    expect(f.sent).toHaveLength(2);
    f.expectSigned(f.sent[1], { 1: "$10" });
  });

  it("follows that one when both waited", async () => {
    await using f = await page([0], "input", { withName: true });
    f.type("Hello");
    f.predictions.push([setHole(1, 1, "$20")]);
    f.unrelated();
    f.paint();
    await f.enter("New");
    await f.enter("Newer");
    expect(f.sent).toHaveLength(2);
    f.deliver({ 1: "$20" }, [committed(1), committed(2)]);
    expect(f.sent).toHaveLength(4);
    f.expectSigned(f.sent[2], { 1: "$20" });
    f.expectSigned(f.sent[3], { 1: "$20" });
  });

  it("ends without a message after an earlier one with the same input", async () => {
    await using f = await page([0], "input", { withName: true });
    await f.enter("New");
    await f.enter("New");
    f.deliver({ 1: "New" }, [committed(1)]);
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toEqual([]);
  });

  it("waits for another value beside a text that is confirmed", async () => {
    await using f = await page([0, 1]);
    f.type("Pay");
    f.deliver({ 0: "Pay" }, [committed(1)]);
    f.type("Pay ");
    f.type("Pay");
    f.deliver({}, [committed(2), committed(3)]);
    f.predictions.push([setHole(1, 1, "$20")]);
    f.unrelated();
    f.paint();
    await f.press();
    expect(f.sent).toHaveLength(4);
    expect(f.refusals).toEqual([]);
    f.deliver({ 1: "$20" }, [committed(4)]);
    expect(f.refusals).toEqual([]);
    f.expectSigned(f.sent[4], { 0: "Pay", 1: "$20" });
  });

  it("does not wait for those of other controls with the same text", async () => {
    await using f = await page([0], "input", { withList: true });
    f.addRow("Bob");
    f.type("Bob");
    f.deliver({ 0: "Bob" }, [committed(1)]);
    f.change({ kind: "Rekey", list, from: "draft", to: listRow });
    f.deliver({ 0: "Bob" }, [], { inList: true });
    await f.press();
    await f.press(undefined, 2);
    await f.press(undefined, 1);
    f.expectSigned(f.sent[1], { 0: "Bob" });
    f.expectSigned(f.sent[2], { 0: "Bob" }, { inList: true });
    f.expectSigned(f.sent[3], { 0: "Bob" }, { inList: true });
  });

  it("goes before a letter that the core had yet to take", async () => {
    await using f = await page([0], "input", { inWorker: true });
    f.type("Hello");
    await f.press();
    f.deliver({ 0: "Hello" }, [committed(1)]);
    f.type("Hello!");
    for (let i = 0; i < 3; i++) {
      await f.settled();
      f.paint();
    }
    await f.settled();
    expect(f.taken).toEqual(["Hello", "press", "Hello!"]);
  });

  it("is refused with a message directly after an answered one", async () => {
    await using f = await page();
    await f.press();
    f.deliver({ 1: "$20" }, [committed(1)]);
    const second = f.press();
    f.deliver({ 0: "Goodbye" });
    await second;
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toHaveLength(1);
  });

  it("is refused with a message although an answered one showed the same", async () => {
    await using f = await page();
    f.type("Hello");
    f.deliver({ 0: "Hello" }, [committed(1)]);
    await f.press();
    f.deliver({ 1: "$10" }, [committed(2)]);
    f.type("Hell");
    f.type("Hello");
    f.deliver({ 0: "Hell" }, [committed(3)]);
    await f.press();
    f.deliver({ 0: "Goodbye" }, [committed(4)]);
    expect(f.sent).toHaveLength(4);
    expect(f.refusals).toHaveLength(1);
  });

  it("is refused after an earlier one that showed something else", async () => {
    await using f = await page();
    f.type("Hello");
    await f.press();
    f.type("Hello ");
    await f.press();
    f.deliver({ 0: "Hello" }, [committed(1)]);
    f.deliver({}, [committed(2), committed(3)]);
    expect(f.sent).toHaveLength(3);
    expect(f.refusals).toHaveLength(1);
    expect(f.field.value).toBe("Hello");
  });

  it("is refused at once when no answer can confirm the text", async () => {
    await using f = await page();
    f.type("Hello");
    f.deliver({}, [committed(1)]);
    f.unrelated();
    await f.press();
    expect(f.refusals).toHaveLength(1);
  });

  describe("when the rows of a letter come after its answer", () => {
    it("keeps the text until they arrive", async () => {
      await using f = await page();
      f.type("Hello");
      f.deliver({}, [committed(1)]);
      await f.press();
      expect(f.sent).toHaveLength(1);
      expect(f.refusals).toHaveLength(1);
      expect(f.field.value).toBe("Hello");
      f.deliver({ 0: "Hello" });
      await f.press();
      f.expectSigned(f.sent[1], { 0: "Hello" });
    });

    it("does not take the values of the tab for them", async () => {
      await using f = await page();
      f.type("Hello");
      f.deliverTabValues([committed(1)]);
      f.deliverTabValues([], 5);
      await f.press();
      expect(f.refusals).toHaveLength(1);
      expect(f.field.value).toBe("Hello");
      f.deliver({ 0: "Hello" });
      await f.press();
      f.expectSigned(f.sent[1], { 0: "Hello" });
    });

    it("gives the text up at the second refusal", async () => {
      await using f = await page();
      f.type("Hello");
      f.deliver({}, [committed(1)]);
      await f.press();
      expect(f.field.value).toBe("Hello");
      await f.press();
      expect(f.refusals).toHaveLength(2);
      expect(f.field.value).toBe("");
      await f.press();
      f.expectSigned(f.sent[1], { 0: "" });
    });

    it("shows what the core has after a later gesture", async () => {
      await using f = await page();
      f.type("Hello");
      f.deliver({ 0: "Hello" }, [committed(1)]);
      f.type("Hello!");
      f.deliver({}, [committed(2)]);
      f.predictions.push([setHole(1, 0, "")]);
      f.unrelated();
      expect(f.field.value).toBe("");
      f.change(setHole(1, 0, "Hello"));
      f.deliver({}, [refused(3)]);
      expect(f.field.value).toBe("Hello");
    });

    it("gives the text up once they arrive without it", async () => {
      await using f = await page();
      f.type("Hello");
      f.deliver({}, [committed(1)]);
      f.deliver({ 1: "$20" });
      await f.press();
      expect(f.refusals).toHaveLength(1);
      expect(f.field.value).toBe("");
    });
  });

  it("gives up a text that the view of a new connection does not have", async () => {
    await using f = await page();
    f.type("Hello");
    f.deliver({}, [committed(1)]);
    f.connected(false);
    await f.reconnect({ 0: "", 1: "$10" });
    await f.press();
    expect(f.refusals).toHaveLength(1);
    expect(f.field.value).toBe("");
  });

  it("gives up a text whose answer tells of another space", async () => {
    await using f = await page([0], "input", { elsewhere: true });
    f.type("Hello");
    f.deliver({}, [committed(1)]);
    await f.press();
    expect(f.refusals).toHaveLength(1);
    expect(f.field.value).toBe("");
  });

  it("names a new row as the server does", async () => {
    await using f = await page([0], "input", { withList: true });
    f.addRow("Bob");
    f.host.submit({
      instance: 1,
      subId: 1,
      bindingIndex: 0,
      eventType: "click",
      handles: {},
    });
    await f.press(undefined, 1);
    expect(f.sent).toHaveLength(1);
    f.change({ kind: "Rekey", list, from: "draft", to: listRow });
    f.deliver({ 0: "Bob" }, [committed(1)], { inList: true, painted: false });
    expect(f.refusals).toEqual([]);
    f.expectSigned(f.sent[1], { 0: "Bob" }, { inList: true });
  });

  it("works again on the connection after the one it was refused on", async () => {
    await using f = await page([1]);
    await f.press(() => f.connected(false));
    expect(f.sent).toEqual([]);
    expect(f.refusals).toHaveLength(1);
    await f.reconnect({ 0: "", 1: "$10" });
    await f.press();
    f.expectSigned(f.sent[0], { 1: "$10" });
  });

  for (const [price, sent] of [["$10", 1], ["$12", 0]] as const) {
    it(`is ${sent ? "sent" : "refused"} when a new connection shows ${price} while the button is down`, async () => {
      await using f = await page([1]);
      f.deliver({ 0: "Hello" });
      await f.press(async () => {
        f.connected(false);
        await f.reconnect({ 0: "Hello", 1: price });
      });
      expect(f.sent).toHaveLength(sent);
      expect(f.refusals).toHaveLength(1 - sent);
      if (sent) f.expectSigned(f.sent[0], { 1: price });
    });
  }

  it("stays canceled when a later delivery restores the price", async () => {
    await using f = await page([1]);
    await f.press(() => {
      f.deliver({ 1: "$12" }, [], { painted: false });
      f.deliver({ 1: "$10" });
    });
    expect(f.sent).toEqual([]);
    expect(f.refusals).toHaveLength(1);
  });

  it("returns confirmed text when the connection breaks in the queue", async () => {
    await using f = await page([0], "input", {
      withName: true,
      confirmed: true,
      inWorker: true,
    });
    const release = f.holdReplies();
    f.unrelated();
    let restored = 0;
    await f.enter("New", () => restored++);
    expect(restored).toBe(0);
    f.connected(false);
    release();
    await f.settled();
    expect(restored).toBe(1);
  });

  it("is refused when the connection breaks before the core takes it", async () => {
    await using f = await page([1], "input", { inWorker: true });
    f.type("Hello");
    await f.press(() => queueMicrotask(() => f.connected(false)));
    await f.settled();
    expect(f.sent).toHaveLength(1);
    expect(f.refusals).toHaveLength(1);
  });

  it("names the time at which the person pressed", async () => {
    await using f = await page();
    f.type("Hello");
    await f.press();
    f.later();
    f.deliver({ 0: "Hello" }, [committed(1)]);
    f.expectSigned(f.sent[1], { 0: "Hello" }, { time: 1000 });
    expect([...f.made]).toEqual([[eventId(1), 1000], [eventId(2), 1000]]);
  });

  for (const confirmed of [false, true]) {
    const how = confirmed ? "with" : "without";
    it(`names the delivery that the person saw, ${how} a confirmation`, async () => {
      await using f = await page([0], "input", { confirmed });
      const pressed = f.press();
      // The page shows the second delivery before the press is sent.
      f.deliver({ 1: "$11" });
      await pressed;
      const statement = f.sent[0].statement!.slice();
      expect(new DataView(statement.buffer).getBigUint64(0, true)).toBe(1n);
    });
  }

  describe("on the server's drawing", () => {
    const pages = {
      "a button": { press: "press", options: {} },
      "a message input": { press: "Hello", options: { withMessage: true } },
    };
    for (const [name, { press, options }] of Object.entries(pages)) {
      const drawn = (price: string) =>
        page([1], "input", { ...options, drawn: price });
      const make = async (f: Awaited<ReturnType<typeof page>>) => {
        if (options === pages["a button"].options) await f.press();
        else expect(await f.send(press)).toBe(true);
      };

      it(`waits for the core and is sent once with ${name}`, async () => {
        await using f = await drawn("$10");
        await make(f);
        expect(f.taken).toEqual([]);
        expect(f.refusals).toEqual([]);
        await f.render();
        expect(f.taken).toEqual([press]);
        expect(f.sent).toHaveLength(1);
        const statement = f.sent[0].statement!.slice();
        expect(new DataView(statement.buffer).getBigUint64(0, true)).toBe(1n);
        f.expectSigned(f.sent[0], { 1: "$10" });
        expect(f.refusals).toEqual([]);
      });

      it(`is refused once if the core draws another page with ${name}`, async () => {
        await using f = await drawn("$20");
        await make(f);
        await f.render(true);
        expect(f.sent).toEqual([]);
        expect(f.refusals).toEqual([{ class: "evidence" }]);
        await make(f);
        expect(f.sent).toHaveLength(1);
        f.expectSigned(f.sent[0], { 1: "$10" });
      });
    }

    it("waits for a core that gets its plans from the browser's storage", async () => {
      const bytes = Uint8Array.of(1, 2, 3);
      const hash = sha256(bytes).toHex();
      const whole = writePlanTable(new Map([[hash, bytes]]));
      const scope = {};
      const reader = { server: "server", principal: "viewer", space: plan };
      const owner = { keys: ["link"], holds: () => true };
      await new KeptPlans(scope, reader, owner).keep(whole);
      const kept = new KeptPlans(scope, reader, owner);
      await kept.loaded;
      const session = new EngineSession(signedSocket(), {
        fill: (table) => kept.fill(table),
        refused() {},
      });

      await using f = await page([1], "input", {
        drawn: "$10",
        plans: writePlanTable(new Map([[hash, none]])),
        receive(first) {
          const message = decodeServerMessage(first);
          if (message.kind !== "first") throw new Error("Expected a baseline");
          const read = session.receive(message, first);
          if (read?.kind !== "first") throw new Error("Expected a baseline");
          return encodeMessage(read);
        },
      });
      await f.press();

      // The core has the plans before it has a gesture.
      expect(f.given).toEqual([whole]);
      expect(f.taken).toEqual([]);
      await f.render();
      expect(f.taken).toEqual(["press"]);
      expect(f.sent).toHaveLength(1);
      f.expectSigned(f.sent[0], { 1: "$10" });
      expect(f.refusals).toEqual([]);
    });

    it("is refused if the core draws the same values again", async () => {
      await using f = await page([1], "input", { drawn: "$10" });
      await f.press();
      await f.render(true);
      expect(f.sent).toEqual([]);
      expect(f.refusals).toHaveLength(1);
    });

    it("is refused if the label changes before the core's first frame", async () => {
      await using f = await page([1], "input", { drawn: "$10" });
      f.deliver({ 1: "$10" }, [], { label: 8 });
      await f.press();
      await f.render();
      expect(f.sent).toEqual([]);
      expect(f.refusals).toHaveLength(1);
    });

    for (const inWorker of [false, true]) {
      const where = inWorker ? "a worker" : "the page";
      it(`takes a plain press after the first frame of a core in ${where}`, async () => {
        await using f = await page([1], "input", { drawn: "$20", inWorker });
        expect(f.text.textContent).toBe("$20");
        f.unrelated();
        await f.settled();
        expect(f.taken).toEqual([]);
        await f.render(true);
        expect(f.text.textContent).toBe("$10");
        expect(f.taken).toEqual(["Unrelated"]);
      });
    }

    it("is refused if the connection breaks before the core's first frame", async () => {
      await using f = await page([1], "input", { drawn: "$10" });
      f.unrelated();
      await f.press();
      f.connected(false);
      // The host asks for the view again once the core has taken the first one.
      await f.render();
      await f.reconnect({ 0: "", 1: "$10" });
      expect(f.taken).toEqual(["Unrelated"]);
      expect(f.refusals).toHaveLength(1);
      await f.press();
      expect(f.taken).toEqual(["Unrelated", "press"]);
      f.expectSigned(f.sent[1], { 1: "$10" });
    });

    it("keeps the order of a plain press and a reviewed one", async () => {
      await using f = await page([1], "input", { drawn: "$10" });
      f.unrelated();
      await f.press();
      f.unrelated();
      expect(f.taken).toEqual([]);
      await f.render();
      expect(f.taken).toEqual(["Unrelated", "press", "Unrelated"]);
      expect(f.sent).toHaveLength(3);
      f.expectSigned(f.sent[1], { 1: "$10" });
      expect(f.refusals).toEqual([]);
    });

    for (const other of [false, true]) {
      const outcome = other ? "another page" : "the same page";
      it(`opens the confirmation only after the core, which draws ${outcome}`, async () => {
        await using f = await page([1], "input", {
          confirmed: true,
          drawn: other ? "$20" : "$10",
        });
        await f.press();
        expect(f.confirmations).toEqual([]);
        expect(f.refusals).toEqual([]);
        await f.render(other);
        expect(f.confirmations).toEqual(other ? [] : [{ 1: "$10" }]);
        expect(f.sent).toHaveLength(other ? 0 : 1);
        expect(f.refusals).toHaveLength(other ? 1 : 0);
      });
    }
  });

  describe("after a typed text on the server's drawing", () => {
    /** Types A, presses, types B and presses again before the core's frame. */
    const typed = async (options: PageOptions) => {
      const f = await page([1], "input", { drawn: "$10", ...options });
      for (const text of ["A", "B"]) {
        f.predictions.push([setHole(1, 0, text)], []);
        f.type(text);
        await (options.withForm ? f.submitForm() : f.press());
      }
      expect(f.taken).toEqual([]);
      expect(f.field.value).toBe("B");
      return f;
    };
    const inDialog = { confirmed: "later", withForm: true } as const;
    const presses: Record<string, PageOptions> = {
      "a direct press": {},
      "a press in another document": { confirmed: true },
      "a form in the shell": { confirmed: true, withForm: true },
    };
    for (const [name, options] of Object.entries(presses)) {
      for (const inWorker of [false, true]) {
        const where = inWorker ? "a worker" : "the page";
        it(`acts on that text and not on a later one, for ${name} with a core in ${where}`, async () => {
          await using f = await typed({ ...options, inWorker });
          await f.render();
          expect(f.taken).toEqual(["A", "press", "B", "press"]);
          expect(f.sent).toHaveLength(4);
          expect(f.refusals).toEqual([]);
          expect(f.field.value).toBe("B");
        });
      }
    }

    for (const inWorker of [false, true]) {
      const where = inWorker ? "a worker" : "the page";
      it(`keeps the later text back until each dialog has its answer, with a core in ${where}`, async () => {
        await using f = await typed({ inWorker, ...inDialog });
        await f.render();
        expect(f.dialogs).toHaveLength(1);
        expect(f.taken).toEqual(["A"]);
        expect(f.field.value).toBe("B");
        f.dialogs[0].confirm();
        await f.settled();
        expect(f.dialogs).toHaveLength(2);
        expect(f.taken).toEqual(["A", "press", "B"]);
        f.dialogs[1].confirm();
        await f.settled();
        expect(f.taken).toEqual(["A", "press", "B", "press"]);
        expect(f.sent).toHaveLength(4);
        expect(f.refusals).toEqual([]);
        expect(f.field.value).toBe("B");
      });
    }

    it("sends what the core prepared during the dialog without waiting for its reply", async () => {
      await using f = await page([1], "input", {
        drawn: "$10",
        prepares: true,
        ...inDialog,
      });
      await f.submitForm();
      f.type("B");
      await f.render();
      const release = f.holdReplies();
      f.dialogs[0].confirm();
      await f.settled();
      expect(f.sent).toHaveLength(1);
      f.expectSigned(f.sent[0], { 1: "$10" });
      release();
      await f.settled();
      expect(f.taken.at(-1)).toBe("B");
      expect(f.sent).toHaveLength(2);
      expect(f.refusals).toEqual([]);
    });

    it("lets the later text through when the person cancels the dialog", async () => {
      await using f = await typed(inDialog);
      await f.render();
      f.dialogs[0].cancel();
      await f.settled();
      expect(f.taken).toEqual(["A", "B"]);
      expect(f.refusals).toEqual([{ class: "evidence" }]);
      expect(f.field.value).toBe("B");
      f.dialogs[1].confirm();
      await f.settled();
      expect(f.taken).toEqual(["A", "B", "press"]);
      expect(f.sent).toHaveLength(3);
      expect(f.refusals).toHaveLength(1);
    });

    it("lets the later text through when the connection is cut during the dialog", async () => {
      await using f = await typed(inDialog);
      await f.render();
      f.deliver({}, [committed(1)]);
      f.connected(false);
      await f.settled();
      expect(f.taken).toEqual(["A", "B"]);
      expect(f.field.value).toBe("B");
      await f.reconnect({ 0: "", 1: "$10" });
      f.dialogs[0].confirm();
      await f.settled();
      // Neither press is sent, and the person gets a message for each.
      expect(f.dialogs).toHaveLength(1);
      expect(f.taken).toEqual(["A", "B"]);
      expect(f.sent).toHaveLength(2);
      expect(f.refusals).toHaveLength(2);
    });

    it("sends nothing more when the page is closed during the dialog", async () => {
      await using f = await typed(inDialog);
      await f.render();
      await f.host.close();
      f.dialogs[0].confirm();
      await f.settled();
      expect(f.taken).toEqual(["A"]);
      expect(f.sent).toHaveLength(1);
      expect(f.refusals).toEqual([]);
    });
  });

  describe("that a trusted surface confirms", () => {
    it("discloses the typed text", async () => {
      await using f = await page([0], "input", { confirmed: true });
      f.type("Hello");
      f.deliver({ 0: "Hello" }, [committed(1)]);
      await f.press();
      expect(f.confirmations).toEqual([{ 0: "Hello" }]);
      f.expectSigned(f.sent[1], { 0: "Hello" });
    });

    it("opens it for a text that the person typed again", async () => {
      await using f = await page([0], "input", { confirmed: true });
      f.type("Hello");
      f.deliver({ 0: "Hello" }, [committed(1)]);
      f.type("Hell");
      f.type("Hello");
      f.deliver({}, [committed(2), committed(3)]);
      await f.press();
      expect(f.confirmations).toEqual([{ 0: "Hello" }]);
      expect(f.refusals).toEqual([]);
    });

    it("is refused before that when the server does not hold the text", async () => {
      await using f = await page([0], "input", { confirmed: true });
      f.type("Hello");
      f.deliver({ 1: "$20" }, [committed(1)]);
      await f.press();
      expect(f.confirmations).toEqual([]);
      expect(f.refusals).toHaveLength(1);
      expect(f.field.value).toBe("");
      await f.press();
      expect(f.confirmations).toEqual([{ 0: "" }]);
    });
  });
});

describe("a value in the page's URL", () => {
  for (const replaces of [false, true]) {
    const outcome = replaces ? "replaces" : "keeps";
    it(`is sent once if the core ${outcome} the server's drawing`, async () => {
      await using f = await page([1], "input", {
        drawn: replaces ? "$20" : "$10",
        linked: "$5",
      });
      expect(f.taken).toEqual([]);
      expect(f.submitted).toEqual([{ type: "cf-change" }]);
      await f.render(replaces);
      expect(f.submitted).toEqual([
        ...replaces ? [{ type: "cf-change", shown: false }] : [],
        { type: "cf-change", shown: true },
      ]);
      expect(f.taken).toEqual(["$5"]);
      expect(f.sent).toHaveLength(1);
      expect(f.refusals).toEqual([]);
    });
  }
});

describe("an event that a person makes", () => {
  it("passes submit(), also on the server's drawing", async () => {
    await using f = await page([1], "input", { drawn: "$10" });
    f.type("Hello");
    expect(f.submitted).toEqual([{ type: "input" }]);
    await f.render(false);
    expect(f.taken).toEqual(["Hello"]);
    f.type("Hello!");
    expect(f.submitted).toEqual([{ type: "input" }, { type: "input" }]);
  });
});
