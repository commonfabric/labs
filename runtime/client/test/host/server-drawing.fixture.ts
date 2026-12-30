/** A page with one text editor, on which a test plays the server and the core. */

import {
  type Change,
  componentBindings,
  decodeClientMessage,
  editorOccurrence,
  encodeMessage,
  type FirstMessage,
  FrameReader,
  FrameWriter,
  type HostCoreCodec,
  type InstanceRef,
  type RenderBatch,
  RowClientHost,
  type RowTransport,
  type RowTransportListener,
} from "../../src/mod.ts";
import { didFromDigest } from "@commonfabric/identity/peer";
import { formatAddress } from "../../src/address/mod.ts";
import { key, setHole, template } from "../fixtures.ts";

const empty = new Uint8Array();
const space = "a1".repeat(32);
const instance = "a2".repeat(32);
const planHash = "a3".repeat(32);
const editorKey = key(1, planHash);

/** Shows the editor with `text` in a template with the given number. */
function screen(mounted: number, text: string): Change[] {
  return [
    {
      kind: "Mount",
      instance: mounted,
      templateKey: editorKey,
      parent: { kind: "root", subId: 1 },
    },
    setHole(mounted, 0, text),
  ];
}

const templates = [{
  key: editorKey,
  definition: template({
    kind: "Component",
    component: "cf-code-editor",
    children: [],
    events: new Map(),
    properties: new Map([["value", { kind: "Hole", hole: 0 }]]),
  }, [{ kind: "ComponentProperty", property: "value" }]),
  constants: new Map(),
}];

/** The page can also show a part before the first paint. */
const overBudget = location.pathname === "/limit";
const limited = location.pathname === "/retry";
let refused: number | undefined;
export let reopened = false;
const queued = location.pathname === "/queued";
const margin = location.pathname === "/margin" || queued;
/** The worker starts checking the page before its parts mount. */
export let dispatchedBeforeMount = false;
/** The number of parts that requested their first view. */
export let opened = 0;
/** How many part replies the worker has received. */
export let receivedParts = 0;
/** How many it had received at the first paint. */
export let firstPaintAfter: number | undefined;
const starting = margin || location.pathname === "/starting"
  ? Promise.withResolvers<Uint8Array<ArrayBuffer>>()
  : undefined;
const withPart = location.pathname === "/part" || overBudget || limited ||
  !!starting;
const member = new TextEncoder().encode(
  "\x01" + formatAddress({
    authority: { host: "shop.example", port: null },
    space: didFromDigest(Uint8Array.fromHex(space)),
    entity: { kind: "row", id: new Uint8Array(32).fill(5) },
    tokens: [],
  }),
);
const members = margin ? [0, 1] : [0];
const board = {
  key: key(2, planHash),
  definition: template({
    kind: "Fragment",
    children: members.map((member) => ({
      kind: "MemberView" as const,
      member,
      interface: 0,
      view: 0,
    })),
  }, members.map(() => ({ kind: "ComponentProperty", property: "member" }))),
  constants: new Map(),
};

/** Subscription numbers released when the core replaces the drawing. */
export const retired: number[] = [];
let part: number | undefined;

/** The templates whose address the page has asked for, by request. */
export const located: (readonly InstanceRef[])[] = [];

/** The requests of editors that the page has sent. */
export const requests: string[] = [];

/** Everything that the host has reported. */
export const reports: unknown[] = [];

const batches: RenderBatch[] = [];
let listener: RowTransportListener;
let staged: RenderBatch = { changes: [] };
let paint: (() => void) | undefined;

function payload(batch: RenderBatch) {
  const writer = new FrameWriter("payload");
  writer.u32(batches.push(batch) - 1);
  return writer.finish();
}

function reply(batch: RenderBatch = { changes: [] }) {
  const writer = new FrameWriter();
  writer.u8(0);
  writer.u32(batches.push(batch) - 1);
  return writer.finish();
}

const decode = (bytes: Uint8Array<ArrayBuffer>) =>
  batches[new FrameReader(bytes, "payload").u32()]!;

const codec: HostCoreCodec = {
  encodeGesture: () => empty,
  encodeLocate(painted) {
    located.push(painted);
    return empty;
  },
  decodeLocate: () =>
    located.at(-1)!.map(() => ({
      subId: 1,
      space,
      instance,
      path: [],
      planHash,
      view: 1,
      template: 1,
    })),
  decodeSubmit: () => {
    throw new Error("Unexpected gesture");
  },
  decodeChanges: decode,
  encodeDelivery: (bytes) => bytes,
  decodeDelivery: () => [planHash],
};

const transport: RowTransport = {
  welcome: {
    kind: "welcome",
    offers: [editorOccurrence],
    principal: "viewer",
    expires: 1000n,
    renewalNonce: empty,
    retryWindowMs: 100n,
    limits: { message: 100000, window: 100, eventsPerSecond: 10 },
    token: empty,
    serverSignature: empty,
  },
  listen(value) {
    listener = value;
    value.connected(true);
    return () => {};
  },
  send(bytes) {
    const message = decodeClientMessage(bytes);
    if (message.kind === "editor") requests.push(message.action);
    if (message.kind === "unsubscribe") retired.push(message.subId);
    if (message.kind === "window") {
      queueMicrotask(() =>
        listener.receive(encodeMessage({
          kind: "refusal",
          subId: message.subId,
          requestId: message.requestId,
          seq: 3n,
          reason: "refused",
        }))
      );
    }
    if (message.kind === "subscribe") {
      if (message.page) {
        opened++;
        if (margin && !queued && opened === 2) return true;
        part = message.subId;
      }
      if (limited && message.page && refused === undefined) {
        refused = message.requestId;
        queueMicrotask(() =>
          listener.receive(encodeMessage({
            kind: "refusal",
            subId: message.subId,
            requestId: message.requestId,
            seq: 2n,
            reason: "refused",
            code: "budget",
            bound: { limit: "fuel", value: 16_777_216n },
          }))
        );
        return true;
      }
      const first: FirstMessage = {
        kind: "first",
        seq: limited && message.page
          ? 4n
          : message.page
          ? BigInt(opened + 1)
          : 1n,
        subId: message.subId,
        requestId: message.requestId,
        positions: { space: 1n, user: 1n },
        rows: empty,
        supportRows: empty,
        plans: empty,
        identifiers: empty,
        labels: empty,
        changes: message.page ? undefined : withPart
          ? payload({
            templates: [board],
            changes: [
              {
                kind: "Mount",
                instance: 1,
                templateKey: board.key,
                parent: { kind: "root", subId: 1 },
              },
              ...members.map((hole) => setHole(1, hole, member)),
            ],
          })
          : payload({ templates, changes: screen(1, "Drawn") }),
      };
      queueMicrotask(() => {
        listener.receive(encodeMessage(first));
        if (limited && message.page) reopened = true;
      });
    }
    return true;
  },
  close() {},
};

const root = document.querySelector("main")!;
if (root.hasAttribute("data-shadow")) {
  const outer = document.createElement("div");
  const inner = document.createElement("div");
  root.replaceWith(outer);
  outer.attachShadow({ mode: "open" }).append(inner);
  inner.attachShadow({ mode: "open" }).append(root);
}
const host = new RowClientHost({
  document,
  root,
  transport,
  sessionId: "a4".repeat(32),
  core: {
    deliver() {
      if (starting && !part) {
        dispatchedBeforeMount = !root.querySelector("cf-part");
        return starting.promise;
      }
      if (part) {
        receivedParts++;
        // The frame comes while the worker is busy with the visible part.
        // The second reply has already joined the queue.
        if (queued && receivedParts === 1) paint!();
      }
      if (!part || !overBudget) return reply();
      const writer = new FrameWriter();
      writer.u8(1);
      writer.blob(new TextEncoder().encode("limit_exceeded"));
      writer.blob(new TextEncoder().encode("plan-bytes 33554432"));
      return writer.finish();
    },
    submit: () => reply(),
    deliverAndTick: margin
      ? () => Promise.resolve([reply(), reply(staged)])
      : undefined,
    tick() {
      firstPaintAfter ??= receivedParts;
      return reply(staged);
    },
    unsubscribe: () => reply(),
  },
  codec,
  entryCounter: { count() {} },
  renderer: { components: componentBindings },
  scheduler: {
    requestFrame(callback) {
      paint = callback;
      return () => paint = undefined;
    },
    delay(callback, delayMs) {
      const timer = setTimeout(callback, delayMs);
      return () => clearTimeout(timer);
    },
  },
  onSubscriptionRefused: () => reports.push("page refusal"),
  onError: (error) => reports.push(String(error)),
  onRenderIssues: (issues) => reports.push(issues),
  onUnsavedText: (notice) => reports.push(notice.textContent),
});
host.subscribe({
  subId: 1,
  space,
  instance,
  view: 1,
  window: { cursor: empty, count: 50 },
  parameters: empty,
  includeChanges: true,
});

/**
 * Lets the core render its first frame. It confirms the server's drawing, or
 * replaces it with a screen that shows `text`.
 */
export function render(text?: string) {
  if (text !== undefined) {
    // The core names the instance 0 to replace the page.
    const changes: Change[] = [
      { kind: "Unmount", instance: 0 },
      ...screen(1, text),
    ];
    if (part !== undefined) {
      // The same paint includes the first drawing of the part being removed.
      changes.push({
        kind: "Mount",
        instance: 2,
        templateKey: editorKey,
        parent: { kind: "root", subId: part },
      }, setHole(2, 0, "Removed"));
    }
    staged = { templates, changes };
  }
  paint!();
}

/** The refused part can now open on the same subscription. */
export function retryPart() {
  listener.receive(encodeMessage({
    kind: "refusal",
    subId: part!,
    requestId: refused!,
    seq: 3n,
    reason: "busy",
    retryAfterMs: 1,
  }));
}

/** Draws the part and optionally asks for a different window of it. */
export function drawPart(change: boolean) {
  staged = {
    templates,
    changes: [{
      kind: "Mount",
      instance: 2,
      templateKey: editorKey,
      parent: { kind: "root", subId: part! },
    }, setHole(2, 0, "Current")],
  };
  paint!();
  if (change) host.window(part!, { cursor: empty, count: 5 });
}

/** Returns whether the part was requested while the worker was starting. */
export function startWorker() {
  starting!.resolve(reply());
  return part !== undefined;
}

/** Whether the page waits for the core's first frame. */
export const waits = () =>
  paint !== undefined && (!withPart || part !== undefined);
