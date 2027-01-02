import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { spy } from "@std/testing/mock";
import {
  bindWasmCore,
  type Bytes,
  type Change,
  changedReview,
  type Clock,
  componentBindings,
  type CoreBridge,
  type CoreEntry,
  type CoreReply,
  decodeClientMessage,
  decodeServerMessage,
  encodeMessage,
  encodeSignedGestureEvidence,
  type EventArgument,
  type EventMessage,
  type EventOutcome,
  type FirstMessage,
  type FrameMessage,
  FrameReader,
  type FrameScheduler,
  FrameWriter,
  type GestureWait,
  type HostCoreCodec,
  type KnownClientMessage,
  type KnownServerMessage,
  openWorkerCore,
  type Reason,
  type RenderBatch,
  RowClientHost,
  type RowClientHostOptions,
  type RowTransport,
  type RowTransportListener,
  type SignedGesture,
  type SubmitResult,
  type SubscribeMessage,
  type UnsubscribeTarget,
} from "../src/mod.ts";
import { browserCoreCodec } from "../../core/abi/browser-codec.ts";
import { EVENT_WINDOW } from "../src/host/pending-events.ts";
import {
  baselineMode,
  readCoreReply,
  readEnvelope,
} from "../src/protocol/binary.ts";
import { editorCodec } from "../src/boot/editors.ts";
import {
  decodeSpaceMessage,
  encodeSpaceMessage,
  type SpaceRequest,
} from "../src/protocol/space.ts";
import {
  type Feature,
  ReviewLabels,
  templateEvidence,
} from "../src/trusted/interaction.ts";
import { testDom, trusted } from "./dom.ts";
import { refusingCore } from "./refusing-core.fixture.ts";
import {
  binding,
  element,
  key,
  listNode,
  setHole,
  template,
} from "./fixtures.ts";

class TestScheduler implements Clock, FrameScheduler {
  time = 1000;
  frames = new Set<() => void>();
  timers = new Map<() => void, number>();

  now(): number {
    return this.time;
  }

  requestFrame(callback: () => void): () => void {
    this.frames.add(callback);
    return () => this.frames.delete(callback);
  }

  delay(callback: () => void, delayMs: number): () => void {
    this.timers.set(callback, this.time + delayMs);
    return () => this.timers.delete(callback);
  }

  paint(): void {
    const frames = [...this.frames];
    this.frames.clear();
    for (const frame of frames) frame();
  }

  advance(milliseconds: number): void {
    this.time += milliseconds;
    for (const [timer, deadline] of [...this.timers]) {
      if (deadline <= this.time && this.timers.delete(timer)) timer();
    }
  }
}

class MemoryTransport implements RowTransport {
  constructor(readonly requiresStoredOwner = false) {}

  welcome?: RowTransport["welcome"];
  listener?: RowTransportListener;
  connected = true;
  closed = false;
  sent: KnownClientMessage[] = [];
  reviews: SpaceRequest[] = [];

  listen(listener: RowTransportListener): () => void {
    this.listener = listener;
    listener.connected(this.connected);
    return () => this.listener = undefined;
  }

  send(bytes: Bytes): boolean {
    if (!this.connected) return false;
    const message = decodeClientMessage(bytes);
    if (message.kind !== "unknown") this.sent.push(message);
    else if (message.tag === 28) {
      const request = decodeSpaceMessage(bytes);
      if (request.kind === "review") this.reviews.push(request);
    }
    return true;
  }

  receive(message: KnownServerMessage): void {
    this.listener?.receive(encodeMessage(message));
  }

  setConnected(connected: boolean): void {
    this.connected = connected;
    this.listener?.connected(connected);
  }

  close(): void {
    this.closed = true;
    this.connected = false;
  }

  subscriptions(): SubscribeMessage[] {
    return this.sent.filter((message) => message.kind === "subscribe");
  }

  events(): EventMessage[] {
    return this.sent.filter((message) => message.kind === "event");
  }
}

const empty = new Uint8Array();
const id = (name: string) => new TextEncoder().encode(name).toHex();
const dictionaries = { plans: empty, identifiers: empty, labels: empty };
const committed = (
  clientEventId: string,
): Extract<EventOutcome, { kind: "committed" }> => ({
  clientEventId: id(clientEventId),
  kind: "committed",
  generation: 1n,
  positions: { space: 1n },
  minted: [],
  result: { kind: "value", value: { kind: "unit" } },
});
const refused = (clientEventId: string, reason: Reason): Change => ({
  kind: "Refused",
  event: id(clientEventId),
  reason,
});

/** Returns the refusal of a gesture for which the page made no event. */
const refusedGesture = (reason: Reason): Change => ({
  kind: "Refused",
  event: undefined,
  reason,
});

const oldHash = "a".repeat(64);
const newHash = "b".repeat(64);
const rootTemplate = template({
  kind: "Fragment",
  children: [
    element("button", [{ kind: "Text", value: "Add" }], [], [[
      "click",
      binding(),
    ]]),
    element("span", [{ kind: "Hole", hole: 0 }]),
    listNode,
  ],
}, [{ kind: "Text" }, { kind: "Title" }]);
const itemTemplate = template(
  element("li", [{ kind: "Hole", hole: 0 }], [], [["click", binding()]]),
  [{ kind: "Text" }],
);
const initialTemplates = [
  { key: key(1, oldHash), definition: rootTemplate, constants: new Map() },
  { key: key(2, oldHash), definition: itemTemplate, constants: new Map() },
];
const mountScreen: Change = {
  kind: "Mount",
  instance: 1,
  templateKey: key(1, oldHash),
  parent: { kind: "root", subId: 1 },
};
const rootList = { instance: 1, list: 0 };

function item(row: string, id: number, text: string): Change[] {
  return [
    {
      kind: "Mount",
      instance: id,
      templateKey: key(2, oldHash),
      parent: { kind: "list-item", list: rootList },
    },
    setHole(id, 0, text),
    { kind: "ListInsert", list: rootList, key: row, item: id },
  ];
}

function event(
  clientEventId: string,
  dependencies: string[] = [],
  space = "space",
  owningRow?: Bytes,
): EventMessage {
  return {
    kind: "event",
    clientEventId: id(clientEventId),
    instance: id("instance"),
    handler: 1,
    createdAtMs: 999,
    space: id(space),
    dependencies: dependencies.map(id),
    arguments: empty,
    sessionValues: empty,
    ...(owningRow === undefined ? {} : { owningRow }),
  };
}

function frame(
  seq: bigint,
  outcomes: readonly EventOutcome[] = [],
  deltas: FrameMessage["deltas"] = [],
): FrameMessage {
  return { kind: "frame", seq, outcomes, deltas, ...dictionaries };
}

function first(request: SubscribeMessage, seq = 1n): FirstMessage {
  return {
    kind: "first",
    seq,
    subId: request.subId,
    requestId: request.requestId,
    positions: { space: 10n, user: 1n },
    rows: empty,
    supportRows: empty,
    ...dictionaries,
  };
}

/** A baseline's rows: one row whose first field has a text and a label. */
function disclosedRow(value: string, label: number): Bytes {
  const w = new FrameWriter("payload");
  w.u32(0);
  // One window of the fixture's view, with two edits.
  w.u32(1);
  w.u32(1);
  w.u32(0);
  w.u32(2);
  // The window's label.
  w.u8(3);
  w.u32(0);
  w.blob(Uint8Array.of(label));
  // The row has the same label, and so has its field.
  w.u8(2);
  w.bytes(Uint8Array.fromHex(newHash));
  w.bool(true);
  w.u32(0);
  w.u32(1);
  w.u32(0);
  w.bool(true);
  w.u8(0);
  w.bool(true);
  w.u8(4);
  w.text(value);
  w.u32(1);
  w.u32(0);
  w.u32(0);
  return w.finish();
}

/** What a review of the button of the fixture discloses. */
function disclosures(rows: Bytes, value: string) {
  const labels = new ReviewLabels();
  labels.apply(rows, false);
  return labels.bindings({
    view: 1,
    template: 0,
    planHash: oldHash,
    columns: new Map([["0", 0]]),
    disclosed: { "0": value },
  })!;
}

function success(id = 0): Bytes {
  const writer = new FrameWriter();
  writer.u8(0);
  writer.u32(id);
  return writer.finish();
}

function fixture(
  onNotice?: () => void,
  options?:
    & Pick<
      RowClientHostOptions,
      | "hasPendingReplay"
      | "maxQueuedDeliveryBytes"
      | "shutdownTimeoutMs"
      | "releaseCore"
      | "onGesture"
      | "onLoadingChange"
      | "onSubscriptionRefused"
      | "onTick"
      | "onOutcome"
      | "onRestated"
      | "confirmReview"
      | "recoverEvents"
      | "awaitingOutcome"
      | "renderer"
      | "mountReuse"
    >
    & {
      requiresStoredOwner?: boolean;
      callerOwnedCore?: boolean;
      paired?: boolean;
      pendingDisplay?: boolean;
      editor?: boolean;
      prepare?: boolean | "error" | "stall";
      commit?: CoreBridge["submit"];
      /** The core's reply when it learns which values of an event the server reads. */
      eventValuesReply?: Promise<Bytes>;
    },
) {
  const {
    requiresStoredOwner,
    callerOwnedCore,
    releaseCore,
    onLoadingChange,
    paired,
    pendingDisplay,
    editor,
    prepare,
    commit,
    eventValuesReply,
    ...limits
  } = options ?? {};
  const { document, root } = testDom();
  const transport = new MemoryTransport(requiresStoredOwner);
  const scheduler = new TestScheduler();
  const entries: CoreEntry[] = [];
  const deliveries: KnownServerMessage[] = [];
  const modes: string[] = [];
  const recovered: (readonly boolean[])[] = [];
  const eventValues: number[] = [];
  const times: { entry: string; now: number }[] = [];
  const targets: UnsubscribeTarget[] = [];
  const notices: unknown[] = [];
  const loading: [number, boolean][] = [];
  const issues: unknown[] = [];
  const errors: unknown[] = [];
  const batches = new Map<number, RenderBatch>();
  const gestures: SubmitResult[] = [];
  const submissions: string[] = [];
  const overtaken: unknown[] = [];
  const waited: number[] = [];
  const named: unknown[] = [];
  const committedReply = Promise.withResolvers<void>();
  let nextBatch = 0;
  let deadlineMs: number | undefined;
  let typing = false;
  let changes: Change[] = [];
  let templates = [...initialTemplates];
  if (pendingDisplay) {
    const group = { kind: "Constant", value: 0 } as const;
    const button = element("button", [], [
      ["data-pending-group", group],
      ["data-pending-text", { kind: "Hole", hole: 1 }],
    ], [["click", binding()]]);
    const output = element("span", [{ kind: "Hole", hole: 0 }], [
      ["data-pending-output", group],
    ]);
    templates[0] = {
      ...templates[0]!,
      definition: template({
        kind: "Fragment",
        children: [button, output],
      }, [{ kind: "Text" }, { kind: "Attribute" }]),
      constants: new Map([[0, "choice"]]),
    };
  }
  if (editor) {
    const edit = {
      ...binding(),
      arguments: new Map<number, EventArgument>([
        [0, { kind: "Payload", name: "value" }],
      ]),
    };
    templates[0] = {
      ...templates[0]!,
      definition: template({
        kind: "Fragment",
        children: [
          {
            kind: "Component",
            component: "cf-input",
            children: [],
            properties: new Map([["value", { kind: "Hole", hole: 0 }]]),
            events: new Map([["cf-input", edit]]),
          },
          element("button", [], [], [["click", binding()]]),
        ],
      }, [{ kind: "ComponentProperty", property: "value" }]),
    };
  }
  if (options?.confirmReview) {
    const { definition } = structuredClone(templates[0]!);
    if (definition.root.kind !== "Fragment") throw new Error();
    const button = definition.root.children[0]!;
    if (button.kind !== "Element") throw new Error();
    Object.assign(button, {
      attributes: new Map([
        ...button.attributes,
        ["data-ui-pattern", { kind: "Constant", value: 0 }],
        ["data-ui-event-integrity", { kind: "Constant", value: 0 }],
        ["data-ui-action", { kind: "Constant", value: 1 }],
      ]),
    });
    Object.assign(button.events.get("click")!, {
      target: {
        kind: "Reviewed",
        handler: 1,
        node: 3,
        templateHash: newHash,
        discloses: [0],
      },
    });
    templates[0] = {
      ...templates[0]!,
      definition,
      constants: new Map([[0, "Orders"], [1, "PlaceOrder"]]),
    };
  }
  const screenTemplates = [...templates];
  let heldPlanHashes = [oldHash];
  let releases = 0;
  let redrawn = 0;
  const resumed = new Map<number, Bytes>();
  const again: number[] = [];
  let onDeliver = (_message: KnownServerMessage): CoreReply => success();
  let onSessionUnsubscribe = (): CoreReply => success();
  let onTick = (): void | Promise<void> => {};

  function reply(batch: RenderBatch | SubmitResult): Bytes {
    batches.set(++nextBatch, batch);
    return success(nextBatch);
  }

  function decodeBatch(payload: Bytes): SubmitResult {
    const id = new DataView(payload.buffer, payload.byteOffset).getUint32(
      0,
      true,
    );
    const batch = batches.get(id);
    if (!batch) return browserCoreCodec.decodeChanges(payload);
    batches.delete(id);
    return batch;
  }

  const codec: HostCoreCodec = {
    encodeGesture(gesture, behind = 0, waited = 0) {
      overtaken.push(behind);
      if (waited) again.push(waited);
      named.push(gesture.instance);
      const writer = new FrameWriter();
      writer.text(gesture.eventType);
      writer.u32(behind);
      return writer.finish();
    },
    encodeLocate: () => success(),
    decodeLocate: () => [],
    decodeSubmit: decodeBatch,
    decodeChanges: decodeBatch,
    encodeDelivery(bytes, _ordinal, mode, answers) {
      if (answers) recovered.push(answers);
      modes.push(mode);
      return bytes;
    },
    decodeDelivery: () => heldPlanHashes,
  };

  const core: CoreBridge = {
    deliver(bytes) {
      const { kind, body } = readEnvelope(bytes);
      if (kind === 0x48) {
        eventValues.push(body[0]!);
        if (eventValuesReply) return eventValuesReply;
        const writer = new FrameWriter();
        writer.u8(0);
        return writer.finish();
      }
      if (kind === 0x47) {
        const named = body.length
          ? new FrameReader(body, "payload").u32()
          : undefined;
        const tabs = [...resumed].filter(([id]) => (named ?? id) === id);
        const writer = new FrameWriter();
        writer.u8(0);
        if (!tabs.length) return writer.finish();
        writer.u32(tabs.length);
        for (const [subId, values] of tabs) {
          writer.u32(subId);
          writer.blob(values);
          // Stands for what the core states about the origin of the values.
          writer.blob(new Uint8Array(16).fill(subId));
        }
        return writer.finish();
      }
      const message = decodeServerMessage(bytes);
      if (message.kind === "unknown") throw new Error("Unexpected delivery");
      deliveries.push(message);
      return onDeliver(message);
    },
    canPrepare: () => Boolean(prepare),
    submit(bytes, now, mode, dispatched) {
      submissions.push(mode ?? "commit");
      times.push({ entry: "submit", now });
      const reader = new FrameReader(bytes);
      const eventType = reader.text();
      if (eventType !== (typing ? "cf-input" : "click")) {
        throw new Error("Unexpected gesture");
      }
      reader.u32();
      reader.end();
      if (mode === "prepare") {
        if (prepare === "stall") return new Promise<Bytes>(() => {});
        if (prepare === "error") {
          const writer = new FrameWriter();
          writer.u8(1);
          writer.blob(empty);
          writer.blob(empty);
          return writer.finish();
        }
        return reply(gestures[0]!);
      }
      if (commit) return commit(bytes, now, mode, dispatched);
      dispatched?.();
      // The core paints what it received before this gesture as well.
      const result = editor
        ? { ...gestures[0]!, changes: [...changes, ...gestures[0]!.changes] }
        : gestures[0]!;
      if (editor) changes = [];
      gestures.shift();
      if (!prepare && !pendingDisplay) return reply(result);
      return committedReply.promise.then(() =>
        reply(
          result.event
            ? { ...result, event: { ...result.event, createdAtMs: now } }
            : result,
        )
      );
    },
    tick(now, behind = 0) {
      times.push({ entry: "tick", now });
      waited.push(behind);
      const paint = () => {
        const bytes = reply({ templates, changes, deadlineMs });
        deadlineMs = undefined;
        changes = [];
        templates = [];
        return bytes;
      };
      return onTick()?.then(paint) ?? paint();
    },
    unsubscribe(target) {
      targets.push(target);
      return target.kind === "subscription"
        ? reply({ changes: [{ kind: "Unmount", instance: target.subId }] })
        : onSessionUnsubscribe();
    },
  };

  if (paired) {
    core.deliverAndTick = async (bytes, now, behind) => [
      await core.deliver(bytes),
      await core.tick(now, behind),
    ];
  }

  const host = new RowClientHost({
    document,
    root,
    transport,
    sessionId: id("session"),
    core,
    codec,
    entryCounter: { count: (entry) => entries.push(entry) },
    scheduler,
    clock: scheduler,
    onLoadingChange: (...change) => {
      loading.push(change);
      onLoadingChange?.(...change);
    },
    renderer: {
      ...(editor ? { components: componentBindings } : {}),
      onRefused(notice) {
        notices.push(notice);
        onNotice?.();
      },
    },
    onRenderIssues(batch) {
      for (const issue of batch) issues.push(issue);
    },
    onError: (error) => errors.push(error),
    onRedrawn: () => redrawn++,
    ...limits,
    releaseCore: callerOwnedCore ? undefined : () => {
      releases++;
      releaseCore?.();
    },
  });

  function open(subId = 1, space = "space", part = false): void {
    host.subscribe({
      subId,
      ...(part ? { page: "public" as const } : {}),
      space: options?.confirmReview ? oldHash : id(space),
      instance: options?.confirmReview ? newHash : id("instance"),
      view: part ? 0 : 1,
      window: { cursor: empty, count: 50 },
      parameters: empty,
      includeChanges: false,
    });
  }

  function show(part = false): void {
    open(1, "space", part);
    changes = [mountScreen, setHole(1, 0, "confirmed")];
    if (pendingDisplay && !editor) changes.push(setHole(1, 1, "pending"));
    transport.receive(first(transport.subscriptions()[0]!));
    scheduler.paint();
  }

  /** Types into the text field, which shows the new text before the core runs. */
  function type(
    value: string,
    result: RenderBatch & { readonly event?: EventMessage },
  ): void {
    const { event } = result;
    gestures.push(
      event ? { ...result, event, subId: 1 } : { ...result, event },
    );
    const [field] = root.elements("cf-input");
    field!.value = value;
    typing = true;
    field!.dispatch(new CustomEvent("cf-input", { detail: { value } }));
    typing = false;
  }

  /** Presses the button, which can hand over a way to `restore` its text. */
  function submit(
    result: RenderBatch & {
      readonly event?: EventMessage;
      readonly unanswered?: boolean;
      readonly wait?: GestureWait;
    },
    subId = 1,
    restore?: () => void,
    control = root.elements("button")[0]!,
  ): void {
    const { wait, ...batch } = result;
    if (result.event) gestures.push({ ...batch, event: result.event, subId });
    else {gestures.push({
        changes: result.changes,
        templates: result.templates,
        wait,
      });}
    control.dispatch(
      new CustomEvent("click", { detail: { restore } }),
    );
  }

  return {
    root,
    transport,
    scheduler,
    host,
    entries,
    submissions,
    /** How many pages old the oldest waiting gesture was at each tick. */
    waited,
    /** How many pages old each gesture was. */
    overtaken,
    /** The numbers of the presses that the host has made again. */
    again,
    /** What the core returns for the next gestures. */
    gestures,
    /** The instance that each gesture named to the core. */
    named,
    committedReply,
    deliveries,
    resumed,
    modes,
    recovered,
    eventValues,
    targets,
    notices,
    loading,
    times,
    issues,
    errors,
    open,
    show,
    pressItem(instance: number, result: SubmitResult) {
      gestures.push(result);
      host.submit({
        subId: 1,
        instance,
        bindingIndex: 0,
        eventType: "click",
        handles: {},
      });
    },
    submit,
    type,
    typed: () => root.elements("cf-input")[0]?.value,
    get releases() {
      return releases;
    },
    get redrawn() {
      return redrawn;
    },
    stage(batch: Change[]) {
      for (const change of batch) changes.push(change);
    },
    /** Sends a new baseline on its own. The next paint contains it. */
    rebase(seq: bigint) {
      changes.push({ kind: "Baseline" });
      const bytes = encodeMessage(first(transport.subscriptions()[0]!, seq));
      baselineMode.set(bytes, "live");
      transport.listener!.receive(bytes);
    },
    onDeliver(handler: (message: KnownServerMessage) => CoreReply) {
      onDeliver = handler;
    },
    onSessionUnsubscribe(handler: () => CoreReply) {
      onSessionUnsubscribe = handler;
    },
    onTick(handler: typeof onTick) {
      onTick = handler;
    },
    /** Lets the next tick name the time of the one after it. */
    expire(at: number) {
      deadlineMs = at;
    },
    install(hash: string) {
      heldPlanHashes = [hash];
      templates.push({
        key: key(1, hash),
        definition: rootTemplate,
        constants: new Map(),
      });
    },
    /** Sends a first view that carries the changes it leads to. */
    paint(changes: Change[]) {
      transport.receive({
        ...first(transport.subscriptions()[0]!),
        changes: readCoreReply(reply({ templates, changes })),
      });
      templates = [];
    },
    /** Lets the next paint replace the changes of the first view. */
    redraw(screen: Change[]) {
      templates = [...screenTemplates];
      changes = [{ kind: "Unmount", instance: 0 }, ...screen];
    },
    text: () => root.elements("span")[0]?.textContent,
  };
}

/** The welcome of a server with these features. */
function welcome(offers: Feature[]) {
  return {
    kind: "welcome" as const,
    offers,
    principal: "viewer",
    expires: 1000n,
    renewalNonce: empty,
    retryWindowMs: 100n,
    limits: { message: 100000, window: 100, eventsPerSecond: 10 },
    token: empty,
    serverSignature: empty,
  };
}

/** Connects to a server with these features and sends the view again. */
function reopen(transport: MemoryTransport, offers: Feature[]): void {
  transport.welcome = welcome(offers);
  transport.setConnected(true);
  transport.receive(first(transport.subscriptions().at(-1)!, 1n));
}

const ROW_ADDRESS =
  "cf://bakery.example/did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL" +
  "/cfrow1:000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

describe("host", () => {
  it("gives the replacement page the title while a part stays open", async () => {
    const titles: (string | undefined)[] = [];
    const f = fixture(undefined, {
      renderer: { onTitleChange: (title) => titles.push(title) },
    });
    f.open();
    f.stage([mountScreen, setHole(1, 1, "Page")]);
    f.transport.receive(first(f.transport.subscriptions()[0]!));
    f.scheduler.paint();
    f.open(2);
    f.host.unmount(1);
    f.open(3, "space", true);
    f.open(4);
    for (const subId of [2, 3, 4]) {
      f.stage([
        {
          kind: "Mount",
          instance: subId,
          templateKey: key(1, oldHash),
          parent: { kind: "root", subId },
        },
        setHole(subId, 1, subId === 4 ? "Branch" : "Part"),
      ]);
      f.transport.receive(
        first(f.transport.subscriptions()[subId - 1]!, BigInt(subId)),
      );
      f.scheduler.paint();
    }
    expect(titles).toEqual(["Page", undefined, "Branch"]);
    expect(f.errors).toEqual([]);
    await f.host.close();
  });

  describe("pending displays", () => {
    it("previews on dispatch and sends only after the worker replies", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      f.show();
      f.submit({ event: event("choice"), changes: [] });
      expect(f.text()).toBe("pending");
      expect(f.transport.events()).toEqual([]);
      f.committedReply.resolve();
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      expect(f.transport.events()).toHaveLength(1);
      expect(f.text()).toBe("pending");
      f.transport.setConnected(false);
      expect(f.text()).toBe("confirmed");
      await f.host.close();
    });

    it("marks a press on the server's drawing, and then shows what it sends", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      f.open();
      f.paint([mountScreen, setHole(1, 0, "confirmed"), setHole(1, 1, "")]);
      const busy = () =>
        f.root.elements("button")[0]!.getAttribute("aria-busy");
      const worker = Promise.withResolvers<void>();
      f.onTick(() => worker.promise);
      f.submit({ event: event("choice"), changes: [] });
      f.scheduler.advance(150);
      expect(busy()).toBe("true");
      expect(f.text()).toBe("confirmed");
      // The letters that the person typed before the press.
      f.stage([setHole(1, 1, "typed")]);
      worker.resolve();
      await new Promise<void>((done) => setTimeout(done));
      expect(f.submissions).toHaveLength(1);
      expect(busy()).toBe(null);
      expect(f.text()).toBe("typed");
      f.committedReply.resolve();
      await new Promise<void>((done) => setTimeout(done));
      f.scheduler.advance(150);
      expect(busy()).toBe(null);
      expect(f.text()).toBe("typed");
      expect(f.transport.events()).toHaveLength(1);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("keeps the sign of a press on the server's drawing whose text is not shown", async () => {
      const settle = () => new Promise<void>((done) => setTimeout(done));
      const pressed = (...ids: string[]) => {
        const f = fixture(undefined, { pendingDisplay: true });
        f.open();
        f.paint([mountScreen, setHole(1, 0, "confirmed"), setHole(1, 1, "")]);
        const worker = Promise.withResolvers<void>();
        f.onTick(() => worker.promise);
        for (const id of ids) f.submit({ event: event(id), changes: [] });
        f.scheduler.advance(150);
        const [button] = f.root.elements("button");
        return {
          ...f,
          busy: () => button!.getAttribute("aria-busy"),
          async start() {
            worker.resolve();
            f.committedReply.resolve();
            await settle();
          },
        };
      };
      // Two presses overlap on one output, which then shows confirmed values.
      const twice = pressed("one", "two");
      await twice.start();
      expect(twice.transport.events()).toHaveLength(2);
      expect(twice.text()).toBe("confirmed");
      expect(twice.busy()).toBe("true");
      twice.transport.receive(frame(2n, [committed("one"), committed("two")]));
      twice.scheduler.paint();
      expect(twice.busy()).toBe(null);
      await twice.host.close();

      const cut = pressed("one");
      cut.transport.setConnected(false);
      await cut.start();
      expect(cut.submissions).toHaveLength(1);
      expect(cut.text()).toBe("confirmed");
      expect(cut.busy()).toBe("true");
      await cut.host.close();
    });

    for (const changes of [false, true]) {
      const name = changes
        ? "does not show a text that changed after the person confirmed another"
        : "shows the text that a person confirmed, and no sign";
      it(name, async () => {
        const opened = Promise.withResolvers<void>();
        const confirmation = Promise.withResolvers<SignedGesture>();
        const f = fixture(undefined, {
          pendingDisplay: true,
          confirmReview: () => {
            opened.resolve();
            return confirmation.promise;
          },
        });
        f.show();
        f.root.elements("button")[0]!.dispatch(new Event("focusin"));
        f.transport.listener!.receive(encodeSpaceMessage({
          kind: "nonce",
          requestId: 2,
          seq: 2n,
          nonce: oldHash,
          expiresAtMs: 60000n,
        }));
        f.submit({ event: event("press"), changes: [] });
        await opened.promise;
        if (changes) {
          f.stage([setHole(1, 1, "later")]);
          f.transport.receive(frame(3n));
          f.scheduler.paint();
        }
        confirmation.resolve({
          payload: "approval",
          key: new Uint8Array(1952),
          signature: new Uint8Array(3309),
        });
        await new Promise<void>((done) => setTimeout(done));
        const text = changes ? "confirmed" : "pending";
        expect(f.submissions).toEqual(["commit"]);
        expect(f.text()).toBe(text);
        f.committedReply.resolve();
        await new Promise<void>((done) => setTimeout(done));
        expect(f.transport.events()).toHaveLength(1);
        expect(f.text()).toBe(text);
        f.scheduler.advance(150);
        expect(f.root.elements("button")[0]!.getAttribute("aria-busy"))
          .toBe(changes ? "true" : null);
        await f.host.close();
      });
    }

    it("clears a retiring view before the worker replies", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      f.show();
      f.submit({ event: event("choice"), changes: [] });
      expect(f.text()).toBe("pending");
      f.host.unmount(1);
      expect(f.text()).toBe("confirmed");
      f.committedReply.resolve();
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      expect(f.transport.events()).toEqual([]);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("paints the other views when the reply's own view has closed", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      f.submit({
        event: event("closed"),
        changes: [setHole(1, 0, "next"), { kind: "Baseline" }],
      }, 2);
      f.host.unmount(2);
      f.committedReply.resolve();
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      expect(f.text()).toBe("next");
      expect(f.transport.events()).toEqual([]);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("drops the preview on disconnect before the reply", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      f.show();
      f.submit({ event: event("choice"), changes: [] });
      expect(f.text()).toBe("pending");
      f.transport.setConnected(false);
      expect(f.text()).toBe("confirmed");
      f.committedReply.resolve();
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      expect(f.text()).toBe("confirmed");
      expect(f.transport.events()).toEqual([]);
      await f.host.close();
    });

    it("restores the choice when the worker declines the gesture", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      f.show();
      f.submit({ changes: [refused("choice", { class: "invalid" })] });
      expect(f.text()).toBe("pending");
      f.committedReply.resolve();
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      expect(f.text()).toBe("confirmed");
      expect(f.transport.events()).toEqual([]);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });
  });

  describe("an event for which the server lacked a value", () => {
    const lacks: EventOutcome = {
      kind: "rejected",
      clientEventId: id("mine"),
      reason: { class: "dependency" },
    };

    function pressed(unanswered: boolean) {
      const outcomes: string[] = [];
      const restated: EventMessage[] = [];
      const f = fixture(undefined, {
        onOutcome: ({ kind }) => outcomes.push(kind),
        onRestated: (event) => restated.push(event),
      });
      f.show();
      f.transport.setConnected(false);
      reopen(f.transport, ["base", "called-values", "unanswered-events"]);
      f.scheduler.paint();
      f.submit({ event: event("mine"), changes: [], unanswered });
      let seq = 2n;
      const answer = (outcomes: EventOutcome[], ...changes: Change[]) => {
        f.stage(changes);
        f.transport.receive(frame(seq++, outcomes));
        f.scheduler.paint();
      };
      return { ...f, outcomes, restated, answer };
    }

    it("is sent again with the value that the core states later", async () => {
      const f = pressed(true);
      f.answer([lacks]);
      f.scheduler.advance(60000);
      expect(f.transport.events()).toHaveLength(1);
      expect(f.outcomes).toEqual(["busy"]);

      const stated = { ...event("mine"), sessionValues: Uint8Array.of(9) };
      f.answer([], { kind: "Restated", event: stated });
      expect(f.restated).toEqual([stated]);
      expect(f.transport.events().map((event) => event.sessionValues)).toEqual([
        event("mine").sessionValues,
        stated.sessionValues,
      ]);

      // It names no other event now, so this answer is final.
      f.answer([lacks], refused("mine", lacks.reason));
      expect(f.outcomes).toEqual(["busy", "rejected"]);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("waits for the core on a connection to a server that reads no such event", async () => {
      const f = pressed(true);
      f.answer([committed("mine")]);
      f.transport.setConnected(false);
      f.submit({ event: event("later"), changes: [], unanswered: true });
      reopen(f.transport, ["base", "called-values"]);
      f.scheduler.paint();
      f.scheduler.advance(60000);
      expect(f.eventValues).toEqual([3, 1]);
      expect(f.transport.events()).toEqual([event("mine")]);
      expect(f.outcomes).toEqual(["committed", "busy"]);

      const stated = { ...event("later"), sessionValues: Uint8Array.of(9) };
      f.stage([{ kind: "Restated", event: stated }]);
      f.transport.receive(frame(2n));
      f.scheduler.paint();
      expect(f.restated).toEqual([stated]);
      expect(f.transport.events()).toEqual([event("mine"), stated]);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("is refused if it names no other event, or if the core gives it up", async () => {
      for (const unanswered of [false, true]) {
        const f = pressed(unanswered);
        f.answer([lacks], refused("mine", lacks.reason));
        expect(f.outcomes.at(-1)).toBe("rejected");
        expect(f.transport.events()).toHaveLength(1);
        expect(f.errors).toEqual([]);
        await f.host.close();
      }
    });

    it("is refused when the page closes the view that knows the value", async () => {
      const f = pressed(true);
      f.answer([lacks]);
      f.host.unmount(1);
      expect(f.outcomes).toEqual(["busy", "rejected"]);
      await f.host.close();
    });
  });

  it("opens the result of a press that the server did not run at first", async () => {
    const opened: string[] = [];
    const f = fixture(undefined, {
      renderer: { onOpenAddress: (address) => opened.push(address) },
    });
    f.show();
    f.gestures.push({ event: event("mine"), changes: [], subId: 1 });
    const button = f.root.elements("button")[0]!;
    button.dispatch(trusted(new CustomEvent("click"), button));
    const { clientEventId } = event("mine");
    f.transport.receive(
      frame(2n, [{ kind: "busy", clientEventId, retryAfterMs: 5 }]),
    );
    expect(opened).toEqual([]);
    f.transport.receive(frame(3n, [{
      kind: "committed",
      clientEventId,
      generation: 1n,
      positions: { space: 11n },
      result: {
        kind: "value",
        value: { kind: "ref", value: ROW_ADDRESS.slice(-64) },
      },
      minted: [],
      opened: ROW_ADDRESS,
    }]));
    expect(opened).toEqual([ROW_ADDRESS]);
    expect(f.errors).toEqual([]);
    await f.host.close();
  });

  describe("texts that a component has sent", () => {
    /** Sends a text, and returns how often the component has it back. */
    function send(result: Parameters<ReturnType<typeof fixture>["submit"]>[0]) {
      const f = fixture();
      f.show();
      const texts = { restored: 0 };
      f.submit(result, 1, () => texts.restored++);
      let seq = 2n;
      const answer = (outcome: EventOutcome, ...changes: Change[]) => {
        f.stage(changes);
        f.transport.receive(frame(seq++, [outcome]));
        f.scheduler.paint();
      };
      return { ...f, texts, answer };
    }

    it("returns the text when the page refuses to send it", async () => {
      const f = send({
        changes: [refusedGesture({ class: "handler" })],
      });
      expect(f.texts.restored).toBe(1);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("returns the text once when the server refuses it", async () => {
      const f = send({ event: event("mine"), changes: [] });
      const outcome: EventOutcome = {
        kind: "refused",
        clientEventId: id("mine"),
        generation: 1n,
        reason: { class: "policy" },
      };
      f.answer({ kind: "busy", clientEventId: id("mine"), retryAfterMs: 5 });
      expect(f.texts.restored).toBe(0);
      f.answer(outcome, refused("mine", { class: "policy" }));
      expect(f.texts.restored).toBe(1);
      f.answer(outcome, refused("mine", { class: "policy" }));
      expect(f.texts.restored).toBe(1);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("returns no text that the server has taken", async () => {
      const f = send({ event: event("mine"), changes: [] });
      f.answer(committed("mine"));
      f.answer(committed("other"), refused("mine", { class: "policy" }));
      expect(f.texts.restored).toBe(0);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    for (
      const [answer, outcome] of [
        ["result the server does not disclose", {
          kind: "undisclosed",
          generation: 1n,
        }],
        ["answer the client does not know (T-CONN-19)", { kind: "unknown" }],
      ] as const
    ) {
      it("returns no text whose " + answer, async () => {
        const f = send({ event: event("mine"), changes: [] });
        f.answer({ ...outcome, clientEventId: id("mine") });
        f.answer(committed("other"), refused("mine", { class: "policy" }));
        expect(f.texts.restored).toBe(0);
        await f.host.close();
      });
    }

    it("returns no text to a handler that only changes the page", async () => {
      // The reply also has the late refusal of another message.
      const f = send({
        changes: [
          refused("other", { class: "policy" }),
          setHole(1, 0, "local"),
        ],
      });
      expect(f.text()).toBe("local");
      expect(f.texts.restored).toBe(0);
      await f.host.close();
    });
  });

  it("gives a new session the values of the tab once", async () => {
    const f = fixture();
    f.show();
    f.open(2);
    f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
    f.scheduler.paint();
    const values = Uint8Array.of(1, 2, 3);
    f.resumed.set(1, values);
    const reconnect = () => {
      const before = f.transport.subscriptions().length;
      f.transport.setConnected(false);
      f.transport.setConnected(true);
      return f.transport.subscriptions().slice(before);
    };
    const provenance = new Uint8Array(16).fill(1);
    const resumed = reconnect();
    expect(resumed.map((s) => s.sessionValues)).toEqual([values, undefined]);
    expect(resumed.map((s) => s.provenance)).toEqual([provenance, undefined]);
    // This connection drops too, before the server has answered.
    const [again, other] = reconnect();
    expect(again!.sessionValues).toEqual(values);
    expect(again!.provenance).toEqual(provenance);
    f.transport.receive(first(again!, 1n));
    f.transport.receive(first(other!, 2n));
    f.resumed.clear();
    const without = reconnect();
    expect(without.map((s) => s.sessionValues)).toEqual([undefined, undefined]);
    expect(without.every((s) => s.positions)).toBe(true);
    f.transport.receive(first(without[0]!, 1n));
    f.transport.receive(first(without[1]!, 2n));
    // The page holds a value that it cannot send, so changes are not enough.
    f.resumed.set(1, new Uint8Array());
    const [withheld, unchanged] = reconnect();
    expect(withheld!.positions).toBeUndefined();
    expect(withheld!.provenance).toBeUndefined();
    expect(unchanged!.positions).toBeDefined();
    f.resumed.clear();
    const [unanswered] = reconnect();
    expect(unanswered!.positions).toBeUndefined();
    f.transport.receive(first(unanswered!, 1n));
    expect(reconnect()[0]!.positions).toBeDefined();
    expect(f.errors).toEqual([]);
    await f.host.close();
  });

  describe("a press that waits for the answer to an earlier one", () => {
    const wait = (number: number, name: string, ...earlier: string[]) => ({
      subId: 1,
      number,
      id: id(name),
      repeats: false,
      earlier: earlier.map(id),
    });
    const outdated: Change = {
      kind: "Refused",
      event: undefined,
      reason: { class: "evidence" },
    };

    it("goes to the core again after the answer and its paint", () => {
      const f = fixture();
      f.show();
      f.submit({ event: event("one"), changes: [] });
      f.submit({ wait: wait(2, "two", "one"), changes: [] });
      f.submit({ event: event("three"), changes: [] });
      expect(f.transport.events().map((sent) => sent.clientEventId))
        .toEqual([id("one"), id("three")]);

      f.gestures.push({ event: event("two"), subId: 1, changes: [] });
      f.stage([setHole(1, 0, "emptied")]);
      let shown: string | undefined;
      f.onTick(() => {
        shown = f.text();
      });
      f.transport.receive(frame(2n, [committed("three")]));
      expect(f.again).toEqual([]);
      f.transport.receive(frame(3n, [committed("one")]));
      expect(shown).toBe("confirmed");
      expect(f.host.unentered).toEqual([]);
      expect(f.text()).toBe("emptied");
      expect(f.again).toEqual([2]);
      expect(f.transport.events().at(-1)!.clientEventId).toBe(id("two"));
      expect(f.errors).toEqual([]);
    });

    it("waits also on the page that the server drew", async () => {
      const waiting = Promise.withResolvers<void>();
      const f = fixture(undefined, {
        onGesture: () => ({
          waiting: (held) => {
            if (held) waiting.resolve();
          },
          finish: () => {},
        }),
      });
      const worker = Promise.withResolvers<Bytes>();
      f.onDeliver(() => worker.promise);
      f.open();
      f.paint([mountScreen, setHole(1, 0, "sent"), { kind: "Baseline" }]);
      f.submit({ event: event("one"), changes: [] });
      f.submit({ wait: wait(2, "two", "one"), changes: [] });
      expect(f.submissions).toEqual([]);
      f.onDeliver(() => success());
      worker.resolve(success());
      await waiting.promise;
      expect(f.host.unentered).toHaveLength(1);
      expect(f.transport.events()).toHaveLength(1);
      expect(f.again).toEqual([]);
      f.gestures.push({ event: event("two"), subId: 1, changes: [] });
      f.transport.receive(frame(2n, [committed("one")]));
      expect(f.again).toEqual([2]);
      expect(f.transport.events()).toHaveLength(2);
      expect(f.redrawn).toBe(0);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("keeps the order of several presses", () => {
      const f = fixture();
      f.show();
      f.submit({ event: event("one"), changes: [] });
      f.submit({ wait: wait(2, "two", "one"), changes: [] });
      f.submit({ wait: wait(3, "three", "one", "two"), changes: [] });
      f.gestures.push({ event: event("two"), subId: 1, changes: [] });
      f.transport.receive(frame(2n, [committed("one")]));
      expect(f.again).toEqual([2]);
      f.gestures.push({ event: event("three"), subId: 1, changes: [] });
      f.transport.receive(frame(3n, [committed("two")]));
      expect(f.again).toEqual([2, 3]);
      expect(f.transport.events()).toHaveLength(3);
      expect(f.errors).toEqual([]);
    });

    it("keeps a later press behind two that go out together", () => {
      const f = fixture();
      f.show();
      f.submit({ event: event("one"), changes: [] });
      f.submit({ wait: wait(2, "two", "one"), changes: [] });
      f.submit({ wait: wait(3, "three", "one"), changes: [] });
      f.submit({ wait: wait(4, "four", "one", "three"), changes: [] });
      for (const name of ["two", "three", "four"]) {
        f.gestures.push({ event: event(name), subId: 1, changes: [] });
      }
      f.transport.receive(frame(2n, [committed("one")]));
      expect(f.again).toEqual([2, 3]);
      f.transport.receive(frame(3n, [committed("two"), committed("three")]));
      expect(f.again).toEqual([2, 3, 4]);
      expect(f.errors).toEqual([]);
    });

    it("shows the message of its handler, also for a repeated press", () => {
      const own: Change = {
        kind: "Refused",
        event: undefined,
        reason: { class: "handler", detail: "The list is full." },
      };
      for (const repeats of [false, true]) {
        const f = fixture();
        f.show();
        f.submit({ event: event("one"), changes: [] });
        f.submit({ wait: { ...wait(2, "two", "one"), repeats }, changes: [] });
        f.gestures.push({ changes: [own] });
        f.transport.receive(frame(2n, [committed("one")]));
        expect(f.notices).toEqual([own]);
      }
    });

    it("ends if it waits again for a press that nobody holds", () => {
      const states: string[] = [];
      const f = fixture(undefined, {
        onGesture: () => ({
          waiting: (held) => states.push(held ? "held" : "retry"),
          finish: () => states.push("done"),
        }),
      });
      f.show();
      f.gestures.push({ wait: wait(2, "two", "gone"), changes: [] });
      f.submit({ wait: wait(3, "three", "gone"), changes: [] });
      expect(f.again).toEqual([2]);
      expect(states).toEqual(["held", "retry", "done"]);
      expect(f.notices).toEqual([outdated]);
      expect(f.errors).toEqual([]);
    });

    it("takes back its preview if it ends without an event", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      f.show();
      f.gestures.push({ wait: wait(2, "two", "gone"), changes: [] });
      f.submit({ wait: wait(3, "three", "gone"), changes: [] });
      expect(f.text()).toBe("pending");
      f.committedReply.resolve();
      await new Promise<void>((done) => setTimeout(done));
      expect(f.text()).toBe("confirmed");
      expect(f.transport.events()).toEqual([]);
      expect(f.notices).toHaveLength(1);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("drops a wait that arrives after the view has ended", async () => {
      const done = Promise.withResolvers<void>();
      const held: boolean[] = [];
      const f = fixture(undefined, {
        pendingDisplay: true,
        onGesture: () => ({
          waiting: (state) => held.push(state),
          finish: () => done.resolve(),
        }),
      });
      f.show();
      f.submit({ wait: wait(2, "two", "gone"), changes: [] });
      f.host.unmount(1);
      f.committedReply.resolve();
      await done.promise;
      expect(held).toEqual([]);
      expect(f.again).toEqual([]);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("ends with a refused subscription", () => {
      const f = fixture();
      f.show();
      f.submit({ event: event("one"), changes: [] });
      f.submit({ wait: wait(2, "two", "one"), changes: [] });
      f.transport.receive(frame(3n));
      const { requestId } = f.transport.subscriptions().at(-1)!;
      f.transport.receive({
        kind: "refusal",
        seq: 4n,
        subId: 1,
        requestId,
        reason: "refused",
      });
      f.scheduler.paint();
      f.transport.receive(frame(5n, [committed("one")]));
      f.scheduler.paint();
      expect(f.again).toEqual([]);
      expect(f.root.elements("button")[0]?.getAttribute("aria-busy") ?? null)
        .toBe(null);
    });

    it("tells the person that the page changed, unless the press repeats another", () => {
      for (const repeats of [false, true]) {
        let outcome: SubmitResult | undefined;
        const f = fixture(undefined, {
          onGesture: () => ({
            waiting: () => {},
            finish: (reply) => outcome = reply,
          }),
        });
        f.show();
        f.submit({ event: event("one"), changes: [] });
        f.submit({ wait: { ...wait(2, "two", "one"), repeats }, changes: [] });
        f.gestures.push({ changes: [setHole(1, 0, "next"), outdated] });
        f.transport.receive(frame(2n, [committed("one")]));
        expect(f.text()).toBe("next");
        expect(outcome?.changes).toContainEqual(outdated);
        expect(f.notices).toEqual(repeats ? [] : [outdated]);
        expect(f.transport.events()).toHaveLength(1);
        expect(f.root.elements("button")[0]!.getAttribute("aria-busy"))
          .toBe(null);
        expect(f.errors).toEqual([]);
      }
    });

    it("marks its control until it has an answer or ends", () => {
      const f = fixture();
      f.show();
      const button = f.root.elements("button")[0]!;
      f.submit({ event: event("one"), changes: [setHole(1, 0, "predicted")] });
      f.submit({ wait: wait(2, "two", "one"), changes: [] });
      f.scheduler.advance(150);
      expect(button.getAttribute("aria-busy")).toBe("true");
      f.gestures.push({ event: event("two"), subId: 1, changes: [] });
      f.transport.receive(frame(2n, [committed("one")]));
      expect(button.getAttribute("aria-busy")).toBe("true");
      f.transport.receive(frame(3n, [committed("two")]));
      f.scheduler.paint();
      expect(button.getAttribute("aria-busy")).toBe(null);
      expect(f.errors).toEqual([]);
    });

    it("ends with its view", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      f.submit({ event: event("one"), changes: [] }, 2);
      f.submit({ wait: wait(2, "two", "one"), changes: [] });
      f.host.unmount(1);
      f.transport.receive(frame(3n, [committed("one")]));
      expect(f.again).toEqual([]);
      expect(f.errors).toEqual([]);
    });
  });

  describe("the sign on a pressed control", () => {
    function pressed(...changes: Change[]) {
      const f = fixture();
      f.show();
      f.submit({ event: event("press"), changes });
      return {
        ...f,
        busy: () => f.root.elements("button")[0]!.getAttribute("aria-busy"),
      };
    }

    for (
      const outcome of [
        committed("press"),
        {
          kind: "refused",
          clientEventId: event("press").clientEventId,
          generation: 1n,
          reason: { class: "policy" },
        },
      ] as EventOutcome[]
    ) {
      it(`appears after a short wait and ends when the event is ${outcome.kind}`, () => {
        const f = pressed();
        f.scheduler.advance(149);
        expect(f.busy()).toBe(null);
        f.scheduler.advance(1);
        expect(f.busy()).toBe("true");
        f.transport.receive(frame(2n, [outcome]));
        expect(f.busy()).toBe(null);
        expect(f.errors).toEqual([]);
      });
    }

    it("does not appear when the answer is quick", () => {
      const f = pressed();
      f.transport.receive(frame(2n, [committed("press")]));
      f.scheduler.advance(150);
      expect(f.busy()).toBe(null);
    });

    it("does not appear when the page shows the result at once", () => {
      const f = pressed(setHole(1, 0, "predicted"));
      f.scheduler.advance(150);
      expect(f.text()).toBe("predicted");
      expect(f.busy()).toBe(null);
    });

    it("does not appear when the result comes with an earlier change", () => {
      const f = fixture();
      f.show();
      f.transport.receive(frame(2n));
      f.submit({
        event: event("press"),
        changes: [setHole(1, 0, "predicted")],
      });
      f.scheduler.advance(150);
      expect(f.root.elements("button")[0]!.getAttribute("aria-busy"))
        .toBe(null);
    });

    it("does not appear when a confirmed press shows its result at once", async () => {
      const f = fixture(undefined, {
        prepare: true,
        confirmReview: () =>
          Promise.resolve({
            payload: "approval",
            key: new Uint8Array(1952),
            signature: new Uint8Array(3309),
          }),
      });
      f.show();
      const button = f.root.elements("button")[0]!;
      button.dispatch(new Event("focusin"));
      f.transport.listener!.receive(encodeSpaceMessage({
        kind: "nonce",
        requestId: 2,
        seq: 2n,
        nonce: oldHash,
        expiresAtMs: 60000n,
      }));
      f.submit({
        event: event("press"),
        changes: [setHole(1, 0, "predicted")],
      });
      await new Promise<void>((resolve) => setTimeout(resolve));
      expect(f.transport.events()).toHaveLength(1);
      expect(f.text()).toBe("confirmed");
      f.committedReply.resolve();
      await new Promise<void>((resolve) => setTimeout(resolve));
      f.scheduler.advance(150);
      expect(f.text()).toBe("predicted");
      expect(button.getAttribute("aria-busy")).toBe(null);
      await f.host.close();
    });

    it("stays while the event waits for the server or the connection", () => {
      const f = pressed();
      f.transport.receive(frame(2n, [{
        kind: "busy",
        clientEventId: event("press").clientEventId,
        retryAfterMs: 1000,
      }]));
      f.scheduler.advance(150);
      expect(f.busy()).toBe("true");
      f.transport.setConnected(false);
      f.scheduler.advance(20_000);
      expect(f.busy()).toBe("true");
    });

    it("leaves a control with its own pending text alone", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      f.show();
      f.submit({ event: event("choice"), changes: [] });
      f.committedReply.resolve();
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      f.scheduler.advance(150);
      expect(f.text()).toBe("pending");
      expect(f.root.elements("button")[0]!.getAttribute("aria-busy"))
        .toBe(null);
      await f.host.close();
    });
  });

  describe("a text field with unanswered gestures", () => {
    /** Delivers outcomes with the value that the server's view shows. */
    function answers(options: { readonly pendingDisplay?: boolean } = {}) {
      const f = fixture(undefined, { editor: true, ...options });
      f.show();
      let seq = 1n;
      const deliver = (value: string, ...outcomes: EventOutcome[]) => {
        f.onDeliver(() => {
          f.stage([setHole(1, 0, value)]);
          return success();
        });
        f.transport.receive(frame(++seq, outcomes));
      };
      return {
        ...f,
        deliver,
        answer(value: string, ...outcomes: EventOutcome[]) {
          deliver(value, ...outcomes);
          f.scheduler.paint();
        },
      };
    }
    const typed = (value: string) => ({
      event: event(value),
      changes: [setHole(1, 0, value)],
    });

    it("keeps later letters when an answer shows an earlier text", () => {
      const f = answers();
      for (const value of ["M", "Mi"]) f.type(value, typed(value));
      f.answer("M", committed("M"));
      expect(f.typed()).toBe("Mi");
      f.type("Mil", typed("Mil"));
      f.answer("Mi", committed("Mi"));
      expect(f.typed()).toBe("Mil");
      f.answer("Mil", committed("Mil"));
      expect(f.typed()).toBe("Mil");
      expect(f.errors).toEqual([]);
    });

    for (const next of ["letter", "button"] as const) {
      it(`keeps the text when an answer is unpainted at the next ${next}`, () => {
        const f = answers();
        // Only the server computes the field, so the core predicts nothing.
        for (const value of ["M", "Mi"]) {
          f.type(value, { event: event(value), changes: [] });
        }
        f.deliver("M", committed("M"));
        const text = next === "letter" ? "Mil" : "Mi";
        const result = { event: event("next"), changes: [] };
        if (next === "letter") f.type(text, result);
        else f.submit(result);
        expect(f.typed()).toBe(text);
        f.scheduler.paint();
        expect(f.typed()).toBe(text);
        f.answer(text, committed("Mi"), committed("next"));
        expect(f.typed()).toBe(text);
        expect(f.errors).toEqual([]);
      });
    }

    it("keeps a letter typed while the view waits for a new baseline", () => {
      const f = answers();
      for (const value of ["M", "Mi"]) {
        f.type(value, { event: event(value), changes: [] });
      }
      f.deliver("M", committed("M"));
      // The missing message starts a recovery, which paints nothing.
      f.transport.receive(frame(5n));
      f.type("Mil", { event: event("Mil"), changes: [] });
      expect(f.typed()).toBe("Mil");
      f.scheduler.paint();
      expect(f.typed()).toBe("Mil");
      expect(f.errors).toEqual([]);
    });

    it("tells the core how old a gesture is that waits for a paint", () => {
      const f = answers();
      f.type("M", typed("M"));
      // The core is painting another page when a frame and the gesture arrive.
      // The frame is painted before the gesture, because the field is edited.
      f.onTick(() => {
        f.onTick(() => {});
        f.transport.receive(frame(3n));
        f.submit({ event: event("save"), changes: [] });
      });
      f.stage([{ kind: "Baseline" }]);
      f.transport.receive(frame(2n));
      f.scheduler.paint();
      expect(f.waited).toEqual([0, 0, 1]);
      expect(f.overtaken).toEqual([0, 1]);
      f.transport.receive(frame(4n));
      f.scheduler.paint();
      expect(f.waited).toEqual([0, 0, 1, 0]);
      expect(f.errors).toEqual([]);
    });

    it("keeps a field empty that a later gesture cleared", () => {
      const f = answers();
      f.type("Milk", typed("Milk"));
      f.submit({ event: event("save"), changes: [setHole(1, 0, "")] });
      expect(f.typed()).toBe("");
      f.answer("Milk", committed("Milk"));
      expect(f.typed()).toBe("");
      f.answer("", committed("save"));
      expect(f.typed()).toBe("");
    });

    it("clears a field when a view's deadline passes before the reply", async () => {
      // The worker answers each gesture in a later turn.
      const f = answers({ pendingDisplay: true });
      f.committedReply.resolve();
      const settle = () => new Promise<void>((done) => setTimeout(done));
      f.type("Milk", typed("Milk"));
      await settle();
      f.expire(f.scheduler.now() + 50);
      f.answer("Milk");
      f.submit({ event: event("save"), changes: [setHole(1, 0, "")] });
      f.scheduler.advance(60);
      await settle();
      expect(f.typed()).toBe("");
      f.scheduler.paint();
      expect(f.typed()).toBe("");
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("draws what has expired while the timers of the page stood still", async () => {
      const f = fixture();
      f.expire(f.scheduler.now() + 50);
      f.show();
      expect(f.text()).toBe("confirmed");
      f.scheduler.time += 60;
      f.stage([setHole(1, 0, "expired")]);
      const drawn = f.host.catchUp();
      expect(f.text()).toBe("expired");
      expect(await drawn).toBe(true);
      expect(f.times.at(-1)).toEqual({ entry: "tick", now: f.scheduler.now() });
      await f.host.close();
      expect(await f.host.catchUp()).toBe(false);
    });

    it("ends the wait for the time's changes when the session closes", async () => {
      const f = fixture();
      f.show();
      const reply = Promise.withResolvers<void>();
      f.onTick(() => reply.promise);
      const first = f.host.catchUp();
      const queued = f.host.catchUp();
      const closed = f.host.close();
      expect(await Promise.all([first, queued])).toEqual([false, false]);
      reply.resolve();
      await closed;
    });

    it("keeps the text that the server did not keep", () => {
      const f = answers();
      const field = f.root.elements("cf-input")[0]!;
      const document = { activeElement: field };
      Object.assign(field, { getRootNode: () => document });
      f.type("Milk", typed("Milk"));
      f.answer("none", {
        ...committed("Milk"),
        notKept: { fields: ["note"], others: false },
      });
      expect(f.typed()).toBe("Milk");
      f.deliver("theirs");
      f.submit({ event: event("next"), changes: [] });
      expect(f.typed()).toBe("Milk");
      f.type("Mint", typed("Mint"));
      f.answer("Mint", committed("Mint"));
      f.answer("theirs");
      expect(f.typed()).toBe("theirs");
      expect(f.errors).toEqual([]);
    });

    it("keeps the text when the server refuses or changes earlier letters", () => {
      const f = answers();
      for (const value of ["Milk", "Mik", "Mi", "Mint"]) {
        f.type(value, typed(value));
      }
      f.answer("Milk", committed("Milk"));
      expect(f.typed()).toBe("Mint");
      const refusal = {
        kind: "refused" as const,
        generation: 1n,
        reason: { class: "policy" as const },
      };
      f.answer("Milk", { ...refusal, clientEventId: id("Mik") });
      f.answer("theirs", committed("Mi"));
      expect(f.typed()).toBe("Mint");
      f.answer("Mint", committed("Mint"));
      expect(f.typed()).toBe("Mint");
    });

    it("stops waiting when a gesture's reply refuses an earlier edit", () => {
      const f = answers();
      f.type("mine", typed("mine"));
      f.answer("theirs");
      expect(f.typed()).toBe("mine");
      f.submit({
        changes: [{ ...refused("mine", { class: "handler" }) }],
      });
      expect(f.typed()).toBe("theirs");
      expect(f.errors).toEqual([]);
    });

    it("shows the latest other value after the last answer", () => {
      const f = answers();
      f.type("mine", typed("mine"));
      f.answer("theirs");
      f.answer("later", {
        kind: "busy",
        clientEventId: id("mine"),
        retryAfterMs: 5,
      });
      expect(f.typed()).toBe("mine");
      f.answer("later", {
        kind: "refused",
        clientEventId: id("mine"),
        generation: 1n,
        reason: { class: "policy" },
      });
      expect(f.typed()).toBe("later");
      f.type("local", { changes: [setHole(1, 0, "local")] });
      f.answer("theirs");
      expect(f.typed()).toBe("theirs");
    });
  });

  it("keeps only a single declared session text refresh local", () => {
    const writer = new FrameWriter("payload");
    writer.u32(1);
    writer.u8(10);
    writer.u32(17);
    writer.bytes(new Uint8Array(32));
    writer.u32(23);
    writer.u8(4);
    writer.text("draft");
    const sessionValues = writer.finish();
    const refresh = { ...event("edit"), handler: 0xffff_ffff, sessionValues };
    const changes = [setHole(1, 0, "draft")];
    const decode = (message: EventMessage, field = 23) =>
      editorCodec(
        {
          ...browserCoreCodec,
          decodeSubmit: () => ({ changes, subId: 1, event: message }),
        },
        refresh.instance,
        [[17, field]],
      ).decodeSubmit(empty);
    expect(decode(refresh).event).toBeUndefined();
    expect(decode(refresh).changes).toBe(changes);
    expect(decode(refresh, 24).event).toBe(refresh);
    const multiple = sessionValues.slice();
    multiple[0] = 2;
    for (
      const message of [
        { ...refresh, handler: 31 },
        { ...refresh, arguments: new Uint8Array(4) },
        { ...refresh, instance: id("other") },
        { ...refresh, sessionValues: multiple },
        { ...refresh, sessionValues: sessionValues.slice(0, -1) },
      ]
    ) {
      expect(decode(message).event).toBe(message);
    }
  });

  describe("whenSettled()", () => {
    it("wakes after journal settlement without another view frame", async () => {
      let pending = true;
      const waiting = Promise.withResolvers<() => void>();
      const f = fixture(undefined, {
        hasPendingReplay(wake) {
          waiting.resolve(wake);
          return pending;
        },
      });
      f.show();
      const settled = f.host.whenSettled();
      const wake = await waiting.promise;
      pending = false;
      wake();
      f.scheduler.paint();
      await settled;
      await f.host.close();
    });

    it("waits for every baseline, the worker reply and the rendered text", async () => {
      const f = fixture();
      f.open();
      const result = spy(() => f.text());
      const settled = f.host.whenSettled().then(result);
      f.scheduler.paint();
      await Promise.resolve();
      expect(result.calls).toHaveLength(0);

      f.open(2);
      f.stage([mountScreen, setHole(1, 0, "first")]);
      f.transport.receive(first(f.transport.subscriptions()[0]!));
      f.scheduler.paint();
      f.scheduler.paint();
      await Promise.resolve();
      expect(result.calls).toHaveLength(0);

      const worker = Promise.withResolvers<Bytes>();
      const delivered = Promise.withResolvers<void>();
      f.onDeliver(() => worker.promise);
      f.onTick(() => delivered.resolve());
      f.stage([setHole(1, 0, "both")]);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      f.scheduler.paint();
      await Promise.resolve();
      expect(result.calls).toHaveLength(0);
      expect(f.text()).toBe("first");
      worker.resolve(success());
      await worker.promise;
      f.scheduler.paint();
      await delivered.promise;
      expect(result.calls).toHaveLength(0);
      f.scheduler.paint();
      expect(await settled).toBe("both");
      await f.host.close();
    });

    it("extends a pending flush across busy, committed and refused actions", async () => {
      const f = fixture();
      f.show();
      const result = spy(() => f.text());
      const settled = f.host.whenSettled().then(result);
      f.submit({ event: event("a"), changes: [setHole(1, 0, "predicted")] });
      f.scheduler.paint();
      await Promise.resolve();
      expect(result.calls).toHaveLength(0);
      f.transport.receive(frame(2n, [
        { kind: "busy", clientEventId: id("a"), retryAfterMs: 10 },
      ]));
      f.scheduler.paint();
      f.scheduler.paint();
      await Promise.resolve();
      expect(result.calls).toHaveLength(0);
      f.scheduler.advance(10);
      expect(f.transport.events()).toHaveLength(2);
      f.stage([setHole(1, 0, "committed")]);
      f.transport.receive(frame(3n, [committed("a")]));
      expect(f.text()).toBe("predicted");
      f.scheduler.paint();
      expect(f.text()).toBe("committed");
      f.submit({ event: event("b"), changes: [] });
      f.scheduler.paint();
      await Promise.resolve();
      expect(result.calls).toHaveLength(0);
      f.stage([setHole(1, 0, "refused")]);
      f.transport.receive(frame(4n, [{
        kind: "refused",
        generation: 1n,
        clientEventId: id("b"),
        reason: { class: "policy" },
      }]));
      await Promise.resolve();
      expect(result.calls).toHaveLength(0);
      f.scheduler.paint();
      f.scheduler.paint();
      expect(await settled).toBe("refused");
      await f.host.close();
    });

    it("rejects a refused initial subscription instead of reporting a ready view", async () => {
      const f = fixture();
      f.open();
      const settled = f.host.whenSettled();
      f.transport.receive({
        kind: "refusal",
        seq: 1n,
        subId: 1,
        requestId: f.transport.subscriptions()[0]!.requestId,
        reason: "refused",
      });
      f.scheduler.paint();
      await expect(settled).rejects.toThrow(
        "This page does not exist, or you cannot open it.",
      );
      await f.host.close();
    });

    it("rejects callers when the view closes before the next paint", async () => {
      const f = fixture();
      f.show();
      const settled = f.host.whenSettled();
      const closing = f.host.close();
      await expect(settled).rejects.toThrow("Row session closed");
      await closing;
      await expect(f.host.whenSettled()).rejects.toThrow("Row session closed");
      expect(f.scheduler.frames.size).toBe(0);
    });
  });

  describe("source on demand", () => {
    const bundle = {
      entry: "a.ts",
      modules: new Map([["a.ts", Uint8Array.of(65)]]),
    };
    const missing = { kind: "no-source", planHash: oldHash } as const;
    const denied = {
      kind: "refused",
      planHash: newHash,
      reason: "refused",
    } as const;
    const diagnostic = {
      severity: "error",
      file: "a.ts",
      line: 9,
      column: 4,
      rule: "D16",
      message: "limit",
    } as const;

    it("correlates concurrent reads and saves across view frames and ignores unrelated replies", async () => {
      const f = fixture();
      f.show();
      const firstRead = f.host.fetchSource(oldHash);
      const save = f.host.savePattern({ ...bundle, expectedPlanHash: newHash });
      const secondRead = f.host.fetchSource(newHash);
      expect(f.transport.sent.slice(1)).toEqual([
        { kind: "source", requestId: 2, space: id("space"), planHash: oldHash },
        {
          kind: "save",
          requestId: 3,
          space: id("space"),
          bundle,
          lockMode: "init",
          expectedPlanHash: newHash,
        },
        { kind: "source", requestId: 4, space: id("space"), planHash: newHash },
      ]);
      f.transport.receive({
        kind: "bundle",
        seq: 2n,
        requestId: 3,
        result: missing,
      });
      f.transport.receive({
        kind: "bundle",
        seq: 3n,
        requestId: 4,
        result: denied,
      });
      f.transport.receive({
        kind: "bundle",
        seq: 4n,
        requestId: 999,
        result: denied,
      });
      f.transport.receive(frame(5n));
      f.transport.receive({
        kind: "saved",
        seq: 6n,
        requestId: 3,
        result: { kind: "rejected", diagnostics: [diagnostic] },
      });
      f.transport.receive({
        kind: "bundle",
        seq: 7n,
        requestId: 2,
        result: missing,
      });
      expect(await firstRead).toEqual(missing);
      expect(await secondRead).toEqual(denied);
      expect(await save).toEqual({
        kind: "rejected",
        diagnostics: [diagnostic],
      });
      expect(f.deliveries.map((message) => message.seq)).toEqual([1n, 5n]);
      expect(f.entries).toEqual(["deliver", "tick", "deliver"]);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("retries the same snapshot after the requested delay and returns the installed hashes and lock", async () => {
      const f = fixture();
      f.show();
      const bytes = Uint8Array.of(65);
      const save = f.host.savePattern({
        ...bundle,
        modules: new Map([["a.ts", bytes]]),
        lock: Uint8Array.of(1),
      });
      const original = f.transport.sent.at(-1);
      if (original?.kind !== "save") throw new Error("Missing save");
      expect(original.lockMode).toBe("update");
      bytes[0] = 66;
      f.transport.receive({
        kind: "saved",
        seq: 2n,
        requestId: original.requestId,
        result: { kind: "busy", retryAfterMs: 100 },
      });
      f.scheduler.advance(99);
      expect(f.transport.sent).toHaveLength(2);
      f.scheduler.advance(1);
      expect(f.transport.sent.slice(1)).toEqual([original, original]);
      expect(original.bundle.modules.get("a.ts")).toEqual(Uint8Array.of(65));
      const result = {
        kind: "accepted",
        outcome: {
          kind: "committed",
          requestId: original.requestId,
          generation: 1n,
          positions: { space: 1n },
          minted: [],
          result: { kind: "value", value: { kind: "unit" } },
        },
        planHash: newHash,
        subPlanHashes: [oldHash],
        lock: Uint8Array.of(2),
        diagnostics: [{ ...diagnostic, severity: "notice" }],
      } as const;
      f.transport.receive({
        kind: "saved",
        seq: 3n,
        requestId: original.requestId,
        result,
      });
      expect(await save).toEqual(result);
      expect(f.entries).toEqual(["deliver", "tick"]);
      expect(f.scheduler.timers.size).toBe(0);
      await f.host.close();
    });

    it("repeats a read of a busy space after the delay the server names", async () => {
      const f = fixture();
      f.show();
      const read = f.host.fetchSource(oldHash);
      const original = f.transport.sent.at(-1);
      if (original?.kind !== "source") throw new Error("Missing read");
      const { requestId } = original;
      const busy = (seq: bigint, requestId: number) =>
        f.transport.receive({
          kind: "refusal",
          seq,
          subId: 0,
          requestId,
          reason: "busy",
          retryAfterMs: 100,
        });
      busy(2n, requestId);
      f.scheduler.advance(99);
      expect(f.transport.sent).toHaveLength(2);
      f.scheduler.advance(1);
      expect(f.transport.sent.slice(1)).toEqual([original, original]);
      const result = {
        kind: "refused",
        reason: "refused",
        planHash: oldHash,
      } as const;
      f.transport.receive({ kind: "bundle", seq: 3n, requestId, result });
      expect(await read).toEqual(result);

      const interrupted = f.host.fetchSource(oldHash);
      busy(4n, requestId + 1);
      f.transport.setConnected(false);
      await expect(interrupted).rejects.toThrow("disconnected");
      expect(f.scheduler.timers.size).toBe(0);
      await f.host.close();
    });

    it("cancels reads and delayed saves on disconnect without replay on reconnect", async () => {
      const f = fixture();
      f.show();
      const read = f.host.fetchSource(oldHash);
      const save = f.host.savePattern(bundle);
      f.transport.receive({
        kind: "saved",
        seq: 2n,
        requestId: 3,
        result: { kind: "busy", retryAfterMs: 60 },
      });
      f.transport.setConnected(false);
      await expect(read).rejects.toThrow("disconnected");
      await expect(save).rejects.toThrow("disconnected");
      await expect(f.host.fetchSource(oldHash)).rejects.toThrow("disconnected");
      expect(f.scheduler.timers.size).toBe(0);
      f.transport.setConnected(true);
      f.scheduler.advance(100);
      expect(f.transport.sent.map((m) => m.kind)).toEqual([
        "subscribe",
        "source",
        "save",
        "subscribe",
      ]);
      const next = f.host.fetchSource(oldHash);
      f.transport.receive({
        kind: "bundle",
        seq: 1n,
        requestId: 2,
        result: missing,
      });
      const closed = f.host.close();
      await expect(next).rejects.toThrow("closed");
      await closed;
    });

    it("rejects ambiguous spaces, mismatched hashes, failed sends and sequence gaps", async () => {
      const f = fixture();
      f.show();
      f.open(2, "other");
      await expect(f.host.fetchSource(oldHash)).rejects.toThrow("Specify");
      await expect(f.host.savePattern(bundle)).rejects.toThrow("Specify");
      const read = f.host.fetchSource(oldHash, id("other"));
      const request = f.transport.sent.at(-1);
      if (request?.kind !== "source") throw new Error("Missing source request");
      expect(request.space).toBe(id("other"));
      f.transport.receive({
        kind: "bundle",
        seq: 2n,
        requestId: request.requestId,
        result: denied,
      });
      await expect(read).rejects.toThrow("plan hash");
      f.transport.connected = false;
      await expect(f.host.savePattern({ ...bundle, space: id("other") }))
        .rejects.toThrow("not sent");
      f.transport.connected = true;
      const gap = f.host.fetchSource(oldHash, id("other"));
      f.transport.receive(frame(4n));
      await expect(gap).rejects.toThrow("sequence gap");
      expect(f.transport.subscriptions()).toHaveLength(4);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });
  });

  describe("gestures and frames", () => {
    it("draws a first view that carries its changes before the worker replies", async () => {
      const delivered = Promise.withResolvers<void>();
      const f = fixture(undefined, {
        paired: true,
        onLoadingChange: (_, loading) => loading || delivered.resolve(),
      });
      const worker = Promise.withResolvers<Bytes>();
      f.onDeliver(() => worker.promise);
      f.open();
      f.paint([mountScreen, setHole(1, 0, "sent")]);
      expect(f.text()).toBe("sent");
      // Unchanged state gives the worker nothing to draw again.
      const drawn = f.root.elements("span")[0];
      worker.resolve(success());
      await delivered.promise;
      f.scheduler.paint();
      expect(f.text()).toBe("sent");
      expect(f.root.elements("span")[0]).toBe(drawn);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("lets the core draw a first view whose changes it cannot read", async () => {
      const f = fixture();
      f.open();
      const list = new FrameWriter("payload");
      list.u32(0);
      list.u32(2);
      list.u8(13);
      list.u8(0xff);
      f.stage([mountScreen, setHole(1, 0, "rendered"), { kind: "Baseline" }]);
      f.transport.receive({
        ...first(f.transport.subscriptions()[0]!),
        changes: list.finish(),
      });
      expect(f.root.elements()).toEqual([]);
      expect(f.deliveries).toEqual([
        expect.not.objectContaining({ changes: expect.anything() }),
      ]);
      f.scheduler.paint();
      expect(f.text()).toBe("rendered");
      expect(f.redrawn).toBe(0);
      expect(f.issues).toEqual([]);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("renders an isolated worker delivery before the next animation frame", async () => {
      const painted = Promise.withResolvers<void>();
      const f = fixture(undefined, {
        paired: true,
        onTick: () => {
          if (f.text() === "updated") painted.resolve();
        },
      });
      f.show();
      f.scheduler.paint();
      f.entries.length = 0;
      f.stage([setHole(1, 0, "updated")]);
      f.transport.receive(frame(2n));
      f.scheduler.advance(5);
      expect(f.entries).toEqual(["deliver", "tick"]);
      await painted.promise;
      expect(f.times.at(-1)).toEqual({ entry: "tick", now: 1005 });
      f.scheduler.paint();
      expect(f.entries).toEqual(["deliver", "tick"]);
      await f.host.close();
    });

    it("replaces the server's first view if the worker renders another one", async () => {
      const f = fixture();
      f.open();
      f.paint([mountScreen, setHole(1, 0, "sent"), { kind: "Baseline" }]);
      expect(f.text()).toBe("sent");
      f.install(oldHash);
      f.stage([
        { kind: "Unmount", instance: 0 },
        mountScreen,
        setHole(1, 0, "rendered"),
        { kind: "Baseline" },
      ]);
      f.scheduler.paint();
      expect(f.root.elements("span")).toHaveLength(1);
      expect(f.text()).toBe("rendered");
      expect(f.redrawn).toBe(1);
      expect(f.issues).toEqual([]);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    describe("a gesture on the server's first view that the worker replaces", () => {
      function drawn(options?: Parameters<typeof fixture>[1]) {
        const f = fixture(undefined, options);
        f.open();
        f.paint([
          mountScreen,
          setHole(1, 0, "sent"),
          ...(options?.editor
            ? []
            : [...item("a", 2, "A"), ...item("b", 3, "B")]),
        ]);
        return f;
      }
      const changed = {
        kind: "Refused",
        event: undefined,
        reason: { class: "evidence" },
      };

      it("reaches its own row after a new one took its number", async () => {
        const f = drawn();
        f.redraw([
          mountScreen,
          setHole(1, 0, "rendered"),
          ...item("new", 2, "New"),
          ...item("a", 3, "A"),
          ...item("b", 4, "B"),
          { kind: "Baseline" },
        ]);
        f.submit(
          { event: event("press"), changes: [] },
          1,
          undefined,
          f.root.elements("li")[0],
        );
        expect(f.text()).toBe("rendered");
        expect(f.named).toEqual([3]);
        // The number belongs to the screen after the new baseline.
        expect(f.overtaken).toEqual([0]);
        expect(f.transport.events()).toHaveLength(1);
        expect(f.notices).toEqual([]);
        expect(f.errors).toEqual([]);
        await f.host.close();
      });

      it("is refused if its row is gone", async () => {
        const f = drawn();
        f.redraw([
          mountScreen,
          setHole(1, 0, "rendered"),
          ...item("b", 2, "B"),
        ]);
        f.submit(
          { event: event("press"), changes: [] },
          1,
          undefined,
          f.root.elements("li")[0],
        );
        expect(f.named).toEqual([]);
        expect(f.submissions).toEqual([]);
        expect(f.notices).toEqual([changed]);
        expect(f.errors).toEqual([]);
        await f.host.close();
      });

      it("puts the text that a person typed into the same field", async () => {
        const f = drawn({ editor: true });
        f.redraw([{ ...mountScreen, instance: 2 }, setHole(2, 0, "sent")]);
        f.type("Milk", {
          event: event("letters"),
          changes: [setHole(2, 0, "Milk")],
        });
        expect(f.named).toEqual([2]);
        expect(f.typed()).toBe("Milk");
        expect(f.notices).toEqual([]);
        expect(f.errors).toEqual([]);
        await f.host.close();
      });
    });

    it("keeps the server's first view if a later delivery removes a part of it", async () => {
      const f = fixture();
      f.open();
      f.paint([
        mountScreen,
        setHole(1, 0, "sent"),
        ...item("a", 2, "row"),
        { kind: "Baseline" },
      ]);
      const shown = f.root.textContent;
      // The delivery arrives before the core has painted for the first time.
      f.stage([{ kind: "Unmount", instance: 2 }]);
      f.scheduler.paint();
      expect(f.text()).toBe("sent");
      expect(f.root.textContent).toBe(shown.replace("row", ""));
      expect(f.redrawn).toBe(0);
      expect(f.issues).toEqual([]);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("starts the worker tick when the page and each group of parts arrive", async () => {
      const f = fixture(undefined, { paired: true });
      f.open();
      f.stage([mountScreen, setHole(1, 0, "page")]);
      f.transport.receive(first(f.transport.subscriptions()[0]!));
      expect(f.text()).toBe("page");
      f.open(2, "other", true);
      f.open(3, "third", true);
      const [, left, right] = f.transport.subscriptions();
      f.transport.receive(first(left!, 2n));
      expect(f.entries).toEqual(["deliver", "tick", "deliver"]);
      f.transport.receive(first(right!, 3n));
      expect(f.entries).toEqual([
        "deliver",
        "tick",
        "deliver",
        "deliver",
        "tick",
      ]);
      f.scheduler.paint();
      expect(f.entries).toHaveLength(5);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("collects a burst into one worker tick and holds later changes for the next frame", async () => {
      const f = fixture(undefined, { paired: true });
      f.show();
      f.scheduler.paint();
      f.entries.length = 0;
      f.onDeliver(({ seq }) => {
        f.stage([setHole(1, 0, String(seq))]);
        return success();
      });
      for (const seq of [2n, 3n, 4n]) f.transport.receive(frame(seq));
      f.scheduler.advance(0);
      expect(f.entries).toEqual(["deliver", "deliver", "deliver"]);
      expect(f.text()).toBe("confirmed");
      f.scheduler.paint();
      expect(f.text()).toBe("4");
      f.transport.receive(frame(5n));
      f.transport.receive(frame(6n));
      f.scheduler.advance(0);
      expect(f.text()).toBe("4");
      f.scheduler.paint();
      expect(f.text()).toBe("6");
      expect(f.entries).toEqual([
        "deliver",
        "deliver",
        "deliver",
        "tick",
        "deliver",
        "deliver",
        "tick",
      ]);
      await f.host.close();
    });

    it("batches messages received while a paired worker call is outstanding", async () => {
      const f = fixture(undefined, { paired: true });
      f.show();
      f.scheduler.paint();
      f.entries.length = 0;
      const inFlight = Promise.withResolvers<Bytes>();
      const delivered = Promise.withResolvers<void>();
      f.onDeliver(({ seq }) => {
        f.stage([setHole(1, 0, String(seq))]);
        if (seq === 2n) return inFlight.promise;
        if (seq === 4n) delivered.resolve();
        return success();
      });
      f.transport.receive(frame(2n));
      const settled = f.host.whenSettled().then(f.text);
      f.scheduler.advance(0);
      f.transport.receive(frame(3n));
      f.transport.receive(frame(4n));
      inFlight.resolve(success());
      await delivered.promise;
      expect(f.text()).toBe("2");
      expect(f.entries).toEqual(["deliver", "tick", "deliver", "deliver"]);
      f.scheduler.paint();
      expect(f.text()).toBe("4");
      expect(f.entries).toEqual([
        "deliver",
        "tick",
        "deliver",
        "deliver",
        "tick",
      ]);
      f.scheduler.paint();
      expect(await settled).toBe("4");
      await f.host.close();
    });

    it("discards a queued isolated delivery on a gap and cancels it on close", async () => {
      const f = fixture(undefined, { paired: true });
      f.show();
      f.scheduler.paint();
      f.transport.receive(frame(2n));
      f.transport.receive(frame(4n));
      f.scheduler.advance(0);
      expect(f.deliveries.map(({ seq }) => seq)).toEqual([1n]);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 5n));
      f.scheduler.paint();
      f.scheduler.paint();
      f.transport.receive(frame(6n));
      expect(f.scheduler.timers.size).toBe(1);
      await f.host.close();
      expect(f.scheduler.timers.size).toBe(0);
      expect(f.deliveries.map(({ seq }) => seq)).toEqual([1n, 5n]);
      expect(f.errors).toEqual([]);
    });

    it("applies a gesture before paint and enters once per message and animation frame for a 50-item batch", () => {
      const f = fixture();
      f.show();
      f.entries.length = 0;
      f.times.length = 0;
      f.scheduler.advance(12);
      f.submit({ event: event("e1"), changes: [setHole(1, 0, "predicted")] });
      expect(f.text()).toBe("predicted");
      expect(f.entries).toEqual(["submit"]);

      f.onDeliver((message) => {
        if (message.kind === "frame" && message.seq === 2n) {
          f.stage(
            Array.from({ length: 50 }, (_, i) =>
              item(
                `row-${i}`,
                i + 2,
                String(i),
              )).flat(),
          );
        }
        if (message.seq === 4n) f.stage([setHole(1, 0, "settled")]);
        return success();
      });
      f.transport.receive(frame(2n, [], [
        {
          subId: 1,
          positions: { space: 11n, user: 1n },
          delta: Uint8Array.of(50),
        },
      ]));
      f.transport.receive(frame(3n));
      f.transport.receive(frame(4n, [committed("e1")]));
      expect(f.entries).toEqual(["submit", "deliver", "deliver", "deliver"]);
      expect(f.root.elements("li")).toHaveLength(0);
      expect(f.text()).toBe("predicted");
      f.scheduler.advance(8);
      f.scheduler.paint();
      f.scheduler.paint();
      expect(f.root.elements("li")).toHaveLength(50);
      expect(f.text()).toBe("settled");
      expect(f.times).toEqual([
        { entry: "submit", now: 1012 },
        { entry: "tick", now: 1020 },
      ]);
      expect(f.entries).toEqual([
        "submit",
        "deliver",
        "deliver",
        "deliver",
        "tick",
      ]);
      expect(f.issues).toEqual([]);
    });

    it("counts the pages that followed each gesture", () => {
      const f = fixture();
      f.show();
      const press = (name: string) =>
        f.submit({ event: event(name), changes: [] });
      press("shown");
      // The core is already painting the new baseline when these are made.
      f.onTick(() => {
        f.onTick(() => {});
        press("first");
        press("second");
      });
      f.rebase(2n);
      f.scheduler.paint();
      press("after");
      expect(f.overtaken).toEqual([0, 1, 1, 0]);
      expect(f.waited).toEqual([0, 0]);
      expect(f.transport.events().map((event) => event.clientEventId)).toEqual(
        ["shown", "first", "second", "after"].map(id),
      );
      expect(f.issues).toEqual([]);
      expect(f.errors).toEqual([]);
    });

    it("states which delivery the page showed when the person made an event", () => {
      const f = fixture();
      f.show();
      const press = (name: string) => {
        const statement = new Uint8Array(25);
        f.submit({ event: { ...event(name), statement }, changes: [] });
      };
      const numbers = (from: number) =>
        f.transport.events().slice(from).map(({ statement }) =>
          new DataView(statement!.slice().buffer).getBigUint64(0, true)
        );
      press("first");
      f.transport.receive(frame(2n, [], [{
        subId: 1,
        positions: { space: 11n },
        delta: empty,
      }]));
      // The core has the second delivery, and the page does not show it yet.
      press("unpainted");
      f.scheduler.paint();
      f.transport.receive(frame(3n));
      f.scheduler.paint();
      // The third delivery had nothing for this view.
      press("painted");
      expect(numbers(0)).toEqual([1n, 1n, 2n]);
      f.transport.setConnected(false);
      press("offline");
      f.transport.setConnected(true);
      expect(numbers(3)).toEqual([0n, 0n, 0n, 0n]);
      expect(f.errors).toEqual([]);
    });

    it("paints a stream as text inside the server frame batch", () => {
      const f = fixture();
      f.show();
      f.onDeliver((message) => {
        if (message.kind === "stream") f.stage([setHole(1, 0, message.text)]);
        return success();
      });
      f.transport.receive({
        kind: "stream",
        seq: 2n,
        subId: 1,
        hole: empty,
        text: "<b>value</b>\ud800",
      });
      expect(f.text()).toBe("confirmed");
      f.scheduler.paint();
      expect(f.text()).toBe("<b>value</b>\ud800");
      expect(f.root.elements("b")).toHaveLength(0);
    });
  });

  describe("message order", () => {
    it("skips an opaque frame without advancing the delivery ordinal", () => {
      const f = fixture();
      f.show();
      f.transport.listener!.receive(
        Uint8Array.fromHex("4352414201fe0300000001ff02"),
      );
      f.transport.receive(frame(2n));
      expect(f.deliveries.map((delivery) => delivery.seq)).toEqual([1n, 2n]);
      expect(f.transport.subscriptions()).toHaveLength(1);
      expect(f.errors).toEqual([]);
    });

    it("drops duplicates and stale messages after a gap and resumes at a fresh first", () => {
      const f = fixture();
      f.show();
      f.onDeliver((message) => {
        if (message.kind === "first") {
          f.stage([setHole(1, 0, "resynchronized")]);
        }
        return success();
      });
      const original = f.transport.subscriptions()[0]!;
      f.transport.receive(first(original));
      expect(f.transport.subscriptions()).toEqual([original]);
      f.transport.receive(frame(3n));
      f.transport.receive(frame(2n));
      f.transport.receive(first(original, 4n));
      const requests = f.transport.subscriptions();
      expect(requests).toHaveLength(2);
      expect(requests[1]?.positions).toEqual({ space: 10n, user: 1n });
      expect(requests[1]?.heldPlanHashes).toEqual([oldHash]);
      expect(f.deliveries.map((value) => value.seq)).toEqual([1n]);
      f.scheduler.paint();
      expect(f.text()).toBe("confirmed");

      f.transport.receive(first(requests[1]!, 5n));
      f.transport.receive(frame(6n));
      f.scheduler.paint();
      expect(f.deliveries.map((value) => value.seq)).toEqual([1n, 5n, 6n]);
      expect(f.text()).toBe("resynchronized");
    });

    it("discards queued worker deliveries and resubscribes after the last successful core entry", async () => {
      const f = fixture();
      f.show();
      const inFlight = Promise.withResolvers<Bytes>();
      const resubscribed = Promise.withResolvers<void>();
      const send = f.transport.send.bind(f.transport);
      f.transport.send = (bytes) => {
        const sent = send(bytes);
        if (f.transport.subscriptions().length === 2) resubscribed.resolve();
        return sent;
      };
      f.onDeliver(() => inFlight.promise);
      f.transport.receive(frame(2n, [], [
        { subId: 1, positions: { space: 11n, user: 1n }, delta: empty },
      ]));
      f.transport.receive(frame(3n, [], [
        { subId: 1, positions: { space: 12n, user: 1n }, delta: empty },
      ]));
      f.transport.receive(frame(5n));
      expect(f.transport.subscriptions()).toHaveLength(1);
      inFlight.resolve(success());
      await resubscribed.promise;
      expect(f.deliveries.map((value) => value.seq)).toEqual([1n, 2n]);
      expect(f.transport.subscriptions()[1]?.positions).toEqual({
        space: 11n,
        user: 1n,
      });
      await f.host.close();
      expect(f.errors).toEqual([]);
    });

    it("subscribes again after the named delay when a busy reply ends an open view", () => {
      const f = fixture();
      f.show();
      const opened = f.transport.subscriptions()[0]!;
      const busy = (seq: bigint, retryAfterMs: number) =>
        f.transport.receive({
          kind: "refusal",
          seq,
          subId: 1,
          requestId: opened.requestId,
          reason: "busy",
          retryAfterMs,
        });
      busy(2n, 10);
      f.scheduler.advance(9);
      expect(f.transport.subscriptions()).toHaveLength(1);
      f.scheduler.advance(1);
      const again = f.transport.subscriptions()[1]!;
      expect(again.requestId).not.toBe(opened.requestId);
      expect(again.positions).toEqual({ space: 10n, user: 1n });

      // The reply names a request that the client has replaced.
      busy(3n, 0);
      f.scheduler.advance(0);
      expect(f.transport.subscriptions()).toHaveLength(2);

      f.transport.receive(first(again, 4n));
      f.transport.receive(frame(5n, [], [
        { subId: 1, positions: { space: 11n, user: 1n }, delta: empty },
      ]));
      expect(f.deliveries.at(-1)?.seq).toBe(5n);
      expect(f.scheduler.timers.size).toBe(0);
      expect(f.errors).toEqual([]);
    });

    it("restates the last recovered values after a pending view request", () => {
      const f = fixture(undefined, { awaitingOutcome: () => true });
      f.show();
      f.submit({ event: event("one"), changes: [] });
      f.submit({ event: event("two"), changes: [] });
      const answer = (name: string, seq: bigint, value: number) => {
        f.resumed.set(1, Uint8Array.of(value));
        const delta = {
          subId: 1,
          positions: { space: seq + 9n },
          delta: empty,
        };
        f.transport.receive(frame(seq, [committed(name)], [delta]));
      };
      answer("one", 2n, 1);
      answer("two", 3n, 2);
      const before = f.transport.subscriptions();
      expect(before.length).toBe(2);
      expect(before[1]!.sessionValues).toEqual(Uint8Array.of(1));
      f.transport.receive(first(before[1]!, 4n));
      const after = f.transport.subscriptions();
      expect(after.length).toBe(3);
      expect(after[2]!.sessionValues).toEqual(Uint8Array.of(2));
      expect(after[2]!.provenance).toEqual(new Uint8Array(16).fill(1));
      f.transport.receive(first(after[2]!, 5n));
      expect(f.transport.subscriptions().length).toBe(3);
      expect(f.errors).toEqual([]);
    });

    it("brings the values of the tab when an ended view subscribes again", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const busy = (seq: bigint, subId: number, requestId: number) =>
        f.transport.receive({
          kind: "refusal",
          seq,
          subId,
          requestId,
          reason: "busy",
          retryAfterMs: 10,
        });
      const [one, two] = f.transport.subscriptions();
      busy(3n, 1, one!.requestId);
      busy(4n, 2, two!.requestId);
      // The person goes on typing until the page asks again.
      f.resumed.set(1, Uint8Array.of(1));
      f.scheduler.advance(10);
      let again = f.transport.subscriptions().slice(2);
      expect(again.map((s) => [s.subId, s.sessionValues, s.positions]))
        .toEqual([
          [1, Uint8Array.of(1), undefined],
          [2, undefined, { space: 10n, user: 1n }],
        ]);

      busy(5n, 1, again[0]!.requestId);
      f.resumed.set(1, Uint8Array.of(2));
      f.scheduler.advance(10);
      again = f.transport.subscriptions().slice(4);
      expect(again.map((s) => s.sessionValues)).toEqual([Uint8Array.of(2)]);
      expect(again[0]!.provenance).toEqual(new Uint8Array(16).fill(1));

      // A press has sent the text, so the old one must not come back.
      busy(6n, 1, again[0]!.requestId);
      f.resumed.clear();
      f.scheduler.advance(10);
      again = f.transport.subscriptions().slice(5);
      expect(again[0]!.provenance).toBeUndefined();
      expect(again.map((s) => [s.sessionValues, s.positions]))
        .toEqual([[undefined, undefined]]);

      // The new view has the values now.
      f.transport.receive(first(again[0]!, 7n));
      f.resumed.clear();
      busy(8n, 1, again[0]!.requestId);
      f.scheduler.advance(10);
      expect(f.transport.subscriptions().at(-1)!.sessionValues).toBeUndefined();
      expect(f.errors).toEqual([]);
    });

    it("asks once more for a view that a frame ends, and gives it up if it is refused", () => {
      const refusals: number[] = [];
      const f = fixture(undefined, {
        onSubscriptionRefused: (subId) => refusals.push(subId),
      });
      f.show();
      f.resumed.set(1, Uint8Array.of(1));
      const [open] = f.transport.subscriptions();
      f.transport.receive({
        ...frame(2n),
        refusals: [{ subId: 1, requestId: open!.requestId, code: "not-found" }],
      });
      const again = f.transport.subscriptions().at(-1)!;
      expect(again).not.toBe(open);
      expect([again.sessionValues, again.positions])
        .toEqual([Uint8Array.of(1), undefined]);
      expect(refusals).toEqual([]);
      f.transport.receive({
        kind: "refusal",
        seq: 3n,
        subId: 1,
        requestId: again.requestId,
        reason: "refused",
      });
      f.scheduler.paint();
      expect(refusals).toEqual([1]);
      expect(f.errors).toEqual([]);
    });

    it("subscribes again in place of a window change that the ended view left open", () => {
      const f = fixture();
      f.show();
      const opened = f.transport.subscriptions()[0]!;
      const window = { cursor: empty, count: 7 };
      f.host.window(1, window);
      f.transport.receive({
        kind: "refusal",
        seq: 2n,
        subId: 1,
        requestId: opened.requestId,
        reason: "busy",
        retryAfterMs: 0,
      });
      f.scheduler.advance(0);
      expect(f.transport.subscriptions()[1]?.window).toEqual(window);
    });

    it("subscribes again when a view ends while its recovery baseline is queued", async () => {
      const f = fixture();
      f.show();
      // A gap in the sequence starts recovery on the same connection.
      f.transport.receive(frame(5n));
      const recovery = f.transport.subscriptions()[1]!;
      const baseline = Promise.withResolvers<Bytes>();
      f.onDeliver((message) =>
        message.kind === "first" ? baseline.promise : success()
      );
      f.transport.receive(first(recovery, 6n));
      f.transport.receive({
        kind: "refusal",
        seq: 7n,
        subId: 1,
        requestId: recovery.requestId,
        reason: "busy",
        retryAfterMs: 10,
      });
      f.scheduler.advance(0);
      expect(f.deliveries.at(-1)?.kind).toBe("first");
      baseline.resolve(success());
      await new Promise<void>((resolve) => setTimeout(resolve));
      f.scheduler.advance(9);
      expect(f.transport.subscriptions()).toHaveLength(2);
      f.scheduler.advance(1);
      const again = f.transport.subscriptions()[2]!;
      expect(again.requestId).not.toBe(recovery.requestId);
      f.onDeliver(() => success());
      f.transport.receive(first(again, 8n));
      expect(f.loading.at(-1)).toEqual([1, false]);
      expect(f.errors).toEqual([]);
    });

    it("fences frames and event replay after a busy recovery reply", () => {
      const f = fixture();
      f.show();
      const pending = event("pending");
      f.submit({ event: pending, changes: [] });
      f.transport.receive(frame(3n));
      const recovery = f.transport.subscriptions()[1]!;
      f.transport.receive({
        kind: "refusal",
        seq: 4n,
        subId: 1,
        requestId: recovery.requestId,
        reason: "busy",
        retryAfterMs: 10,
      });
      const stale = frame(5n, [], [{
        subId: 1,
        positions: { space: 99n },
        delta: empty,
      }]);
      f.transport.receive(stale);
      expect(f.deliveries.map((value) => value.seq)).toEqual([1n, 4n]);
      expect(f.transport.events()).toEqual([pending]);
      f.scheduler.advance(10);
      expect(f.transport.subscriptions().at(-1)).toEqual(recovery);
      expect(f.transport.subscriptions().at(-1)?.positions).toEqual({
        space: 10n,
        user: 1n,
      });
      f.transport.receive(first(recovery, 6n));
      expect(f.transport.events()).toEqual([pending, pending]);
    });

    it("requires a policy for each subscription on the current socket before resolving mounts", () => {
      const f = fixture();
      f.transport.welcome = {
        kind: "welcome",
        offers: ["mount-reuse"],
        principal: "viewer",
        expires: 1000n,
        renewalNonce: empty,
        retryWindowMs: 100n,
        limits: { message: 100000, window: 100, eventsPerSecond: 10 },
        token: empty,
        serverSignature: empty,
      };

      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      f.transport.setConnected(false);
      f.transport.setConnected(true);
      const [, , a, b] = f.transport.subscriptions();
      f.transport.receive(first(a!, 1n));
      const delta = {
        subId: 2,
        positions: { space: 10n, user: 1n },
        delta: empty,
      };
      f.transport.receive(
        frame(2n, [], [{ ...delta, requestId: b!.requestId }]),
      );
      expect(f.modes.at(-1)).toBe("live");
      const identifiers = new Uint8Array([1, 0, 0, 0, 2, 0, 0, 0]);
      f.transport.receive({ ...frame(3n, [], [delta]), identifiers });
      expect(f.modes.at(-1)).toBe("live");
      f.transport.receive({ ...frame(4n, [], [delta]), identifiers });
      expect(f.modes.at(-1)).toBe("mountReuse");
    });

    it("resolves mounts for a page whose relay signed the session", () => {
      for (const mountReuse of [undefined, true]) {
        const f = fixture(undefined, { mountReuse });
        f.show();
        f.transport.receive({
          ...frame(2n, [], [{
            subId: 1,
            positions: { space: 10n, user: 1n },
            delta: empty,
          }]),
          identifiers: new Uint8Array([1, 0, 0, 0, 1, 0, 0, 0]),
        });
        expect(f.modes.at(-1)).toBe(mountReuse ? "mountReuse" : "live");
      }
    });

    const reconnect = (f: ReturnType<typeof fixture>, offers: Feature[]) => {
      f.transport.setConnected(false);
      reopen(f.transport, offers);
    };

    it("tells the core on each connection which values of an event the server reads", () => {
      const f = fixture();

      f.show();
      // A new core expects no offer.
      expect(f.eventValues).toEqual([]);
      reconnect(f, ["base", "called-values"]);
      expect(f.eventValues).toEqual([1]);
      reconnect(f, ["base", "called-values"]);
      expect(f.eventValues).toEqual([1]);
      reconnect(f, ["base", "called-values", "unanswered-events"]);
      expect(f.eventValues).toEqual([1, 3]);
      // An earlier server can follow a later one.
      reconnect(f, ["base", "unanswered-events"]);
      expect(f.eventValues).toEqual([1, 3, 0]);
      expect(f.errors).toEqual([]);
    });

    it("delivers a view before the core has answered about called values", async () => {
      const reply = Promise.withResolvers<Bytes>();
      const f = fixture(undefined, { eventValuesReply: reply.promise });
      f.show();
      const before = f.deliveries.length;
      reconnect(f, ["base", "called-values"]);
      await Promise.resolve();
      expect(f.eventValues).toEqual([1]);
      expect(f.deliveries.slice(before).map(({ kind }) => kind))
        .toEqual(["first"]);
      reply.resolve(success());
      await reply.promise;
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("releases a caller's core after its answer about called values", async () => {
      const reply = Promise.withResolvers<Bytes>();
      const f = fixture(undefined, {
        callerOwnedCore: true,
        eventValuesReply: reply.promise,
      });
      f.show();
      reconnect(f, ["base", "called-values"]);
      await f.host.close();
      expect(f.targets).toEqual([]);
      reply.resolve(success());
      await new Promise<void>((done) => setTimeout(done));
      expect(f.targets.map(({ kind }) => kind)).toEqual(["session"]);
      expect(f.errors).toEqual([]);
    });

    it("ends the session if the core fails on the message about called values", async () => {
      const reply = Promise.withResolvers<Bytes>();
      const f = fixture(undefined, { eventValuesReply: reply.promise });
      f.show();
      reconnect(f, ["base", "called-values"]);
      reply.reject(new Error("core failed"));
      await new Promise<void>((done) => setTimeout(done));
      expect(f.errors).toEqual([new Error("core failed")]);
    });

    it("delivers an unsolicited First without a mount reuse tag", () => {
      const f = fixture();
      f.transport.welcome = {
        kind: "welcome",
        offers: ["mount-reuse"],
        principal: "viewer",
        expires: 1000n,
        renewalNonce: empty,
        retryWindowMs: 100n,
        limits: { message: 100000, window: 100, eventsPerSecond: 10 },
        token: empty,
        serverSignature: empty,
      };

      f.show();
      const replacement = encodeMessage(
        first(f.transport.subscriptions()[0]!, 2n),
      );
      baselineMode.set(replacement, "live");
      f.transport.listener!.receive(replacement);
      expect(f.deliveries.at(-1)?.kind).toBe("frame");
      expect(f.modes.at(-1)).toBe("live");
      expect(f.errors).toEqual([]);
    });

    for (
      const [change, value, label] of [
        ["nothing", "confirmed", 7],
        ["the value", "another", 7],
        ["the label", "confirmed", 8],
      ] as const
    ) {
      it(
        "compares a review with the page after a reconnect that changed " +
          change,
        async () => {
          const opened = Promise.withResolvers<void>();
          const confirmation = Promise.withResolvers<string>();
          const done = Promise.withResolvers<void>();
          const f = fixture(done.resolve, {
            onGesture: () => ({ waiting() {}, finish: () => done.resolve() }),
            confirmReview: async () => {
              opened.resolve();
              const payload = await confirmation.promise;
              return { payload, key: empty, signature: empty };
            },
          });
          f.transport.welcome = {
            ...welcome([]),
            interaction: Uint8Array.of(1),
          };
          f.show();
          /** Delivers the view with one row and paints it. */
          const deliver = (
            seq: bigint,
            space: bigint,
            value: string,
            label: number,
          ) => {
            const message = {
              ...first(f.transport.subscriptions().at(-1)!, seq),
              positions: { space, user: 1n },
              rows: disclosedRow(value, label),
            };
            const bytes = encodeMessage(message);
            // The first message of a connection answers a request.
            if (seq > 1n) baselineMode.set(bytes, "live");
            f.transport.listener!.receive(bytes);
            f.scheduler.paint();
            return message;
          };
          deliver(2n, 10n, "confirmed", 7);
          f.root.elements("button")[0]!.dispatch(new Event("focusin"));
          f.submit({ event: event("approved"), changes: [] });
          await opened.promise;
          f.transport.setConnected(false);
          f.transport.setConnected(true);
          const delivery = deliver(1n, 20n, value, label);
          const proof = {
            user_inputs: {},
            template_hash: newHash,
            action_node: 3,
            instance: newHash,
            owning_row: newHash,
            positions: { space: 10, user: 1 },
            gesture_time: 1000,
          };
          confirmation.resolve(JSON.stringify(proof));
          await done.promise;
          expect(f.errors).toEqual([]);
          if (change !== "nothing") {
            expect(f.transport.events()).toEqual([]);
            expect(f.notices).toEqual([{
              kind: "Refused",
              event: undefined,
              reason: changedReview,
            }]);
          } else {
            expect(f.notices).toEqual([]);
            const request = f.transport.subscriptions().at(-1)!;
            const bindings = disclosures(delivery.rows, value);
            expect(f.transport.events()[0]?.evidence).toEqual(
              templateEvidence(
                { seq: 1n, bindings },
                request,
                delivery.positions,
                JSON.stringify({ ...proof, positions: { space: 20, user: 1 } }),
              ),
            );
          }
          await f.host.close();
        },
      );
    }

    /** Reviews the replacement row using the view that delivered it. */
    async function reviewReplacement(part: boolean) {
      const payload = JSON.stringify({
        user_inputs: {},
        template_hash: newHash,
        action_node: 3,
        instance: newHash,
        owning_row: newHash,
        gesture_time: 1000,
      });
      const f = fixture(undefined, {
        confirmReview: () =>
          Promise.resolve({ payload, key: empty, signature: empty }),
      });
      f.transport.welcome = {
        kind: "welcome",
        interaction: Uint8Array.of(1),
        principal: "viewer",
        expires: 1000n,
        renewalNonce: empty,
        retryWindowMs: 100n,
        limits: { message: 100000, window: 100, eventsPerSecond: 10 },
        token: empty,
        serverSignature: empty,
      };
      f.show(part);
      const request = f.transport.subscriptions()[0]!;
      const view = 1;
      const ids = new FrameWriter("payload");
      ids.identifier(oldHash);
      ids.text("viewer");
      ids.identifier(request.space);
      ids.identifier(newHash);
      ids.bytes(Uint8Array.fromHex(oldHash));
      ids.u32(view);
      // No parameters, window bounds, evidence, bindings, floors or inputs.
      ids.u32(0);
      ids.bool(false);
      ids.bool(false);
      ids.bytes(new Uint8Array(3 * 8 + 4));
      ids.blob(empty);
      ids.u32(0);
      ids.u32(0);
      ids.u32(0);
      const w = new FrameWriter("payload");
      w.u32(0);
      w.u32(1);
      w.u32(view);
      w.u32(0);
      w.u32(2);
      // Window existence and a new row sharing one label.
      w.u8(3);
      w.u32(0);
      w.blob(Uint8Array.of(7));
      w.u8(2);
      w.bytes(Uint8Array.fromHex(newHash));
      w.bool(true);
      w.u32(0);
      w.u32(1);
      w.u32(0);
      w.bool(true);
      w.bool(false);
      w.bool(false);
      w.u32(1);
      w.u32(0);
      w.u32(0);
      const rows = w.finish();
      const replacement = {
        ...first(request, 2n),
        rows,
        identifiers: ids.finish(),
      };
      const bytes = encodeMessage(replacement);
      baselineMode.set(bytes, "live");
      f.stage([setHole(1, 0, "replacement")]);
      f.transport.listener!.receive(bytes);
      f.scheduler.paint();
      f.root.elements("button")[0]!.dispatch(new Event("focusin"));
      f.submit({ event: event("approved"), changes: [] });
      await new Promise<void>((resolve) => queueMicrotask(resolve));

      const labels = new ReviewLabels();
      labels.apply(rows, false);
      const bindings = labels.bindings({
        view,
        template: 0,
        planHash: oldHash,
        columns: new Map([["0", 0]]),
        disclosed: { "0": "replacement" },
      })!;
      expect(f.errors).toEqual([]);
      expect(f.transport.events()[0]?.evidence).toEqual(
        templateEvidence(
          { seq: 2n, bindings },
          { subId: request.subId, view },
          replacement.positions,
          payload,
        ),
      );
      await f.host.close();
    }

    it("reviews the new row and labels from an unsolicited First", () =>
      reviewReplacement(false));

    it("reviews a part with the view the server selected for it", () =>
      reviewReplacement(true));

    it("preserves the original negotiation and delta count through recovery", () => {
      for (
        const [negotiated, multiple, expected] of [
          [true, false, "mountReuse"],
          [true, true, "replay"],
          [false, false, "replay"],
        ] as const
      ) {
        const f = fixture();
        if (negotiated) {
          f.transport.welcome = {
            kind: "welcome",
            offers: ["mount-reuse"],
            principal: "viewer",
            expires: 1000n,
            renewalNonce: empty,
            retryWindowMs: 100n,
            limits: { message: 100000, window: 100, eventsPerSecond: 10 },
            token: empty,
            serverSignature: empty,
          };
        }
        f.show();
        f.open(2);
        f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
        f.transport.receive(frame(4n));
        const [, , a, b] = f.transport.subscriptions();
        f.transport.receive(first(a!, 5n));
        const delta = { subId: 1, positions: { space: 13n }, delta: empty };
        f.transport.receive(
          frame(6n, [], multiple ? [delta, { ...delta, subId: 2 }] : [delta]),
        );
        f.transport.receive(first(b!, 7n));
        expect(f.deliveries.at(-1)).toEqual(frame(6n, [], [delta]));
        expect(f.modes.at(-1)).toBe(expected);
      }
    });

    it("keeps fresh deltas for a recovered view while its sibling awaits a baseline", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const pending = event("pending");
      f.submit({ event: pending, changes: [] });
      f.transport.receive(frame(4n));
      const [, , recoverA, recoverB] = f.transport.subscriptions();
      const freshA = {
        subId: 1,
        positions: { space: 13n },
        delta: Uint8Array.of(1),
      };
      f.onDeliver((message) => {
        if (
          message.kind === "frame" && message.seq === 6n &&
          message.deltas.some((delta) => delta.subId === 1)
        ) {
          f.stage([setHole(1, 0, "updated during recovery")]);
        }
        return success();
      });

      f.transport.receive({
        ...first(recoverA!, 5n),
        positions: { space: 12n },
      });
      f.transport.receive(frame(6n, [], [
        freshA,
        { subId: 2, positions: { space: 99n }, delta: empty },
      ]));
      f.scheduler.paint();
      expect(f.text()).toBe("confirmed");
      expect(f.deliveries.at(-1)).toEqual(frame(6n));
      expect(f.transport.events()).toEqual([pending]);

      f.transport.receive({
        ...first(recoverB!, 7n),
        positions: { space: 22n },
      });
      const next = frame(8n, [], [
        { subId: 1, positions: { space: 14n }, delta: empty },
        { subId: 2, positions: { space: 23n }, delta: empty },
      ]);
      f.transport.receive(next);
      f.scheduler.paint();

      expect(f.deliveries.slice(2)).toEqual([
        { ...first(recoverA!, 5n), positions: { space: 12n } },
        frame(6n),
        { ...first(recoverB!, 7n), positions: { space: 22n } },
        frame(6n, [], [freshA]),
        next,
      ]);
      expect(f.text()).toBe("updated during recovery");
      expect(f.transport.events()).toEqual([pending, pending]);
    });

    it("distinguishes a recovered receipt from a live answer in the same frame", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      f.submit({ event: event("A"), changes: [] });
      f.submit({ event: event("B"), changes: [] }, 2);
      f.transport.receive(frame(4n));
      const [, , recoverA, recoverB] = f.transport.subscriptions();
      f.transport.receive(first(recoverA!, 5n));
      const outcomes = [committed("A"), committed("B")];
      const updates = [1, 2].map((subId) => ({
        subId,
        positions: { space: 11n },
        delta: empty,
      }));
      f.transport.receive(frame(6n, outcomes, updates));
      f.transport.receive(first(recoverB!, 7n));
      expect(f.errors).toEqual([]);
      expect(f.deliveries.at(-1)).toEqual(frame(6n, outcomes, [updates[0]!]));
      expect(f.recovered).toEqual([[false, true]]);
      const message = encodeMessage(f.deliveries.at(-1)!);
      const fragment = browserCoreCodec.encodeDelivery(
        message,
        9n,
        "answer",
        f.recovered[0],
      );
      const envelope = new FrameReader(fragment);
      expect(envelope.u8()).toBe(0x65);
      const body = new FrameReader(envelope.blob(), "payload");
      envelope.end();
      expect(body.u64()).toBe(9n);
      expect(body.list(() => body.u8())).toEqual([0, 1]);
      expect(body.rest()).toEqual(message.subarray(18));
    });

    it("drops only the deltas superseded by a live `First` during sibling recovery", () => {
      const f = fixture(undefined, { maxQueuedDeliveryBytes: 1024 });
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      f.submit({ event: event("pending"), changes: [] });
      f.transport.receive(frame(4n));
      const [, , recoverA, recoverB] = f.transport.subscriptions();
      f.transport.receive(first(recoverA!, 5n));

      const receipt = committed("pending");
      const older = { subId: 1, positions: { space: 11n }, delta: empty };
      f.transport.receive(frame(6n, [receipt], [older]));
      // Only one large delta fits in the backlog at a time.
      const large = new Uint8Array(600);
      f.transport.receive(frame(7n, [], [{
        subId: 1,
        positions: { space: 12n },
        delta: large,
      }]));
      const live = encodeMessage({
        ...first(recoverA!, 8n),
        positions: { space: 13n },
      });
      baselineMode.set(live, "live");
      f.transport.listener!.receive(live);
      expect(f.deliveries.at(-1)?.seq).toBe(8n);

      const newer = frame(9n, [], [{
        subId: 1,
        positions: { space: 14n },
        delta: large,
      }]);
      f.transport.receive(newer);
      const sibling = first(recoverB!, 10n);
      f.transport.receive(sibling);
      expect(f.errors).toEqual([]);
      expect(f.deliveries.slice(6)).toEqual([
        frame(9n),
        sibling,
        frame(6n, [receipt]),
        newer,
      ]);
      expect(f.modes.slice(-2)).toEqual(["answer", "replay"]);
    });

    it("replays events when the final recovering subscription is unmounted", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const pending = event("pending");
      f.submit({ event: pending, changes: [] });
      f.transport.receive(frame(4n));
      f.transport.receive(first(f.transport.subscriptions()[2]!, 5n));
      f.transport.receive(frame(6n, [], [
        { subId: 2, positions: { space: 99n }, delta: empty },
      ]));
      expect(f.transport.events()).toEqual([pending]);
      f.host.unmount(2);
      expect(f.transport.sent.slice(-2)).toEqual([
        { kind: "unsubscribe", subId: 2 },
        pending,
      ]);
      f.transport.receive(frame(7n, [committed("pending")]));
      expect(f.deliveries.slice(-2)).toEqual([
        frame(6n),
        frame(7n, [committed("pending")]),
      ]);
      expect(f.transport.subscriptions()).toHaveLength(4);
    });

    it("delivers replacement view frames after the last recovering view unmounts offline", async () => {
      const replacementLoading = Promise.withResolvers<void>();
      const f = fixture(undefined, {
        onLoadingChange(subId, loading) {
          if (subId === 2 && loading) replacementLoading.resolve();
        },
      });
      f.show();
      f.transport.receive(frame(3n));
      const recoveringFirst = first(f.transport.subscriptions()[1]!, 4n);
      const inFlight = Promise.withResolvers<Bytes>();
      f.onDeliver((message) =>
        message.seq === recoveringFirst.seq ? inFlight.promise : success()
      );
      f.transport.receive(recoveringFirst);
      expect(f.deliveries.at(-1)).toEqual(recoveringFirst);

      f.transport.setConnected(false);
      f.host.unmount(1);
      expect(f.targets).toEqual([]);
      f.transport.setConnected(true);
      f.open(2);
      inFlight.resolve(success());
      await replacementLoading.promise;

      const replacement = first(f.transport.subscriptions().at(-1)!);
      expect(replacement.subId).toBe(2);
      const update = frame(2n, [], [
        { subId: 2, positions: { space: 11n }, delta: Uint8Array.of(1) },
      ]);
      f.transport.receive(replacement);
      f.transport.receive(update);
      expect(f.deliveries.slice(-2)).toEqual([replacement, update]);
      await f.host.close();
      expect(f.errors).toEqual([]);
    });

    it("withholds committed outcomes for a recovering space while delivering fresh updates elsewhere", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      f.open(3, "other space");
      f.transport.receive(first(f.transport.subscriptions()[2]!, 3n));
      const shared = event("shared space event");
      const other = event("other space event", [], "other space");
      f.submit({ event: shared, changes: [] });
      f.submit({ event: other, changes: [] }, 3);
      f.transport.receive(frame(5n));
      const [, , , recoverFirst, recoverSibling, recoverOther] = f.transport
        .subscriptions();
      f.transport.receive(first(recoverFirst!, 6n));
      f.transport.receive(first(recoverOther!, 7n));

      const sharedWrites = {
        subId: 1,
        positions: { space: 11n },
        delta: Uint8Array.of(1),
      };
      const otherWrites = {
        subId: 3,
        positions: { space: 12n },
        delta: Uint8Array.of(2),
      };
      const sharedOutcome = committed("shared space event");
      const otherOutcome = committed("other space event");
      f.transport.receive(frame(8n, [sharedOutcome, otherOutcome], [
        sharedWrites,
        otherWrites,
      ]));
      expect(f.deliveries.at(-1)).toEqual(
        frame(8n, [otherOutcome], [otherWrites]),
      );
      expect(f.transport.events()).toEqual([shared, other]);

      const siblingBaseline = first(recoverSibling!, 9n);
      f.transport.receive(siblingBaseline);
      expect(f.deliveries.slice(-2)).toEqual([
        siblingBaseline,
        frame(8n, [sharedOutcome], [sharedWrites]),
      ]);
      f.transport.setConnected(false);
      f.transport.setConnected(true);
      expect(f.transport.events()).toEqual([shared, other]);
    });

    it("settles an unmounted view's received outcome after its space recovers", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      f.open(3);
      f.transport.receive(first(f.transport.subscriptions()[2]!, 3n));
      const retired = event("retired");
      f.submit({ event: retired, changes: [] }, 3);
      f.host.unmount(3);
      f.transport.receive(frame(5n));
      const [, , , recoverFirst, recoverSibling] = f.transport.subscriptions();
      f.transport.receive(first(recoverFirst!, 6n));

      const reply = frame(7n, [committed("retired")]);
      f.transport.receive(reply);
      expect(f.deliveries.at(-1)).toEqual(frame(7n));
      const { pendingEventSpace } = f.host.accessForTestingOnly;
      expect(pendingEventSpace(retired.clientEventId)).toBe(retired.space);

      f.transport.receive(first(recoverSibling!, 8n));
      expect(f.deliveries.at(-1)).toEqual(reply);
      expect(pendingEventSpace(retired.clientEventId)).toBeUndefined();
      expect(f.transport.events()).toEqual([retired]);
    });

    it("preserves a retired view's reply received before the first recovery baseline", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const retired = event("retired");
      f.submit({ event: retired, changes: [] }, 2);
      f.host.unmount(2);
      f.transport.receive(frame(4n));
      const reply = frame(5n, [committed("retired")]);
      f.transport.receive(reply);
      expect(f.deliveries.map(({ seq }) => seq)).toEqual([1n, 2n]);

      f.transport.setConnected(false);
      const { pendingEventSpace } = f.host.accessForTestingOnly;
      expect(pendingEventSpace(retired.clientEventId)).toBe(retired.space);
      f.transport.setConnected(true);
      const replacement = f.transport.subscriptions().at(-1)!;
      f.transport.receive(first(replacement));
      expect(f.deliveries.at(-1)).toEqual(reply);
      expect(pendingEventSpace(retired.clientEventId)).toBeUndefined();
      expect(f.transport.events()).toEqual([retired]);
    });

    it("starts a new recovery when another gap overtakes queued baselines", async () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const pending = event("pending");
      const pendingAtGap = event("pending at gap");
      f.submit({ event: pending, changes: [] });
      f.submit({ event: pendingAtGap, changes: [] });
      f.transport.receive(frame(4n));
      const [, , recoverA, recoverB] = f.transport.subscriptions();
      const inFlight = Promise.withResolvers<Bytes>();
      f.onDeliver((message) =>
        message.seq === 5n ? inFlight.promise : success()
      );
      f.transport.receive({
        ...first(recoverA!, 5n),
        positions: { space: 12n },
      });
      f.transport.receive({
        ...first(recoverB!, 6n),
        positions: { space: 22n },
      });
      f.transport.receive(frame(7n, [committed("pending")]));
      f.transport.receive(frame(9n, [committed("pending at gap")]));

      const resubscribed = Promise.withResolvers<void>();
      const send = f.transport.send.bind(f.transport);
      f.transport.send = (bytes) => {
        const sent = send(bytes);
        if (f.transport.subscriptions().length === 6) resubscribed.resolve();
        return sent;
      };
      inFlight.resolve(success());
      await resubscribed.promise;
      const [retryA, retryB] = f.transport.subscriptions().slice(-2);
      expect(retryA?.positions).toEqual({ space: 12n });
      expect(retryB?.positions).toEqual({ space: 10n, user: 1n });
      expect(f.deliveries.map((message) => message.seq)).toEqual([1n, 2n, 5n]);

      f.transport.receive(first(retryB!, 10n));
      expect(f.transport.events()).toEqual([pending, pendingAtGap]);
      f.transport.receive(first(retryA!, 11n));
      expect(f.transport.events()).toEqual([pending, pendingAtGap]);
      expect(f.deliveries.slice(-2)).toEqual([
        frame(7n, [committed("pending")]),
        frame(9n, [committed("pending at gap")]),
      ]);
      await f.host.close();
    });

    it("keeps events fenced when the socket reconnects during gap recovery", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const pending = event("pending");
      f.submit({ event: pending, changes: [] });
      f.transport.receive(frame(4n));
      f.transport.receive(first(f.transport.subscriptions()[2]!, 5n));

      f.transport.setConnected(false);
      f.transport.setConnected(true);
      const [retryA, retryB] = f.transport.subscriptions().slice(-2);
      expect(f.transport.events()).toEqual([pending]);
      f.transport.receive(first(retryA!));
      expect(f.transport.events()).toEqual([pending]);
      f.transport.receive(first(retryB!, 2n));
      expect(f.transport.events()).toEqual([pending, pending]);
    });

    it("replays a deferred commit after reconnect installs replacement baselines", async () => {
      const reconnectStarted = Promise.withResolvers<void>();
      let reconnecting = false;
      const f = fixture(undefined, {
        onLoadingChange(subId, loading) {
          if (reconnecting && subId === 2 && loading) {
            reconnectStarted.resolve();
          }
        },
      });
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const pending = event("pending");
      f.submit({ event: pending, changes: [] });
      f.transport.receive(frame(4n));
      const [, , recoverA, recoverB] = f.transport.subscriptions();
      f.transport.receive(first(recoverA!, 5n));

      const earlier = frame(6n, [], [
        { subId: 1, positions: { space: 11n }, delta: Uint8Array.of(1) },
      ]);
      const commit = frame(7n, [committed("pending")], [
        { subId: 1, positions: { space: 12n }, delta: Uint8Array.of(2) },
      ]);
      const inFlight = Promise.withResolvers<Bytes>();
      f.onDeliver((message) =>
        message.kind === "frame" && message.seq === earlier.seq &&
          message.deltas.length
          ? inFlight.promise
          : success()
      );
      f.transport.receive(earlier);
      f.transport.receive(commit);
      f.transport.receive(first(recoverB!, 8n));
      expect(f.deliveries.at(-1)).toEqual(earlier);
      const deliveryCount = f.deliveries.length;

      reconnecting = true;
      f.transport.setConnected(false);
      f.transport.setConnected(true);
      inFlight.resolve(success());
      await reconnectStarted.promise;

      expect(f.deliveries).toHaveLength(deliveryCount);
      expect(f.transport.events()).toEqual([pending]);
      const [replacementA, replacementB] = f.transport.subscriptions().slice(
        -2,
      );
      f.transport.receive(first(replacementA!));
      expect(f.transport.events()).toEqual([pending]);
      f.transport.receive(first(replacementB!, 2n));
      expect(f.transport.events()).toEqual([pending, pending]);

      const replayedCommit = { ...commit, seq: 3n };
      f.transport.receive(replayedCommit);
      expect(f.deliveries.slice(deliveryCount)).toEqual([
        first(replacementA!),
        first(replacementB!, 2n),
        replayedCommit,
      ]);
      expect(
        f.host.accessForTestingOnly.pendingEventSpace(pending.clientEventId),
      )
        .toBeUndefined();
      await f.host.close();
      expect(f.errors).toEqual([]);
    });
  });

  describe("outcomes and recovery", () => {
    it("keeps the session on a position reset and skips reconnects before subscribing", () => {
      const f = fixture();
      f.transport.setConnected(false);
      f.transport.setConnected(true);
      f.show();
      f.transport.listener!.connected(false);
      f.transport.listener!.connected(true, "positionReset");
      f.transport.receive(first(f.transport.subscriptions().at(-1)!));
      f.scheduler.paint();
      expect(f.entries.filter((entry) => entry === "deliver")).toHaveLength(2);
      expect(f.errors).toEqual([]);
    });

    for (const cause of ["sequence gap", "position reset"] as const) {
      it(`sends an event with an unknown answer again only in the next session, and not after a ${cause} (T-CONN-19)`, async () => {
        const f = fixture();
        f.show();
        const [unclear, later] = [event("unclear"), event("later")];
        f.submit({ event: unclear, changes: [] });
        f.submit({ event: later, changes: [] });
        const { clientEventId } = unclear;
        f.transport.receive(frame(2n, [{ kind: "unknown", clientEventId }]));
        if (cause === "sequence gap") f.transport.receive(frame(4n));
        else {
          f.transport.listener!.connected(false);
          f.transport.listener!.connected(true, "positionReset");
        }
        f.transport.receive(first(f.transport.subscriptions().at(-1)!, 5n));
        expect(f.transport.events()).toEqual([unclear, later, later]);

        f.transport.setConnected(false);
        f.transport.setConnected(true);
        f.transport.receive(first(f.transport.subscriptions().at(-1)!));
        expect(f.transport.events().slice(3)).toEqual([unclear, later]);
        await f.host.close();
      });
    }

    it("correlates subscribe catch-up deltas on reconnect and gap recovery", () => {
      const f = fixture();
      f.show();
      f.transport.setConnected(false);
      f.transport.setConnected(true);
      for (const seq of [1n, 5n]) {
        if (seq === 5n) f.transport.receive(frame(3n));
        const request = f.transport.subscriptions().at(-1)!;
        expect(request.positions?.space).toBe(seq === 1n ? 10n : 11n);
        const reply = frame(seq, [], [{
          subId: 1,
          requestId: request.requestId,
          positions: { space: 10n + seq },
          delta: empty,
        }]);
        f.stage([setHole(1, 0, String(seq))]);
        f.transport.receive(reply);
        f.scheduler.paint();
        expect(f.deliveries.at(-1)).toEqual(reply);
        expect(f.loading.at(-1)).toEqual([1, false]);
        expect(f.text()).toBe(String(seq));
      }
      expect(f.errors).toEqual([]);
    });

    it("names for each view the version that it shows", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const reconnect = () => {
        const before = f.transport.subscriptions().length;
        f.transport.setConnected(false);
        f.transport.setConnected(true);
        return f.transport.subscriptions().slice(before);
      };
      const held = (requests: readonly SubscribeMessage[]) =>
        requests.map((request) => request.heldPlanHashes);
      const [one, two] = reconnect();
      expect(held([one!, two!])).toEqual([[oldHash], [oldHash]]);

      // The first view brings a new version, and the second one gets changes.
      f.transport.receive(first(two!, 1n));
      f.install(newHash);
      f.transport.receive(first(one!, 2n));
      f.transport.receive(frame(3n, [], [
        { subId: 2, positions: { space: 11n, user: 1n }, delta: empty },
      ]));
      const again = reconnect();
      expect(held(again)).toEqual([[newHash], [oldHash]]);
      expect(again[1]!.positions?.space).toBe(11n);

      // This connection drops before the second view has the new version.
      f.transport.receive(first(again[0]!, 1n));
      const last = reconnect();
      expect(held(last)).toEqual([[newHash], [oldHash]]);
      f.transport.receive(first(last[0]!, 1n));
      f.transport.receive(first(last[1]!, 2n));
      expect(held(reconnect())).toEqual([[newHash], [newHash]]);
      expect(f.errors).toEqual([]);
    });

    it("stops retries for a locally canceled allocation and its dependents", () => {
      const f = fixture();
      f.show();
      for (
        const pending of [
          event("a"),
          event("b", ["a"]),
          event("c", ["b"]),
          event("d"),
        ]
      ) f.submit({ event: pending, changes: [] });
      f.stage([refused("b", { class: "policy" })]);
      f.transport.receive(frame(2n, [committed("a")]));
      f.scheduler.paint();
      f.transport.setConnected(false);
      f.transport.setConnected(true);
      expect(f.transport.events().slice(4)).toEqual([event("d")]);
    });

    it("names a press that waits for the stored row of its item", async () => {
      const f = fixture(undefined, { requiresStoredOwner: true });
      f.show();
      f.submit({
        event: event("plant"),
        changes: item("provisional", 2, "Tulip"),
      });
      expect(f.host.unentered).toEqual([]);
      f.pressItem(2, { subId: 1, event: event("choose"), changes: [] });
      f.submit({ event: event("water"), changes: [] });
      const waiting = f.host.unentered;
      expect(waiting.map(({ event }) => event.subId)).toEqual([1, 1]);
      expect(waiting[0]?.view.instance).toBe(event("choose").instance);
      await f.host.close();
      expect(f.host.unentered).toEqual(waiting);
      expect(f.transport.events().map((e) => e.clientEventId))
        .toEqual([id("plant")]);
    });

    it("names no press after its event was made", async () => {
      const f = fixture(undefined, { requiresStoredOwner: true });
      f.show();
      f.submit({
        event: event("plant"),
        changes: item("provisional", 2, "Tulip"),
      });
      f.pressItem(2, { subId: 1, event: event("choose"), changes: [] });
      f.transport.receive(frame(2n, [committed("plant")]));
      expect(f.host.unentered).toEqual([]);
      await f.host.close();
      expect(f.host.unentered).toEqual([]);
    });

    it("waits for the stored row of a predicted item before entering its press", async () => {
      const f = fixture(undefined, { requiresStoredOwner: true });
      f.show();
      f.submit({
        event: event("plant"),
        changes: item("provisional", 2, "Tulip"),
      });
      const flower = f.root.elements("li")[0];
      const stored = Uint8Array.fromHex(newHash);
      f.pressItem(2, {
        subId: 1,
        event: event("choose", [], "space", stored),
        changes: [setHole(2, 0, "Chosen")],
      });
      f.submit({ event: event("water"), changes: [] });
      expect(f.submissions).toEqual(["commit"]);
      f.stage([{
        kind: "Rekey",
        list: rootList,
        from: "provisional",
        to: newHash,
      }]);
      f.entries.length = 0;
      f.transport.receive(frame(2n, [committed("plant")]));
      expect(f.entries).toEqual(["deliver", "tick", "submit", "submit"]);
      expect(f.root.elements("li")[0]).toBe(flower);
      expect(flower?.textContent).toBe("Chosen");
      expect(f.transport.events().map((e) => e.clientEventId))
        .toEqual(["plant", "choose", "water"].map(id));
      expect(f.transport.events()[1]?.owningRow).toEqual(stored);
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("keeps a press on a confirmed item independent of a predicted insertion", async () => {
      const f = fixture(undefined, { requiresStoredOwner: true });
      f.show();
      f.submit({ changes: item("stored", 2, "Tulip") });
      f.submit({ event: event("plant"), changes: item("pending", 3, "Rose") });
      f.pressItem(2, { subId: 1, event: event("choose"), changes: [] });
      expect(f.transport.events().map((e) => e.clientEventId))
        .toEqual(["plant", "choose"].map(id));
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("waits when a filter first shows a predicted row on a later tick", async () => {
      const f = fixture(undefined, { requiresStoredOwner: true });
      f.show();
      f.submit({ event: event("create"), changes: [] });
      f.stage(item("pending", 3, "Tulip"));
      f.transport.receive(frame(2n));
      f.scheduler.paint();
      f.pressItem(3, { subId: 1, event: event("choose"), changes: [] });
      expect(f.submissions).toHaveLength(1);
      f.stage([{
        kind: "Rekey",
        list: rootList,
        from: "pending",
        to: "stored",
      }]);
      f.transport.receive(frame(3n, [committed("create")]));
      expect(f.transport.events().map((e) => e.clientEventId))
        .toEqual(["create", "choose"].map(id));
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    for (const space of ["space", "other"]) {
      const shares = space === "space";
      it(
        shares
          ? "waits for a row that another view of the instance predicted"
          : "does not wait for events of an instance in another space",
        async () => {
          const f = fixture(undefined, { requiresStoredOwner: true });
          f.show();
          f.open(2, space);
          f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
          f.scheduler.paint();
          f.submit({ event: event("create", [], space), changes: [] }, 2);
          f.stage(item("flower", 3, "Tulip"));
          f.transport.receive(frame(3n));
          f.scheduler.paint();
          f.pressItem(3, { subId: 1, event: event("choose"), changes: [] });
          expect(f.submissions).toHaveLength(shares ? 1 : 2);
          f.transport.receive(frame(4n, [committed("create")]));
          expect(f.submissions).toHaveLength(2);
          expect(f.errors).toEqual([]);
          await f.host.close();
        },
      );
    }

    it("waits across a remount of the same predicted row", async () => {
      const f = fixture(undefined, { requiresStoredOwner: true });
      f.show();
      f.submit({
        event: event("create"),
        changes: item("pending", 2, "Tulip"),
      });
      f.submit({
        changes: [
          { kind: "ListRemove", list: rootList, key: "pending" },
          ...item("pending", 3, "Tulip"),
        ],
      });
      f.pressItem(3, { subId: 1, event: event("choose"), changes: [] });
      expect(f.submissions).toHaveLength(2);
      f.stage([{
        kind: "Rekey",
        list: rootList,
        from: "pending",
        to: "stored",
      }]);
      f.transport.receive(frame(2n, [committed("create")]));
      expect(f.transport.events().map((e) => e.clientEventId))
        .toEqual(["create", "choose"].map(id));
      expect(f.errors).toEqual([]);
      await f.host.close();
    });

    it("rekeys a committed prediction in one paint and retains its DOM node and dependent edit", () => {
      const f = fixture();
      f.show();
      const cause = Uint8Array.of(9, 2);
      f.submit({
        event: event("create"),
        changes: item("provisional", 2, "new"),
      });
      const node = f.root.elements("li")[0];
      f.pressItem(2, {
        subId: 1,
        event: event("edit", ["create"], "space", cause),
        changes: [setHole(2, 0, "edited")],
      });
      f.onDeliver((message) => {
        if (message.kind === "frame") {
          f.stage([{
            kind: "Rekey",
            list: rootList,
            from: "provisional",
            to: "confirmed",
          }]);
        }
        return success();
      });
      f.transport.receive(
        frame(2n, [{
          ...committed("create"),
          minted: [{ site: oldHash, ordinal: 0n, id: newHash }],
        }]),
      );
      expect(f.root.elements("li")).toHaveLength(1);
      f.scheduler.paint();
      expect(f.root.elements("li")).toHaveLength(1);
      expect(f.root.elements("li")[0]).toBe(node);
      expect(node?.textContent).toBe("edited");
      f.transport.setConnected(false);
      f.transport.setConnected(true);
      expect(f.transport.events().map((value) => value.clientEventId)).toEqual(
        ["create", "edit", "edit"].map(id),
      );
      expect(f.transport.events().at(-1)?.owningRow).toEqual(cause);
    });

    for (const kind of ["refused", "fault", "plan-changed"] as const) {
      it(`undoes \`${kind}\` and transitive dependents while keeping unrelated events`, () => {
        const f = fixture();
        f.show();
        f.submit({
          event: event("create"),
          changes: item("provisional", 2, "new"),
        });
        f.submit({
          event: event("edit", ["create"]),
          changes: [setHole(2, 0, "edited")],
        });
        f.submit({
          event: event("edit-again", ["edit"]),
          changes: [setHole(2, 0, "edited again")],
        });
        f.submit({
          event: event("unrelated"),
          changes: [setHole(1, 0, "kept")],
        });
        const reason: Reason = kind === "refused"
          ? { class: "policy" }
          : { class: "unavailable" };
        f.onDeliver((message) => {
          if (message.kind === "frame") {
            f.stage([
              { kind: "ListRemove", list: rootList, key: "provisional" },
              refused("create", reason),
            ]);
          }
          return success();
        });
        f.transport.receive(frame(2n, [
          kind === "refused"
            ? {
              kind,
              generation: 1n,
              clientEventId: id("create"),
              reason: { class: "policy" },
            }
            : { kind, generation: 1n, clientEventId: id("create") },
        ]));
        expect(f.root.elements("li")[0]?.textContent).toBe("edited again");
        f.scheduler.paint();
        expect(f.root.elements("li")).toHaveLength(0);
        expect(f.text()).toBe("kept");
        expect(f.notices).toEqual([refused("create", reason)]);
        if (kind === "plan-changed") {
          const request = f.transport.subscriptions()[1]!;
          expect(request.heldPlanHashes).toEqual([oldHash]);
          const oldButton = f.root.elements("button")[0];
          f.install(newHash);
          f.stage([
            { kind: "Unmount", instance: 1 },
            {
              kind: "Mount",
              instance: 1,
              templateKey: key(1, newHash),
              parent: { kind: "root", subId: 1 },
            },
            setHole(1, 0, "kept"),
          ]);
          f.transport.receive(first(request, 3n));
          f.scheduler.paint();
          expect(f.root.elements("button")[0]).not.toBe(oldButton);
          expect(f.text()).toBe("kept");
        } else {
          expect(f.transport.subscriptions()).toHaveLength(1);
        }
        f.transport.setConnected(false);
        f.transport.setConnected(true);
        expect(f.transport.events().map((value) => value.clientEventId))
          .toEqual(
            ["create", "edit", "edit-again", "unrelated", "unrelated"].map(id),
          );
      });
    }

    it("keeps predictions until the busy deadline and resends the same ordered events", () => {
      const f = fixture();
      f.show();
      const events = [event("a"), event("b", ["a"]), event("c", ["b"])];
      for (const value of events) {
        f.submit({
          event: value,
          changes: [setHole(1, 0, value.clientEventId)],
        });
      }
      f.transport.receive(frame(2n, [
        { kind: "busy", clientEventId: id("a"), retryAfterMs: 20 },
      ]));
      f.scheduler.paint();
      f.scheduler.advance(19);
      expect(f.text()).toBe(id("c"));
      expect(f.transport.events()).toEqual(events);
      f.scheduler.advance(1);
      expect(f.transport.events()).toEqual([...events, ...events]);
      f.transport.receive(
        frame(
          3n,
          events.map((value) => ({
            kind: "committed",
            clientEventId: value.clientEventId,
            generation: 1n,
            positions: { space: 1n },
            minted: [],
            result: { kind: "value", value: { kind: "unit" } },
          })),
        ),
      );
      f.transport.setConnected(false);
      f.transport.setConnected(true);
      expect(f.transport.events()).toEqual([...events, ...events]);
    });

    it("sends the events of all spaces again as soon as it reconnects", () => {
      const f = fixture();
      f.show();
      f.open(2, "other space");
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const slow = event("slow");
      const other = event("other", [], "other space");
      f.submit({ event: slow, changes: [] });
      f.transport.receive(frame(3n, [
        { kind: "busy", clientEventId: slow.clientEventId, retryAfterMs: 10 },
      ]));
      f.submit({ event: other, changes: [] }, 2);
      expect(f.transport.events()).toEqual([slow, other]);
      f.transport.setConnected(false);
      f.transport.setConnected(true);
      expect(f.transport.events()).toEqual([slow, other, slow, other]);
    });

    it("pauses same-space retries and sends until the replacement baselines arrive", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.open(3, "other space");
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      f.transport.receive(first(f.transport.subscriptions()[2]!, 3n));
      const rejected = event("old plan");
      const slow = event("slow");
      const queued = event("queued");
      const other = event("other", [], "other space");
      f.submit({ event: rejected, changes: [] });
      f.submit({ event: slow, changes: [] }, 2);
      f.transport.receive(frame(4n, [
        { kind: "busy", clientEventId: slow.clientEventId, retryAfterMs: 20 },
      ]));
      expect([...f.scheduler.timers.values()]).toContain(1020);
      f.transport.receive(frame(5n, [
        {
          kind: "plan-changed",
          generation: 1n,
          clientEventId: rejected.clientEventId,
        },
      ]));
      const [, , , replaceA, replaceB] = f.transport.subscriptions();
      expect([replaceA?.subId, replaceB?.subId]).toEqual([1, 2]);
      expect([...f.scheduler.timers.values()]).not.toContain(1020);
      f.scheduler.advance(20);
      f.submit({ event: queued, changes: [] });
      f.submit({ event: other, changes: [] }, 3);

      f.transport.receive(frame(6n, [
        { kind: "busy", clientEventId: slow.clientEventId, retryAfterMs: 10 },
      ]));
      expect([...f.scheduler.timers.values()]).not.toContain(1030);
      f.install(newHash);
      f.transport.receive(first(replaceA!, 7n));
      f.scheduler.advance(10);
      expect(f.transport.events()).toEqual([rejected, slow, other]);

      f.transport.receive(first(replaceB!, 8n));
      expect(f.transport.events()).toEqual([
        rejected,
        slow,
        other,
        slow,
        queued,
      ]);
    });

    it("reloads a sibling view when an unmounted view's event returns plan-changed", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const rejected = event("old plan");
      const queued = event("sibling event");
      f.submit({ event: rejected, changes: [] }, 2);
      expect(f.transport.events()).toEqual([rejected]);

      f.host.unmount(2);
      f.transport.receive(frame(3n, [
        {
          kind: "plan-changed",
          generation: 1n,
          clientEventId: rejected.clientEventId,
        },
      ]));
      const requests = f.transport.subscriptions();
      expect(requests.map((request) => request.subId)).toEqual([1, 2, 1]);
      const replacement = requests[2]!;
      expect(replacement.requestId).not.toBe(requests[0]!.requestId);
      f.submit({ event: queued, changes: [] });
      expect(f.transport.events()).toEqual([rejected]);

      f.transport.receive(first(replacement, 4n));
      expect(f.transport.events()).toEqual([rejected, queued]);
    });

    it("marks a busy subscribe or window loading and retries exactly at the deadline", () => {
      const f = fixture();
      f.open();
      const request = f.transport.subscriptions()[0]!;
      f.transport.receive({
        kind: "refusal",
        seq: 1n,
        subId: 1,
        requestId: request.requestId,
        reason: "busy",
        retryAfterMs: 10,
      });
      f.scheduler.advance(9);
      expect(f.transport.subscriptions()).toEqual([request]);
      f.scheduler.advance(1);
      expect(f.transport.subscriptions()).toEqual([request, request]);
      f.stage([mountScreen, setHole(1, 0, "confirmed")]);
      f.transport.receive(first(request, 2n));
      f.scheduler.paint();
      f.host.window(1, { cursor: Uint8Array.of(1), count: 3 });
      const window = f.transport.sent.at(-1)!;
      if (window.kind !== "window") {
        throw new Error("Expected a window request");
      }
      f.transport.receive({
        kind: "refusal",
        seq: 3n,
        subId: 1,
        requestId: window.requestId,
        reason: "busy",
        retryAfterMs: 5,
      });
      f.scheduler.paint();
      expect(f.text()).toBe("confirmed");
      f.scheduler.advance(4);
      expect(f.transport.sent).toHaveLength(3);
      f.scheduler.advance(1);
      expect(f.transport.sent.slice(-2)).toEqual([window, window]);
      f.transport.receive(frame(4n, [], [{
        subId: 1,
        requestId: window.requestId,
        positions: { space: 11n },
        delta: empty,
      }]));
      expect(f.loading).toEqual([[1, true], [1, false], [1, true], [1, false]]);
    });

    it("keeps the confirmed window without reporting a failed action", () => {
      const refusals: unknown[][] = [];
      const f = fixture(undefined, {
        onSubscriptionRefused: (...refusal) => refusals.push(refusal),
      });
      f.show();
      f.host.window(1, { cursor: Uint8Array.of(7), count: 5 });
      const request = f.transport.sent.at(-1)!;
      if (request.kind !== "window") throw new Error("Expected a window");
      f.transport.receive({
        kind: "refusal",
        seq: 2n,
        subId: 1,
        requestId: request.requestId,
        reason: "refused",
        code: "not-found",
      });
      f.scheduler.paint();
      expect(f.text()).toBe("confirmed");
      expect(f.notices).toEqual([]);
      expect(refusals).toEqual([[1, "window", undefined, "not-found"]]);
    });

    it("gives the embedder the limit that a refused view reached", () => {
      const refusals: unknown[][] = [];
      const f = fixture(undefined, {
        onSubscriptionRefused: (...refusal) => refusals.push(refusal),
      });
      f.open();
      const request = f.transport.sent.at(-1)!;
      if (request.kind !== "subscribe") {
        throw new Error("Expected a subscribe request");
      }
      const refusal = {
        kind: "refusal",
        seq: 1n,
        subId: 1,
        requestId: request.requestId,
        reason: "refused",
        code: "budget",
        bound: { limit: "fuel", value: 16_777_216n },
      } as const;
      f.transport.receive(refusal);
      f.scheduler.paint();
      expect(refusals).toEqual([[1, "subscribe", refusal.bound, "budget"]]);
    });

    it("draws a view refused at a limit again when the server asks for it", () => {
      const refusals: unknown[][] = [];
      const f = fixture(undefined, {
        onSubscriptionRefused: (...refusal) => refusals.push(refusal),
      });
      f.show();
      const values = Uint8Array.of(1, 2, 3);
      f.resumed.set(1, values);
      const busy = {
        kind: "refusal",
        subId: 1,
        reason: "busy",
        retryAfterMs: 1_000,
      } as const;
      const opened = f.transport.subscriptions()[0]!.requestId;
      f.transport.receive({ ...busy, seq: 2n, requestId: opened });
      f.scheduler.paint();
      expect(f.text()).toBe("confirmed");
      f.scheduler.advance(1_000);
      const refused = f.transport.subscriptions()[1]!;
      f.stage([{ kind: "Unmount", instance: 1 }]);
      f.transport.receive({
        kind: "refusal",
        seq: 3n,
        subId: 1,
        requestId: refused.requestId,
        reason: "refused",
        code: "budget",
        bound: { limit: "fuel", value: 16_777_216n },
      });
      f.scheduler.paint();
      f.resumed.clear();
      expect(refusals).toHaveLength(1);
      expect(f.root.childNodes).toHaveLength(0);

      // Only a message for the refused request asks for the view again.
      f.transport.receive({ ...busy, seq: 4n, requestId: opened });
      f.scheduler.advance(1_000);
      expect(f.transport.subscriptions()).toHaveLength(2);
      f.transport.receive({ ...busy, seq: 5n, requestId: refused.requestId });
      f.scheduler.advance(999);
      expect(f.transport.subscriptions()).toHaveLength(2);
      f.scheduler.advance(1);
      const again = f.transport.subscriptions()[2]!;
      expect(again.positions).toBeUndefined();
      expect(again.sessionValues).toEqual(values);
      expect(again.provenance).toEqual(new Uint8Array(16).fill(1));
      f.stage([mountScreen, setHole(1, 0, "smaller")]);
      f.transport.receive(first(again, 6n));
      f.scheduler.paint();
      expect(f.text()).toBe("smaller");
      f.transport.receive({ ...busy, seq: 7n, requestId: again.requestId });
      f.scheduler.advance(1_000);
      expect(f.transport.subscriptions()[3]!.sessionValues).toBeUndefined();
      expect(refusals).toHaveLength(1);
    });

    it("keeps a part subscribed when its replacement reaches a limit", () => {
      const refusals: number[] = [];
      const f = fixture(undefined, {
        onSubscriptionRefused: (id) => refusals.push(id),
      });
      f.show(true);
      const busy = (seq: bigint, requestId: number) => {
        f.transport.receive({
          kind: "refusal",
          seq,
          subId: 1,
          requestId,
          reason: "busy",
          retryAfterMs: 10,
        });
        f.scheduler.advance(10);
      };
      busy(2n, f.transport.subscriptions()[0]!.requestId);
      const replacement = f.transport.subscriptions()[1]!;
      f.transport.receive({
        kind: "refusal",
        seq: 3n,
        subId: 1,
        requestId: replacement.requestId,
        reason: "refused",
        code: "budget",
        bound: { limit: "fuel", value: 16_777_216n },
      });
      f.scheduler.paint();
      expect(f.root.childNodes).toHaveLength(0);
      expect(f.targets).toEqual([{ kind: "subscription", subId: 1 }]);
      expect(f.transport.sent.some((m) => m.kind === "unsubscribe")).toBe(
        false,
      );
      busy(4n, replacement.requestId);
      const again = f.transport.subscriptions()[2]!;
      expect(again.positions).toBeUndefined();
      f.stage([mountScreen, setHole(1, 0, "smaller")]);
      f.transport.receive(first(again, 5n));
      f.scheduler.paint();
      expect(f.text()).toBe("smaller");
      expect(refusals).toEqual([]);
      expect(f.errors).toEqual([]);
    });

    it("asks for no refused view that the embedder unmounted", () => {
      const f = fixture(undefined, {
        onSubscriptionRefused: (subId) => f.host.unmount(subId),
      });
      f.open();
      const request = f.transport.subscriptions()[0]!;
      const reply = {
        kind: "refusal",
        subId: 1,
        requestId: request.requestId,
      } as const;
      f.transport.receive({
        ...reply,
        seq: 1n,
        reason: "refused",
        code: "budget",
        bound: { limit: "fuel", value: 16_777_216n },
      });
      f.transport.receive({
        ...reply,
        seq: 2n,
        reason: "busy",
        retryAfterMs: 1_000,
      });
      f.scheduler.advance(1_000);
      expect(f.transport.subscriptions()).toHaveLength(1);
      expect(f.transport.sent.at(-1)!.kind).toBe("unsubscribe");
    });

    it("opens a view whose window was busy again as soon as it reconnects", () => {
      const f = fixture();
      f.show();
      const newWindow = { cursor: Uint8Array.of(7), count: 5 };
      f.host.window(1, newWindow);
      const request = f.transport.sent.at(-1)!;
      if (request.kind !== "window") {
        throw new Error("Expected a window request");
      }
      f.transport.receive({
        kind: "refusal",
        seq: 2n,
        subId: 1,
        requestId: request.requestId,
        reason: "busy",
        retryAfterMs: 30,
      });
      f.transport.setConnected(false);
      f.scheduler.advance(10);
      expect(f.transport.subscriptions()).toHaveLength(1);
      expect(f.text()).toBe("confirmed");
      f.transport.setConnected(true);
      expect(f.transport.subscriptions()[1]?.window).toEqual(newWindow);
    });

    it("resends only unacknowledged events on reconnect with unchanged bytes", () => {
      const f = fixture();
      f.show();
      const events = [event("a"), event("b", ["a"]), event("c")];
      f.submit({ event: events[0], changes: [] });
      f.submit({ event: events[1], changes: [] });
      f.transport.receive(frame(2n, [committed("a")]));
      f.transport.setConnected(false);
      f.submit({ event: events[2], changes: [] });
      expect(f.transport.events()).toEqual(events.slice(0, 2));
      f.transport.setConnected(true);
      expect(f.transport.events()).toEqual([
        ...events.slice(0, 2),
        ...events.slice(1),
      ]);
      expect(f.transport.subscriptions()[1]?.positions).toEqual({
        space: 10n,
        user: 1n,
      });
    });
  });

  describe("a burst of events", () => {
    const names = Array.from({ length: 40 }, (_, i) => "step" + i);
    const sent = (f: ReturnType<typeof fixture>) =>
      f.transport.events().map((event) => event.clientEventId);

    it("sends a window of them and one more for each reply", () => {
      const f = fixture();
      f.show();
      for (const name of names) f.submit({ event: event(name), changes: [] });
      expect(sent(f)).toEqual(names.slice(0, EVENT_WINDOW).map(id));
      names.forEach((name, i) => {
        f.transport.receive(frame(BigInt(2 + i), [committed(name)]));
        expect(sent(f)).toEqual(names.slice(0, EVENT_WINDOW + i + 1).map(id));
      });
    });

    it("hands all of them to a transport that keeps a journal", () => {
      const f = fixture(undefined, { recoverEvents: () => Promise.resolve() });
      f.show();
      for (const name of names) f.submit({ event: event(name), changes: [] });
      expect(sent(f)).toEqual(names.map(id));
    });
  });

  describe("cleanup", () => {
    it("keeps an unmounted view's event until outstanding attempts are answered", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const earlier = event("earlier");
      const overlapping = event("overlapping");
      f.submit({ event: earlier, changes: [] });
      f.submit({ event: overlapping, changes: [] }, 2);
      for (const seq of [3n, 4n]) {
        f.transport.receive(frame(seq, [
          {
            kind: "busy",
            clientEventId: earlier.clientEventId,
            retryAfterMs: 5,
          },
        ]));
        f.scheduler.advance(5);
      }
      expect(f.transport.events()).toEqual([
        earlier,
        overlapping,
        earlier,
        overlapping,
        earlier,
        overlapping,
      ]);

      const busy = {
        kind: "busy",
        clientEventId: overlapping.clientEventId,
        retryAfterMs: 10,
      } as const;
      f.transport.receive(frame(5n, [busy]));
      f.host.unmount(2);
      const { pendingEventSpace } = f.host.accessForTestingOnly;
      expect(pendingEventSpace(overlapping.clientEventId)).toBe(
        overlapping.space,
      );

      f.transport.receive(frame(6n, [busy]));
      expect(pendingEventSpace(overlapping.clientEventId)).toBe(
        overlapping.space,
      );
      f.transport.receive(frame(7n, [
        {
          kind: "plan-changed",
          generation: 1n,
          clientEventId: overlapping.clientEventId,
        },
      ]));
      expect(pendingEventSpace(overlapping.clientEventId)).toBeUndefined();
      expect(f.transport.subscriptions().map(({ subId }) => subId)).toEqual([
        1,
        2,
        1,
      ]);
    });

    it("drops an unmounted event after its reconnect replay returns busy", () => {
      const f = fixture();
      f.show();
      const pending = event("pending");
      f.submit({ event: pending, changes: [] });
      expect(f.transport.events()).toEqual([pending]);

      f.transport.setConnected(false);
      f.transport.setConnected(true);
      f.transport.receive(first(f.transport.subscriptions().at(-1)!));
      expect(f.transport.events()).toEqual([pending, pending]);
      f.transport.receive(frame(2n, [{
        kind: "busy",
        clientEventId: pending.clientEventId,
        retryAfterMs: 10,
      }]));

      const { pendingEventSpace } = f.host.accessForTestingOnly;
      expect(pendingEventSpace(pending.clientEventId)).toBe(pending.space);
      f.host.unmount(1);
      expect(pendingEventSpace(pending.clientEventId)).toBeUndefined();
      f.scheduler.advance(10);
      expect(f.transport.events()).toEqual([pending, pending]);
    });

    it("cancels an unmounted view's busy retry and keeps the other view's deadline", () => {
      const f = fixture();
      f.show();
      f.open(2);
      f.transport.receive(first(f.transport.subscriptions()[1]!, 2n));
      const unmounted = event("unmounted");
      const unanswered = event("unanswered");
      const retained = event("retained");
      f.submit({ event: unmounted, changes: [] });
      f.submit({ event: unanswered, changes: [] });
      f.submit({ event: retained, changes: [] }, 2);
      f.transport.receive(frame(3n, [
        {
          kind: "busy",
          clientEventId: unmounted.clientEventId,
          retryAfterMs: 10,
        },
        {
          kind: "busy",
          clientEventId: retained.clientEventId,
          retryAfterMs: 20,
        },
      ]));
      const { pendingEventSpace } = f.host.accessForTestingOnly;
      expect(pendingEventSpace(unmounted.clientEventId)).toBe(unmounted.space);
      f.host.unmount(1);
      expect(pendingEventSpace(unmounted.clientEventId)).toBeUndefined();
      expect(pendingEventSpace(unanswered.clientEventId)).toBe(
        unanswered.space,
      );
      expect(pendingEventSpace(retained.clientEventId)).toBe(retained.space);
      expect(f.transport.sent.at(-1)).toEqual({
        kind: "unsubscribe",
        subId: 1,
      });
      f.transport.receive(frame(4n, [
        {
          kind: "busy",
          clientEventId: unanswered.clientEventId,
          retryAfterMs: 5,
        },
      ]));
      expect(pendingEventSpace(unanswered.clientEventId)).toBeUndefined();
      const deadlines = [...f.scheduler.timers.values()];
      expect(deadlines).toContain(1020);
      expect(deadlines).not.toContain(1010);
      expect(deadlines).not.toContain(1005);
      f.scheduler.advance(10);
      expect(f.transport.events()).toEqual([unmounted, unanswered, retained]);
      f.scheduler.advance(10);
      expect(f.transport.events()).toEqual([
        unmounted,
        unanswered,
        retained,
        retained,
      ]);
    });

    it("previews only when the worker advertises support", async () => {
      for (const capability of ["", ",canPrepare:true"]) {
        const workerUrl = new URL(
          `data:text/javascript,self.onmessage=()=>self.postMessage({ready:true${capability}})`,
        );
        const ready = Promise.withResolvers<void>();
        const worker = openWorkerCore(workerUrl, workerUrl, ready.resolve);
        try {
          expect(worker.core.canPrepare?.()).toBe(false);
          await ready.promise;
          expect(worker.core.canPrepare?.()).toBe(Boolean(capability));
        } finally {
          worker.close();
        }
      }
    });

    it("tells the host why the core refused a delivery", async () => {
      const worker = openWorkerCore(refusingCore("invalid_plan"));
      try {
        await expect(
          worker.core.deliverAndTick!(Uint8Array.of(67, 82, 65, 66, 1), 1),
        )
          .rejects.toMatchObject({ cause: "invalid_plan" });
      } finally {
        worker.close();
      }
    });

    it("terminates the worker and aborts a stalled delivery on close", async () => {
      using terminate = spy(Worker.prototype, "terminate");
      const workerUrl = new URL("data:text/javascript,self.onmessage=()=>{}");
      const worker = openWorkerCore(workerUrl, workerUrl);
      const f = fixture(undefined, { releaseCore: worker.close });
      try {
        f.show();
        let reply: Promise<Bytes> | undefined;
        f.onDeliver((message) =>
          reply = Promise.resolve(
            worker.core.deliver(encodeMessage(message)),
          )
        );
        f.transport.receive(frame(2n));
        f.transport.receive(frame(3n));
        expect(reply).toBeDefined();
        const closed = f.host.close();
        await Promise.resolve();
        expect(terminate.calls).toHaveLength(1);
        await expect(reply).rejects.toThrow("Browser core worker shut down");
        await closed;
        expect(f.deliveries.map((message) => message.seq)).toEqual([1n, 2n]);
        expect(f.targets).toEqual([]);
        expect(f.transport.closed).toBe(true);
        expect(f.errors).toEqual([]);
      } finally {
        worker.close();
      }
    });

    it("waits until the gestures made behind a busy core are events", async () => {
      const f = fixture();
      f.show();
      expect(f.host.gesturesEntered()).toBe(undefined);
      const delivery = Promise.withResolvers<Bytes>();
      f.onDeliver(() => delivery.promise);
      f.transport.receive(frame(2n));
      f.submit({ event: event("a"), changes: [] });
      const entered = f.host.gesturesEntered();
      f.submit({ event: event("b"), changes: [] });
      expect(f.transport.events()).toEqual([]);
      delivery.resolve(success());
      await entered;
      expect(f.transport.events().map((e) => e.clientEventId))
        .toEqual([id("a"), id("b")]);
      expect(f.host.gesturesEntered()).toBe(undefined);
      await f.host.close();
    });

    it("does not wait for work of the core that no gesture made", async () => {
      const f = fixture();
      f.show();
      const delivery = Promise.withResolvers<Bytes>();
      f.onDeliver(() => delivery.promise);
      f.transport.receive(frame(2n));
      expect(f.host.gesturesEntered()).toBe(undefined);
      expect(f.host.unentered).toEqual([]);
      delivery.resolve(success());
      await f.host.close();
    });

    it("names a gesture and does not wait for it while the core loads", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      const loaded = Promise.withResolvers<Bytes>();
      f.onDeliver(() => loaded.promise);
      f.open();
      f.paint([mountScreen, setHole(1, 0, "confirmed"), setHole(1, 1, "")]);
      f.submit({ event: event("a"), changes: [] });
      expect(f.host.gesturesEntered()).toBe(undefined);
      expect(f.host.unentered).toHaveLength(1);
      expect(f.transport.events()).toEqual([]);
      const closed = f.host.close();
      expect(f.host.unentered).toHaveLength(1);
      loaded.resolve(success());
      await closed;
    });

    it("waits for the gesture that the core is turning into an event", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      f.show();
      f.submit({ event: event("a"), changes: [] });
      expect(f.submissions).toHaveLength(1);
      const entered = f.host.gesturesEntered();
      // The core can take as long as it needs.
      f.scheduler.advance(60_000);
      expect(f.transport.events()).toEqual([]);
      expect(f.host.unentered).toHaveLength(1);
      f.committedReply.resolve();
      await entered;
      expect(f.transport.events().map((e) => e.clientEventId))
        .toEqual([id("a")]);
      expect(f.host.unentered).toEqual([]);
      await f.host.close();
    });

    it("stops waiting for a gesture when it closes", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      f.show();
      f.submit({ event: event("a"), changes: [] });
      const entered = f.host.gesturesEntered();
      expect(entered).toBeInstanceOf(Promise);
      const closed = f.host.close();
      await entered;
      expect(f.transport.events()).toEqual([]);
      await closed;
    });

    it("stops waiting for a gesture when the core fails", async () => {
      const f = fixture(undefined, { pendingDisplay: true });
      f.show();
      f.submit({ event: event("a"), changes: [] });
      const entered = f.host.gesturesEntered();
      expect(entered).toBeInstanceOf(Promise);
      const failure = new Error("Browser core worker failed");
      f.committedReply.reject(failure);
      await entered;
      expect(f.errors).toEqual([failure]);
      expect(f.transport.events()).toEqual([]);
      expect(f.host.unentered).toHaveLength(1);
      await f.host.close();
    });

    it("unsubscribes a caller-owned core after its in-flight delivery settles", async () => {
      const f = fixture(undefined, { callerOwnedCore: true });
      f.show();
      const delivery = Promise.withResolvers<Bytes>();
      const unsubscribed = Promise.withResolvers<void>();
      f.onDeliver(() => delivery.promise);
      f.onSessionUnsubscribe(() => {
        unsubscribed.resolve();
        return success();
      });
      f.transport.receive(frame(2n));
      expect(f.deliveries.map((message) => message.seq)).toEqual([1n, 2n]);

      await f.host.close();
      expect(f.transport.closed).toBe(true);
      expect(f.targets).toEqual([]);
      delivery.resolve(success());
      await unsubscribed.promise;

      expect(f.targets).toEqual([{
        kind: "session",
        sessionId: id("session"),
      }]);
      expect(f.errors).toEqual([]);
    });

    it("releases an idle core after the session unsubscribe deadline", async () => {
      const f = fixture(undefined, { shutdownTimeoutMs: 10 });
      f.show();
      const stalled = Promise.withResolvers<Bytes>();
      f.onSessionUnsubscribe(() => stalled.promise);
      const closed = f.host.close();
      await Promise.resolve();
      expect(f.targets).toEqual([{
        kind: "session",
        sessionId: id("session"),
      }]);
      f.scheduler.advance(9);
      expect(f.releases).toBe(0);
      f.scheduler.advance(1);
      await closed;
      expect(f.releases).toBe(1);
      expect(f.scheduler.timers.size).toBe(0);
    });

    it("counts editor packets only against the shared byte limit", async () => {
      const packet = (seq: bigint) => ({
        kind: "editors" as const,
        seq,
        updates: [{
          editors: [{
            subId: 1,
            view: 2,
            hole: 3,
            at: {
              space: "a1".repeat(32),
              instance: "a2".repeat(32),
              path: [],
              planHash: "a3".repeat(32),
              template: 4,
              mount: 5,
            },
          }],
          update: { kind: "snapshot" as const, version: 4n, text: "Milk" },
        }],
      });
      const limit = 257 * encodeMessage(packet(3n)).length +
        encodeMessage(frame(260n)).length;
      const f = fixture(undefined, { maxQueuedDeliveryBytes: limit });
      f.show();
      const stalled = Promise.withResolvers<Bytes>();
      f.onDeliver(() => stalled.promise);
      f.transport.receive(frame(2n));
      for (let seq = 3n; seq < 260n; seq++) f.transport.receive(packet(seq));
      f.transport.receive(frame(260n));
      expect(f.errors).toEqual([]);
      f.transport.receive(packet(261n));
      expect(f.errors).toEqual([
        new Error("Row client delivery backlog exceeded"),
      ]);
      await f.host.close();
      stalled.resolve(success());
    });

    it("closes on delivery byte overflow while a core call is stalled", async () => {
      const bytesPerFrame = encodeMessage(frame(2n)).byteLength;
      const f = fixture(undefined, {
        maxQueuedDeliveryBytes: bytesPerFrame * 2,
      });
      f.show();
      const stalled = Promise.withResolvers<Bytes>();
      f.onDeliver(() => stalled.promise);
      for (const seq of [2n, 3n, 4n]) f.transport.receive(frame(seq));
      expect(f.errors).toEqual([]);
      f.transport.receive(frame(5n));
      expect(f.errors).toEqual([
        new Error("Row client delivery backlog exceeded"),
      ]);
      f.transport.receive(frame(6n));
      await f.host.close();
      stalled.resolve(success());
      expect(f.deliveries.map((message) => message.seq)).toEqual([1n, 2n]);
      expect(f.transport.closed).toBe(true);
      expect(f.releases).toBe(1);
    });

    it("closes safely from a refusal callback during a paint", async () => {
      const f = fixture(() => f.host.close());
      f.show();
      f.stage([refused("a", { class: "policy" })]);
      f.transport.receive(frame(2n));
      f.scheduler.paint();
      await f.host.close();
      expect(f.root.childNodes).toHaveLength(0);
      expect(f.targets).toEqual([{
        kind: "session",
        sessionId: id("session"),
      }]);
      expect(f.errors).toEqual([]);
    });

    it("unsubscribes the view and session and releases DOM, listeners, frames, and retries", async () => {
      const f = fixture();
      f.show();
      const button = f.root.elements("button")[0]!;
      f.submit({ event: event("a"), changes: [] });
      f.transport.receive(
        frame(2n, [{ kind: "busy", clientEventId: id("a"), retryAfterMs: 10 }]),
      );
      f.host.unmount(1);
      expect(f.transport.sent.at(-1)).toEqual({
        kind: "unsubscribe",
        subId: 1,
      });
      expect(f.root.elements("button")).toHaveLength(0);
      expect(button.listeners.get("click")?.size).toBe(0);
      expect(f.scheduler.frames.size).toBe(1);
      expect(f.scheduler.timers.size).toBe(0);
      await f.host.close();
      await f.host.close();
      expect(f.targets).toEqual([
        { kind: "subscription", subId: 1 },
        { kind: "session", sessionId: id("session") },
      ]);
      expect(f.entries.filter((entry) => entry === "unsubscribe")).toHaveLength(
        2,
      );
      expect(f.root.childNodes).toHaveLength(0);
      expect(f.root.captures.get("compositionstart")?.size).toBe(0);
      expect(f.transport.listener).toBeUndefined();
      expect(f.transport.closed).toBe(true);
      expect(f.scheduler.frames.size).toBe(0);
      expect(f.scheduler.timers.size).toBe(0);
      expect(f.releases).toBe(1);
    });
  });

  const native = {
    ignore:
      Deno.permissions.querySync({ name: "run", command: "cargo" }).state !==
        "granted",
  };
  describe("WASM boundary", native, () => {
    async function releaseCore() {
      const cwd = new URL("../../core/", import.meta.url);
      const cargo = async (...args: string[]) => {
        const result = await new Deno.Command("cargo", {
          cwd,
          args,
          stdout: "piped",
          stderr: "piped",
        }).output();
        if (!result.success) {
          throw new Error(new TextDecoder().decode(result.stderr));
        }
        return result.stdout;
      };
      await cargo(
        "build",
        "--locked",
        "-p",
        "commonfabric-core-wasm",
        "--target",
        "wasm32-unknown-unknown",
        "--profile",
        "wasm-release",
      );
      const wasm = await Deno.readFile(
        new URL(
          (Deno.env.get("CARGO_TARGET_DIR") ?? "target") +
            "/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm",
          cwd,
        ),
      );
      const { instance } = await WebAssembly.instantiate(wasm, {});
      const vectors = new FrameReader(
        await cargo(
          "run",
          "--locked",
          "-q",
          "--example",
          "browser_vectors",
        ),
        "payload",
      );
      const component = decodeServerMessage(vectors.blob());
      const scan = decodeServerMessage(vectors.blob());
      const baseline = vectors.blob();
      const release = vectors.blob();
      vectors.end();
      if (component.kind !== "first" || scan.kind !== "first") {
        throw new Error("Expected a component subscription");
      }
      return { component, scan, baseline, release, instance };
    }

    it("keeps a 1 MiB bundle and debug section out of subscribe, first and delta bytes (T-CLIENT-22)", async () => {
      const modules = new Map(
        Array.from(
          { length: 16 },
          (_, i) => [i + ".ts", new Uint8Array(65536).fill(65 + i)] as const,
        ),
      );
      // Replay the checked Rust releases with the same view and transport
      // sequence in both sessions. Only the explicit reply can differ.
      async function replay(hasSource: boolean) {
        const { instance, baseline, release } = await releaseCore();
        const initial = decodeServerMessage(baseline);
        const delta = decodeServerMessage(release);
        if (initial.kind !== "first" || delta.kind !== "frame") {
          throw new Error("Expected view releases");
        }
        const { document, root } = testDom();
        const transport = new MemoryTransport();
        const scheduler = new TestScheduler();
        const entries: CoreEntry[] = [];
        const errors: unknown[] = [];
        const host = new RowClientHost({
          document,
          root,
          transport,
          sessionId: "01",
          core: bindWasmCore(instance.exports),
          codec: browserCoreCodec,
          entryCounter: {
            count(entry) {
              entries.push(entry);
            },
          },
          clock: scheduler,
          scheduler,
          onError: (e) => errors.push(e),
        });
        const plans = new FrameReader(initial.plans, "payload");
        const [planHash] = plans.list(() => {
          const hash = plans.bytes(32).toHex();
          plans.blob();
          return hash;
        });
        if (!planHash) throw new Error("Expected a released plan");
        const found = {
          kind: "found",
          planHash,
          bundleHash: newHash,
          compilerVersion: "v1",
          entry: "0.ts",
          modules,
          lock: Uint8Array.of(42),
          debug: Uint8Array.of(99, 98),
        } as const;

        using send = spy(transport, "send");
        const extra = hasSource ? { bundle: found, debug: found.debug } : {};
        host.subscribe({
          subId: 1,
          space: "01",
          instance: "02",
          view: 0,
          parameters: empty,
          window: { cursor: empty, count: 5 },
          includeChanges: true,
          ...extra,
        });
        expect(transport.sent.map((m) => m.kind)).toEqual(["subscribe"]);
        const subscribe = send.calls[0]!.args[0];
        const screen = encodeMessage({ ...initial, ...extra });
        expect(screen).toEqual(baseline);
        transport.listener!.receive(screen);
        scheduler.paint();
        const read = host.fetchSource(planHash);
        const request = transport.sent.at(-1);
        if (request?.kind !== "source") {
          throw new Error("Missing source request");
        }
        transport.receive({
          kind: "bundle",
          seq: 2n,
          requestId: request.requestId,
          result: hasSource ? found : { kind: "no-source", planHash },
        });
        const result = await read;
        expect(result.kind).toBe(hasSource ? "found" : "no-source");
        if (result.kind === "found") {
          expect(result.debug).toEqual(found.debug);
          expect(result.modules.size).toBe(modules.size);
          for (const [name, bytes] of modules) {
            expect(result.modules.get(name)?.toHex()).toBe(bytes.toHex());
          }
        }
        expect(entries).toEqual(["deliver", "tick"]);
        const update = encodeMessage({
          ...delta,
          seq: 3n,
          ...extra,
          deltas: delta.deltas.map((d) => ({ ...d, ...extra })),
        });
        expect(update).toEqual(encodeMessage({ ...delta, seq: 3n }));
        transport.listener!.receive(update);
        scheduler.paint();
        expect(errors).toEqual([]);
        expect(entries).toEqual(["deliver", "tick", "deliver", "tick"]);
        expect(root.elements("button")[0]?.textContent).toBe("2");
        if (result.kind === "found") {
          const edited = new Map(result.modules);
          edited.set(
            result.entry,
            new TextEncoder().encode("export const a =\n;"),
          );
          const save = host.savePattern({ ...result, modules: edited });
          const sent = transport.sent.at(-1);
          if (sent?.kind !== "save") throw new Error("Missing save request");
          expect(sent.bundle.modules.get(result.entry)).toEqual(
            edited.get(result.entry),
          );
          expect(sent.bundle.lock).toEqual(found.lock);
          expect(sent.bundle).not.toHaveProperty("debug");
          const diagnostics = [{
            file: result.entry,
            line: 2,
            column: 1,
            rule: "syntax",
            severity: "error",
            message: "Missing expression",
          }] as const;
          transport.receive({
            kind: "saved",
            seq: 4n,
            requestId: sent.requestId,
            result: { kind: "rejected", diagnostics },
          });
          expect(await save).toEqual({ kind: "rejected", diagnostics });
        }
        await host.close();
        return [subscribe, screen, update];
      }

      expect(await replay(true)).toEqual(await replay(false));
    });

    it("sends mounted handles and payloads, refuses bad gestures, and expires idle rows", async () => {
      const { instance, component } = await releaseCore();
      const { document, root } = testDom();
      const scheduler = new TestScheduler();
      const transport = new MemoryTransport();
      const errors: unknown[] = [];
      const notices: unknown[] = [];
      const reads: string[] = [];
      let row = "01".repeat(32);
      const host = new RowClientHost({
        document,
        root,
        scheduler,
        clock: scheduler,
        transport,
        sessionId: "01",
        core: bindWasmCore(instance.exports),
        codec: browserCoreCodec,
        entryCounter: { count() {} },
        onError: (error) => errors.push(error),
        renderer: {
          onRefused: (notice) => notices.push(notice),
          components: {
            readHandle: (_element, _event, name) => {
              reads.push(name);
              return { handled: true, value: { relation: 0, id: row } };
            },
          },
        },
      });
      const inputs = () => root.elements("cf-input");
      for (const subId of [1, 2]) {
        host.subscribe({
          subId,
          space: "01",
          instance: "02",
          view: 0,
          parameters: empty,
          window: { cursor: empty, count: 5 },
          includeChanges: subId === 1,
        });
        transport.receive({
          ...component,
          seq: BigInt(subId),
          subId,
          requestId: subId,
          changes: subId === 1 ? component.changes : undefined,
        });
      }
      expect(errors).toEqual([]);
      const early = inputs()[0]!;
      expect(early.textContent).toBe("7");
      scheduler.paint();
      expect(inputs()[0]).toBe(early);
      expect(inputs()).toHaveLength(2);
      const send = (index: number, value: unknown) =>
        inputs()[index]!.dispatch(
          new CustomEvent("cf-submit", { detail: { value } }),
        );
      send(0, "wrong type");
      send(0, "a".repeat(1_048_576 + 1));
      inputs()[0]!.dispatch(new CustomEvent("cf-submit", { detail: {} }));
      send(0, {});
      row = "00".repeat(32);
      send(0, 12n);
      expect(notices).toHaveLength(5);
      expect(transport.events()).toHaveLength(0);
      row = "01".repeat(32);
      send(1, 42n);
      expect(reads).toContain("lookup");
      expect(transport.events()).toHaveLength(1);
      const args = new FrameReader(transport.events()[0]!.arguments, "payload");
      expect([args.u32(), args.u32(), args.u8(), args.u64()]).toEqual([
        2,
        0,
        2,
        42n,
      ]);
      expect([args.u32(), args.u8(), args.u32(), args.bytes(32).toHex()])
        .toEqual([1, 10, 0, row]);
      args.end();
      // Expiry is inclusive through second 2. The clock starts at 1000 ms.
      scheduler.advance(1_999);
      expect(inputs().map((input) => input.textContent)).toEqual(["7", "7"]);
      scheduler.advance(1);
      send(1, 43n);
      expect(notices).toHaveLength(6);
      expect(transport.events()).toHaveLength(1);
      scheduler.paint();
      expect(inputs().map((input) => input.textContent)).toEqual(["", ""]);
      expect(scheduler.timers.size).toBe(0);
      expect(errors).toEqual([]);
      await host.close();
    });

    it("marks a new socket before a catch-up and keeps that sibling live after a replacement", async () => {
      const { instance, scan } = await releaseCore();
      const { document, root } = testDom();
      const scheduler = new TestScheduler();
      const transport = new MemoryTransport();
      const errors: unknown[] = [];
      const core = bindWasmCore(instance.exports);
      const deliveries = spy(core, "deliver");
      const host = new RowClientHost({
        document,
        root,
        scheduler,
        clock: scheduler,
        transport,
        sessionId: "01",
        core,
        codec: browserCoreCodec,
        entryCounter: { count() {} },
        onError: (error) => errors.push(error),
      });
      for (const subId of [1, 2]) {
        host.subscribe({
          subId,
          space: "01",
          instance: "02",
          view: 0,
          parameters: empty,
          window: { cursor: empty, count: 5 },
          includeChanges: true,
        });
        transport.receive({
          ...scan,
          subId,
          requestId: subId,
          seq: BigInt(subId),
        });
      }
      scheduler.paint();
      const before = root.textContent;
      transport.setConnected(false);
      transport.setConnected(true);
      const [a, b] = transport.subscriptions().slice(2);
      if (!a || !b) throw new Error("Expected both subscriptions");
      transport.receive(frame(1n, [], [{
        subId: a.subId,
        requestId: a.requestId,
        positions: scan.positions,
        delta: empty,
      }]));
      const identifiers = scan.identifiers.slice();
      identifiers[4] = 2;
      transport.receive({
        ...scan,
        identifiers,
        seq: 2n,
        subId: b.subId,
        requestId: b.requestId,
      });
      const live = encodeMessage({
        ...scan,
        identifiers,
        seq: 3n,
        subId: a.subId,
        requestId: a.requestId,
      });
      baselineMode.set(live, "live");
      transport.listener!.receive(live);
      scheduler.paint();
      const fragments = deliveries.calls.map(({ args }) =>
        readEnvelope(args[0])
      );
      expect(fragments.map(({ kind }) => kind)).toEqual([4, 4, 0x47, 5, 4, 4]);
      expect(fragments[2]!.body).toEqual(empty);
      expect(errors).toEqual([]);
      expect(root.textContent).toBe(before);
      await host.close();
    });

    it("adopts a new session ID on reconnect and closes that session", async () => {
      const { instance, scan } = await releaseCore();
      const { document, root } = testDom();
      const scheduler = new TestScheduler();
      const transport = new MemoryTransport();
      const errors: unknown[] = [];
      const core = bindWasmCore(instance.exports);
      const unsubscribe = spy(core, "unsubscribe");
      const host = new RowClientHost({
        document,
        root,
        scheduler,
        clock: scheduler,
        transport,
        sessionId: "01",
        core,
        codec: browserCoreCodec,
        entryCounter: { count() {} },
        onError: (error) => errors.push(error),
      });
      host.subscribe({
        subId: 1,
        space: "01",
        instance: "02",
        view: 0,
        parameters: empty,
        window: { cursor: empty, count: 5 },
        includeChanges: true,
      });
      transport.receive(scan);
      scheduler.paint();
      const before = root.textContent;
      transport.setConnected(false);
      transport.setConnected(true);
      const identifiers = scan.identifiers.slice();
      expect(new FrameReader(identifiers, "payload").identifier()).toBe("01");
      identifiers[4] = 2;
      transport.receive({
        ...scan,
        identifiers,
        requestId: transport.subscriptions().at(-1)!.requestId,
      });
      scheduler.paint();
      expect(root.textContent).toBe(before);
      root.elements("button")[0]!.dispatch(new Event("click"));
      expect(transport.events()[0]?.clientEventId.startsWith("02")).toBe(true);
      await host.close();
      expect(unsubscribe.calls.at(-1)?.args).toEqual([{
        kind: "session",
        sessionId: "02",
      }]);
      expect(errors).toEqual([]);
    });

    it("takes a gesture between a new baseline and its paint", async () => {
      const { instance, scan } = await releaseCore();
      const { document, root } = testDom();
      const scheduler = new TestScheduler();
      const transport = new MemoryTransport();
      const errors: unknown[] = [];
      const notices: unknown[] = [];
      const host = new RowClientHost({
        document,
        root,
        scheduler,
        clock: scheduler,
        transport,
        sessionId: "01",
        core: bindWasmCore(instance.exports),
        codec: browserCoreCodec,
        entryCounter: { count() {} },
        onError: (error) => errors.push(error),
        renderer: { onRefused: (notice) => notices.push(notice) },
      });
      host.subscribe({
        subId: 1,
        space: "01",
        instance: "02",
        view: 0,
        parameters: empty,
        window: { cursor: empty, count: 5 },
        includeChanges: true,
      });
      transport.receive(scan);
      scheduler.paint();
      transport.setConnected(false);
      transport.setConnected(true);
      const { requestId } = transport.subscriptions().at(-1)!;
      // The new connection has a session of its own.
      const identifiers = scan.identifiers.slice();
      identifiers[4] = 2;
      transport.receive({ ...scan, identifiers, requestId });
      for (let i = 0; i < 2; i++) {
        root.elements("button")[0]!.dispatch(new Event("click"));
      }
      scheduler.paint();
      expect(errors).toEqual([]);
      expect(notices).toEqual([]);
      const ids = transport.events().map((event) => event.clientEventId);
      expect(ids).toHaveLength(2);
      expect(new Set(ids).size).toBe(2);
      await host.close();
    });

    it("sends a dependent event again after reconnecting between delivery and paint", async () => {
      const { instance, scan } = await releaseCore();
      const { document, root } = testDom();
      const scheduler = new TestScheduler();
      const transport = new MemoryTransport();
      const errors: unknown[] = [];
      const host = new RowClientHost({
        document,
        root,
        scheduler,
        clock: scheduler,
        transport,
        sessionId: "01",
        core: bindWasmCore(instance.exports),
        codec: browserCoreCodec,
        entryCounter: { count() {} },
        onError: (error) => errors.push(error),
      });
      host.subscribe({
        subId: 1,
        space: "01",
        instance: "02",
        view: 0,
        parameters: empty,
        window: { cursor: empty, count: 5 },
        includeChanges: true,
      });
      transport.receive(scan);
      scheduler.paint();
      for (let i = 0; i < 2; i++) {
        root.elements("button")[0]!.dispatch(new Event("click"));
      }
      const [create, follow] = transport.events();
      expect(follow!.dependencies).toEqual([create!.clientEventId]);
      transport.receive(frame(2n, [{
        kind: "committed",
        clientEventId: create!.clientEventId,
        generation: 1n,
        positions: { space: 1n },
        minted: [],
        result: { kind: "value", value: { kind: "unit" } },
      }]));
      transport.setConnected(false);
      transport.setConnected(true);
      // The answer lists no row for the one that the second event names. Only
      // the server can tell whether that row exists (CLIENT-46).
      expect(transport.events().map((event) => event.clientEventId)).toEqual([
        create!.clientEventId,
        follow!.clientEventId,
        follow!.clientEventId,
      ]);
      expect(errors).toEqual([]);
      await host.close();
    });

    it("settles a deferred write after two replacement baselines in the release core", async () => {
      const { instance, baseline, release } = await releaseCore();
      const initial = decodeServerMessage(baseline);
      const delta = decodeServerMessage(release);
      if (
        initial.kind !== "first" || delta.kind !== "frame" || !initial.changes
      ) throw new Error("Expected filled baseline and frame");
      expect(encodeMessage(initial)).toEqual(baseline);
      expect(encodeMessage(delta)).toEqual(release);
      expect(
        browserCoreCodec.decodeChanges(initial.changes).changes.map((c) =>
          c.kind
        ),
      ).toEqual(["Mount", "SetHole"]);
      const { document, root } = testDom();
      const transport = new MemoryTransport();
      const scheduler = new TestScheduler();
      const errors: unknown[] = [];
      const notices: unknown[] = [];
      const host = new RowClientHost({
        document,
        root,
        transport,
        sessionId: "01",
        core: bindWasmCore(instance.exports),
        codec: browserCoreCodec,
        entryCounter: { count() {} },
        scheduler,
        clock: scheduler,
        onError: (error) => errors.push(error),
        renderer: { onRefused: (notice) => notices.push(notice) },
      });
      const counts = () =>
        root.elements("button").map((button) => button.textContent);
      for (const subId of [1, 2]) {
        host.subscribe({
          subId,
          space: "01",
          instance: "02",
          view: 0,
          parameters: empty,
          window: { cursor: empty, count: 5 },
          includeChanges: true,
        });
        transport.receive({
          ...initial,
          subId,
          requestId: subId,
          seq: BigInt(subId),
        });
      }
      scheduler.paint();
      expect(errors).toEqual([]);
      expect(counts()).toEqual(["1", "1"]);
      host.submit({
        instance: 1,
        subId: 1,
        bindingIndex: 0,
        eventType: "click",
        handles: { bytes: Uint8Array.of(1, 2, 3) },
      });
      expect(transport.events()[0]?.clientEventId).toBe(
        delta.outcomes[0]?.clientEventId,
      );
      expect(counts()).toEqual(["2", "2"]);
      transport.receive(frame(4n));
      const [, , a, b] = transport.subscriptions();
      if (!a || !b) throw new Error("Expected replacement requests");
      transport.receive({ ...initial, seq: 5n });
      transport.receive({
        ...initial,
        seq: 6n,
        subId: a.subId,
        requestId: a.requestId,
      });
      transport.receive({ ...delta, seq: 7n });
      transport.receive({
        ...initial,
        seq: 8n,
        subId: b.subId,
        requestId: b.requestId,
      });
      scheduler.paint();
      expect(errors).toEqual([]);
      expect(counts()).toEqual(["2", "1"]);
      expect(transport.events()).toHaveLength(1);
      host.window(1, { cursor: Uint8Array.of(1), count: 1 });
      const request = transport.sent.at(-1);
      if (request?.kind !== "window") throw new Error("Missing window request");
      transport.receive({
        kind: "refusal",
        seq: 9n,
        subId: 1,
        requestId: request.requestId,
        reason: "refused",
        code: "not-found",
      });
      transport.receive({
        ...delta,
        seq: 10n,
        outcomes: [],
        deltas: [{
          ...delta.deltas[0]!,
          requestId: request.requestId,
          positions: { space: 10n },
        }],
      });
      scheduler.paint();
      expect(counts()).toEqual(["2", "1"]);
      expect(notices).toEqual([]);
      host.submit({
        instance: 999,
        subId: 1,
        bindingIndex: 0,
        eventType: "click",
        handles: {},
      });
      expect(notices.length).toBeGreaterThan(0);
      root.elements("button")[0]!.dispatch(new Event("click"));
      expect(transport.events()).toHaveLength(2);
      expect(counts()).toEqual(["3", "2"]);
      const event = transport.events()[1]!;
      expect(event.dependencies).toEqual([]);
      transport.receive(
        frame(11n, [{
          clientEventId: event.clientEventId,
          kind: "refused",
          generation: 1n,
          reason: { class: "session", case: "ended" },
        }]),
      );
      scheduler.paint();
      expect(notices.at(-1)).toEqual({
        kind: "Refused",
        event: event.clientEventId,
        reason: { class: "session", case: "ended" },
      });
      expect(counts()).toEqual(["2", "1"]);
      expect(errors).toEqual([]);
      await host.close();
    });
  });

  describe("WASM adapter", () => {
    it("packs host time and scope into single requests and copies replies from grown memory", async () => {
      const memory = new WebAssembly.Memory({ initial: 1 });
      const requests: Bytes[] = [];
      const releases: number[] = [];
      const output = success();
      const exchange = (address: number, length: number) => {
        requests.push(new Uint8Array(memory.buffer, address, length).slice());
        const reply = memory.buffer.byteLength;
        memory.grow(1);
        new Uint8Array(memory.buffer, reply, output.length).set(output);
        return (BigInt(reply) << 32n) | BigInt(output.length);
      };
      const core = bindWasmCore({
        memory,
        alloc: () => 32,
        dealloc: (address: number) => {
          releases.push(address);
          new Uint8Array(memory.buffer, address, output.length).fill(0);
        },
        deliver: exchange,
        submit: exchange,
        tick: exchange,
        unsubscribe: exchange,
        guest_can_write: exchange,
      });
      const gesture = new FrameWriter();
      gesture.text("\ud800");
      const bytes = gesture.finish();
      expect(await core.deliver(bytes)).toEqual(output);
      expect(await core.submit(bytes, 27.5)).toEqual(output);
      expect(await core.tick(31, 2)).toEqual(output);
      expect(await core.unsubscribe({ kind: "session", sessionId: "00dc" }))
        .toEqual(output);
      expect(requests[0]).toEqual(bytes);
      const submit = new FrameReader(requests[1]!);
      expect(submit.f64()).toBe(27.5);
      expect(submit.text()).toBe("\ud800");
      submit.end();
      const tick = new FrameReader(requests[2]!);
      expect(tick.f64()).toBe(31);
      expect(tick.u32()).toBe(2);
      tick.end();
      const unsubscribe = new FrameReader(requests[3]!);
      expect(unsubscribe.u8()).toBe(1);
      expect(unsubscribe.identifier()).toBe("00dc");
      unsubscribe.end();
      expect(releases).toEqual([65_536, 131_072, 196_608, 262_144]);
    });
  });
});

for (const failure of ["closed worker", "unanswered preview"] as const) {
  it(
    "closes without sending a reviewed gesture on failure of the worker (" +
      failure + ")",
    async () => {
      const url = new URL("data:text/javascript,self.onmessage=()=>{}");
      const worker = openWorkerCore(url, url);
      const opened = Promise.withResolvers<void>();
      const confirmation = Promise.withResolvers<
        { payload: string; key: Bytes; signature: Bytes }
      >();
      const released = Promise.withResolvers<void>();
      const f = fixture(undefined, {
        prepare: failure === "closed worker" ? true : "stall",
        commit: worker.core.submit,
        confirmReview: () => {
          opened.resolve();
          return confirmation.promise;
        },
        releaseCore: () => {
          worker.close();
          released.resolve();
        },
      });
      try {
        f.show();
        f.root.elements("button")[0]!.dispatch(new Event("focusin"));
        f.transport.listener!.receive(encodeSpaceMessage({
          kind: "nonce",
          requestId: 2,
          seq: 2n,
          nonce: oldHash,
          expiresAtMs: 60000n,
        }));
        f.submit({ event: event("approved"), changes: [] });
        await opened.promise;
        expect(f.submissions).toEqual(["prepare"]);
        if (failure === "closed worker") {
          worker.close();
          confirmation.resolve({
            payload: "approval",
            key: new Uint8Array(1952),
            signature: new Uint8Array(3309),
          });
        } else {
          confirmation.reject(new Error("Canceled"));
          f.transport.receive(frame(3n));
          f.scheduler.advance(5000);
        }
        await released.promise;
        expect(f.submissions).toEqual(
          failure === "closed worker" ? ["prepare", "commit"] : ["prepare"],
        );
        expect(f.errors).toHaveLength(1);
        expect(f.errors[0]).toEqual(
          new Error(
            failure === "closed worker"
              ? "Browser core worker shut down"
              : "Browser core preview timed out",
          ),
        );
        expect(f.transport.events()).toEqual([]);
        expect(f.transport.closed).toBe(true);
        expect(f.scheduler.timers.size).toBe(0);
      } finally {
        await f.host.close();
      }
    },
  );
}

for (
  const action of [
    "confirm",
    "cancel",
    "advance",
    "new baseline",
    "new baseline after focus",
    "reconnect",
    "leave",
    "leave and cancel",
    "expire",
    "preview error",
    "refuse",
  ] as const
) {
  it("handles a prepared review on " + action, async () => {
    const signed = {
      payload: "approval",
      key: new Uint8Array(1952).fill(41),
      signature: new Uint8Array(3309).fill(42),
    };
    const confirmation = Promise.withResolvers<typeof signed>();
    const opened = Promise.withResolvers<void>();
    const f = fixture(undefined, {
      prepare: action === "preview error" ? "error" : true,
      confirmReview: () => {
        opened.resolve();
        return confirmation.promise;
      },
    });
    f.show();
    let restored = 0;
    const returned = Promise.withResolvers<void>();
    f.root.elements("button")[0]!.dispatch(new Event("focusin"));
    f.transport.listener!.receive(encodeSpaceMessage({
      kind: "nonce",
      requestId: 2,
      seq: 2n,
      nonce: oldHash,
      expiresAtMs: 60000n,
    }));
    if (action === "new baseline after focus") {
      f.rebase(3n);
      f.scheduler.paint();
    }
    f.submit(
      action === "refuse"
        ? { changes: [refusedGesture({ class: "evidence" })] }
        : { event: event("approved"), changes: [] },
      1,
      () => {
        restored++;
        returned.resolve();
      },
    );
    await opened.promise;
    const pending = () =>
      f.host.accessForTestingOnly.pendingEventSpace(id("approved"));
    expect(f.submissions).toEqual(["prepare"]);
    expect(pending()).toBeUndefined();
    expect(f.transport.events()).toEqual([]);
    if (action === "advance") {
      f.transport.receive(
        frame(3n, [], [{
          subId: 1,
          positions: { space: 11n, user: 1n },
          delta: empty,
        }]),
      );
    }
    if (action === "new baseline") {
      f.rebase(3n);
      f.scheduler.paint();
    }
    if (action === "reconnect") {
      f.transport.setConnected(false);
      f.transport.setConnected(true);
    }
    const left = action.startsWith("leave");
    if (left) f.host.unmount(1);
    if (action === "expire") f.scheduler.time += 1000;
    if (action.endsWith("cancel")) confirmation.reject(new Error("Canceled"));
    else confirmation.resolve(signed);
    await Promise.resolve();
    const fast = ["confirm", "new baseline after focus"].includes(action);
    const canceled = left || ["cancel", "reconnect"].includes(action);
    expect(f.submissions).toEqual(
      canceled ? ["prepare"] : ["prepare", "commit"],
    );
    expect(f.transport.events()).toHaveLength(fast ? 1 : 0);
    expect(pending()).toBe(fast ? id("space") : undefined);
    f.committedReply.resolve();
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    const sent = !canceled && action !== "refuse";
    expect(f.transport.events()).toHaveLength(sent ? 1 : 0);
    // A view that has ended has no field for the text.
    const kept = !sent && !left;
    if (kept) await returned.promise;
    expect(restored).toBe(kept ? 1 : 0);
    if (action === "reconnect") {
      expect(f.notices).toEqual([{
        kind: "Refused",
        event: undefined,
        reason: changedReview,
      }]);
    }
    if (action === "cancel") {
      expect(f.notices).toEqual([{
        kind: "Refused",
        event: undefined,
        reason: { class: "evidence" },
      }]);
    }
    if (left) expect(f.notices).toEqual([]);
    // The server checks a confirmation whose evidence is older than the page.
    if (sent) {
      expect(f.overtaken.at(-1)).toBe(0);
      expect(f.transport.events()[0]?.evidence).toEqual(
        encodeSignedGestureEvidence(signed),
      );
    }
    expect(f.errors).toEqual([]);
    await f.host.close();
  });
}

it("T-CLIENT-24 asks on focus and sends one confirmed event with the displayed title", async () => {
  const signed = {
    payload: "approval",
    key: new Uint8Array(1952).fill(41),
    signature: new Uint8Array(3309).fill(42),
  };
  const confirmation = Promise.withResolvers<typeof signed>();
  const confirmReview = spy(() => confirmation.promise);
  const f = fixture(undefined, { confirmReview });
  f.show();
  const button = f.root.elements("button")[0]!;
  button.dispatch(new Event("focusin"));
  button.dispatch(new Event("focusin"));
  expect(f.transport.reviews).toEqual([{
    kind: "review",
    space: oldHash,
    instance: newHash,
    verbId: 1,
    requestId: 2,
    action: {
      templateHash: newHash,
      actionNode: 3,
      owningRow: newHash,
      positions: { space: 10n, user: 1n },
    },
  }]);
  expect(f.transport.events()).toHaveLength(0);
  f.transport.listener!.receive(
    encodeSpaceMessage({
      kind: "nonce",
      requestId: 2,
      seq: 2n,
      nonce: oldHash,
      expiresAtMs: 60000n,
    }),
  );
  f.submit({ event: event("approved"), changes: [] });
  f.scheduler.advance(150);
  expect(button.getAttribute("aria-busy")).toBe(null);
  confirmation.resolve(signed);
  await new Promise<void>((resolve) => queueMicrotask(resolve));
  f.scheduler.advance(150);
  expect(button.getAttribute("aria-busy")).toBe("true");
  expect(f.errors).toEqual([]);
  expect(confirmReview.calls.map((call) => call.args)).toEqual([[
    expect.objectContaining({
      nonce: oldHash,
      disclosed_bindings: { "0": "confirmed" },
      template_hash: newHash,
    }),
  ]]);
  expect(f.transport.events()).toEqual([{
    ...event("approved"),
    evidence: encodeSignedGestureEvidence(signed),
  }]);
  f.transport.receive(
    frame(3n, [{
      kind: "refused",
      generation: 1n,
      clientEventId: id("approved"),
      reason: { class: "evidence" },
    }]),
  );
  expect(button.getAttribute("aria-busy")).toBe(null);
  f.scheduler.paint();
  expect(f.transport.subscriptions()).toHaveLength(2);
  f.stage([setHole(1, 0, "new title")]);
  f.transport.receive(first(f.transport.subscriptions()[1]!, 4n));
  f.scheduler.paint();
  expect(f.text()).toBe("new title");
  await f.host.close();
});
