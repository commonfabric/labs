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
    if (message.kind === "subscribe") {
      const first: FirstMessage = {
        kind: "first",
        seq: 1n,
        subId: message.subId,
        requestId: message.requestId,
        positions: { space: 1n, user: 1n },
        rows: empty,
        supportRows: empty,
        plans: empty,
        identifiers: empty,
        labels: empty,
        changes: payload({ templates, changes: screen(1, "Drawn") }),
      };
      queueMicrotask(() => listener.receive(encodeMessage(first)));
    }
    return true;
  },
  close() {},
};

const host = new RowClientHost({
  document,
  root: document.querySelector("main")!,
  transport,
  sessionId: "a4".repeat(32),
  core: {
    deliver: () => reply(),
    submit: () => reply(),
    tick: () => reply(staged),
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
    staged = { templates, changes };
  }
  paint!();
}

/** Whether the page waits for the core's first frame. */
export const waits = () => paint !== undefined;
