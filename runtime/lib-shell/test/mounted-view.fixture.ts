/** A server and a worker that stand in for those of a page with one button. */

import {
  type Bytes,
  decodeClientMessage,
  decodeControl,
  decodeDescription,
  decodeResolution,
  encodeControl,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  type EndSession,
  type EventOutcome,
  FrameWriter,
  joseToBeSigned,
  jws,
} from "@commonfabric/client/protocol";
import type { WorkerCore } from "@commonfabric/client/worker";

import {
  descriptionStatement,
  SigningKey,
  welcomeStatement,
} from "../../client/src/identity/mod.ts";
import { decodeSigned } from "../../client/src/trusted/interaction.ts";
import { testDom } from "../../client/test/dom.ts";
import { spaceDigest } from "../src/row/device-identity.ts";
import { unsavedTexts } from "../src/row/unsaved-texts.ts";
import { boundWelcomeBytes, recordStore } from "./device.fixture.ts";

const instance = "33".repeat(32);
const plan = "44".repeat(32);
const none = new Uint8Array();

/** What the server says about an event. */
type Answer = EventOutcome extends infer O
  ? O extends unknown ? Omit<O, "clientEventId"> : never
  : never;

/** Lets the work that is ready run, up to the next timers. */
export async function turns() {
  for (let i = 0; i < 10; i++) await new Promise((next) => setTimeout(next));
}

/** Installs `values` as globals until the returned object is disposed. */
function globals(values: Record<string, unknown>): Disposable {
  const originals = Object.keys(values).map((name) =>
    [name, Object.getOwnPropertyDescriptor(globalThis, name)] as const
  );
  for (const [name, value] of Object.entries(values)) {
    Object.defineProperty(globalThis, name, {
      configurable: true,
      writable: true,
      value,
    });
  }
  return {
    [Symbol.dispose]() {
      for (const [name, original] of originals) {
        if (original) Object.defineProperty(globalThis, name, original);
        else Reflect.deleteProperty(globalThis, name);
      }
    },
  };
}

/** Writes a successful reply of the browser core. */
function reply(write: (w: FrameWriter) => void) {
  const w = new FrameWriter();
  w.u8(0);
  write(w);
  return w.finish();
}

/** Writes a drawing without templates or changes. */
function nothing(w: FrameWriter) {
  w.u32(0);
  w.u32(0);
}

/** Writes the template of a button and its place in the view `subId`. */
function button(w: FrameWriter, subId: number) {
  const key = () => {
    w.bytes(Uint8Array.fromHex(plan));
    w.u32(1);
  };
  w.u32(1);
  key();
  w.u32(0);
  // An element without attributes or children, whose click calls handler 3.
  w.u8(0);
  w.text("button");
  w.u32(0);
  w.u32(1);
  w.text("click");
  w.u8(0);
  w.u32(3);
  for (const _ of ["row type", "arguments", "lookups", "reads"]) w.u32(0);
  w.u8(0);
  w.u32(0);
  for (const _ of ["holes", "constants", "cases"]) w.u32(0);
  // One mount at the root of the view.
  w.u32(1);
  w.u8(0);
  w.u32(1);
  key();
  w.u8(0);
  w.u32(subId);
}

/**
 * Stands in for the page's worker. It draws one button, and turns a press into
 * an event at once, or after `release()` if the test called `hold()`.
 */
class Worker {
  #ordinal = 0n;
  #subId?: number;
  #drawn = false;
  #events = 0;
  #held?: PromiseWithResolvers<void>;
  readonly #space: string;

  /** Resolves when the worker has a press that it holds. */
  readonly busy = Promise.withResolvers<void>();

  constructor(space: string) {
    this.#space = space;
  }

  /** Keeps the presses from now on until `release()`. */
  hold() {
    this.#held = Promise.withResolvers();
  }

  /** Turns the presses that the worker has into events. */
  release() {
    this.#held?.resolve();
  }

  /** Fails as a worker does that the browser ends. */
  fail(error: Error) {
    this.#held?.reject(error);
  }

  /** Starts the worker of a page that has drawn nothing. */
  start(): WorkerCore {
    this.#ordinal = 0n;
    this.#drawn = false;
    const closed = Promise.withResolvers<never>();
    closed.promise.catch(() => {});
    return {
      transferred: 0,
      failed: false,
      close: () => closed.reject(new Error("Browser core worker shut down")),
      core: {
        deliver: (bytes) =>
          Promise.resolve(reply((w) => {
            // A new session asks what the views held for the tab: nothing.
            if (bytes[5] === 0x47) return;
            w.u64(++this.#ordinal);
            w.u32(0);
          })),
        tick: () =>
          Promise.resolve(reply((w) => {
            if (this.#drawn || this.#subId === undefined) return nothing(w);
            this.#drawn = true;
            button(w, this.#subId);
          })),
        unsubscribe: () => Promise.resolve(reply(() => {})),
        submit: async (_bytes, nowMs, _mode, dispatched) => {
          dispatched?.();
          if (this.#held) {
            this.busy.resolve();
            await Promise.race([this.#held.promise, closed.promise]);
          }
          return reply((w) => {
            nothing(w);
            w.bool(true);
            w.u32(this.#subId!);
            w.blob(encodeMessage({
              kind: "event",
              clientEventId: (++this.#events).toString(16).padStart(32, "0"),
              space: this.#space,
              instance,
              planHash: plan,
              handler: 3,
              createdAtMs: nowMs,
              dependencies: [],
              arguments: none,
              sessionValues: none,
            }));
            w.u32(0);
            w.bool(false);
          });
        },
      },
    };
  }

  /** Learns which view the server has answered. */
  view(subId: number) {
    this.#subId = subId;
  }
}

/** Runs the `onmessage` handler in its turn among the listeners. */
class Peer extends EventTarget {
  #handler?: (event: Event) => void;

  set onmessage(handler: (event: Event) => void) {
    if (!this.#handler) {
      this.addEventListener("message", (event) => this.#handler?.(event));
    }
    this.#handler = handler;
  }
}

/** Returns a click as the browser marks one that a person made. */
function trustedClick(): Event {
  const event = new Event("click", { bubbles: true });
  return new Proxy(event, {
    get(source, name) {
      if (name === "isTrusted") return true;
      const value = Reflect.get(source, name, source);
      return typeof value === "function" ? value.bind(source) : value;
    },
  });
}

/**
 * Serves a page with one button to any number of sessions of the device of
 * `person`, and holds the document in which the page is drawn.
 */
export class ServedPage implements Disposable {
  readonly #key = new SigningKey();
  readonly #person: SigningKey;
  readonly #globals: Disposable;
  readonly #dom = testDom();
  #seq = 0n;
  #deliver = (_bytes: Bytes) => {};

  readonly worker: Worker;

  /** The identifiers of the events that the server has received. */
  readonly events: string[] = [];

  /** Whether the server confirms each event. Otherwise it does not answer. */
  confirms = false;

  /** Resolves when the server receives an event. */
  received = Promise.withResolvers<void>();

  /** Resolves when a page asks for the outcome of an earlier event. */
  readonly asked = Promise.withResolvers<void>();

  constructor(person: SigningKey) {
    this.#person = person;
    this.worker = new Worker(spaceDigest(person.did));
    const { document, root } = this.#dom;
    const defined = new Map<string, unknown>();
    this.#globals = globals({
      document: Object.assign(document, {
        body: root,
        head: document.createElement("head"),
        documentElement: root,
        defaultView: globalThis,
        getElementById: () => null,
        querySelector: () => null,
        addEventListener() {},
        removeEventListener() {},
      }),
      indexedDB: recordStore(new Map()),
      location: new URL("https://server.invalid/"),
      HTMLElement: root.constructor,
      ResizeObserver: class {
        observe() {}
        disconnect() {}
      },
      KeyboardEvent: class extends Event {},
      MouseEvent: class extends Event {},
      PointerEvent: class extends Event {},
      MutationObserver: class {
        observe() {}
        disconnect() {}
      },
      customElements: {
        get: (name: string) => defined.get(name),
        define: (name: string, element: unknown) => defined.set(name, element),
      },
      // A press that waits long enough gets a sign, which asks for this.
      matchMedia: () => Object.assign(new EventTarget(), { matches: false }),
      requestAnimationFrame: (callback: () => void) => setTimeout(callback),
      cancelAnimationFrame: clearTimeout,
    });
  }

  /** The element in which a page is mounted. */
  get root() {
    return this.#dom.root as unknown as HTMLElement;
  }

  /** The server's DID. */
  get identity() {
    return this.#key.did;
  }

  /** The address of the page. */
  get address() {
    return "cf://server.invalid/" + this.#person.did;
  }

  /** The page's assets, whose worker is the stand-in. */
  get assets() {
    return {
      worker: "/worker.js",
      wasm: "/core.wasm",
      startedWorker: () => this.worker.start(),
    };
  }

  /** The deployment that a page connects to. */
  get deployment() {
    return {
      base: new URL("https://server.invalid/"),
      identity: this.#key.did,
      channels: {
        inUse: false,
        open: () =>
          Promise.resolve({ socket: this.#open() as unknown as WebSocket }),
        refresh: () => Promise.resolve(),
        disconnect: () => {},
        close: () => {},
      },
    };
  }

  /** A `WebSocket` that connects to the server. */
  get WebSocket() {
    const open = () => this.#open();
    return class {
      static readonly CONNECTING = 0;
      static readonly OPEN = 1;
      static readonly CLOSING = 2;
      static readonly CLOSED = 3;

      constructor() {
        return open();
      }
    };
  }

  /** The description that the server signs for a page of its own. */
  get description() {
    const description = {
      identity: this.#key.did,
      requires: ["base"],
      validFor: 60_000,
      socket: "/socket",
    };
    const signature = this.#key.sign(
      joseToBeSigned(descriptionStatement("server.invalid", description)),
    );
    return {
      body: JSON.stringify({
        ...description,
        ...jws(signature, this.#key.publicKey),
      }),
      origin: "https://server.invalid",
      date: Date.now(),
      received: performance.now(),
    };
  }

  /** The text of the page. */
  get text() {
    return this.#dom.root.textContent;
  }

  /** The pattern's button, without those of the page around it. */
  get #button() {
    return this.#dom.root.querySelector("cf-theme")?.querySelector("button");
  }

  /** Presses the button as a person does. */
  press() {
    const button = this.#button;
    if (!button) throw new Error("The page has no button");
    button.dispatch(trustedClick());
  }

  /** Whether the button is in the page. */
  get drawn() {
    return !!this.#button;
  }

  /**
   * Leaves `text` in the storage of the tab, as an earlier page does whose
   * editor had not sent it. The next page that opens sends it.
   */
  keepText(text: string) {
    const space = spaceDigest(this.#person.did);
    const texts = unsavedTexts(this.#key.did, this.#person.did)!;
    texts.keep("earlier", {
      typed: {
        version: 1n,
        length: 0,
        waiting: [{ from: 0, to: 0, insert: text }],
        next: "ee".repeat(16),
      },
      place: {
        space,
        instance,
        path: [],
        planHash: plan,
        view: 0,
        template: 1,
      },
      hole: 0,
      generation: 1n,
      typedAtMs: Date.now(),
    });
    texts.release("earlier");
  }

  /** Confirms the last event. */
  confirm() {
    this.#answer({
      kind: "committed",
      generation: 1n,
      positions: { space: 1n, user: 0n },
      result: { kind: "value", value: { kind: "text", value: "" } },
      minted: [],
    });
  }

  /** Refuses the last event. */
  refuse() {
    this.#answer({
      kind: "refused",
      reason: { class: "policy" },
      generation: 1n,
    });
  }

  /** Ends the current session. */
  end(message: EndSession) {
    this.#deliver(encodeControl(message));
  }

  [Symbol.dispose]() {
    this.#globals[Symbol.dispose]();
  }

  #open() {
    this.#seq = 0n;
    const nonce = new Uint8Array(16);
    const key = this.#key;
    const now = BigInt(Date.now());
    const socket = Object.assign(new Peer(), {
      readyState: Number(WebSocket.OPEN),
      binaryType: "arraybuffer",
      url: "wss://server.invalid/socket",
      close() {
        if (socket.readyState === WebSocket.CLOSED) return;
        socket.readyState = WebSocket.CLOSED;
        socket.dispatchEvent(new CloseEvent("close"));
      },
      send: (sent: Bytes) => this.#receive(sent, nonce),
    });
    this.#deliver = (bytes) =>
      void socket.dispatchEvent(
        new MessageEvent("message", { data: bytes.slice().buffer }),
      );
    setTimeout(() =>
      this.#deliver(encodeControl({
        kind: "challenge",
        identity: key.did,
        nonce,
        time: now,
        offers: ["base", "d52-compact", "editor-occurrence"],
        requires: [],
      }))
    );
    return socket;
  }

  /** Answers the last event. */
  #answer(answer: Answer) {
    this.#deliver(encodeMessage({
      kind: "frame",
      seq: ++this.#seq,
      plans: none,
      identifiers: none,
      labels: none,
      deltas: [],
      outcomes: [{ ...answer, clientEventId: this.events.at(-1)! }],
    }));
  }

  #receive(sent: Bytes, nonce: Bytes) {
    const { did } = this.#person;
    const space = spaceDigest(did);
    const kind = sent[5];
    if (kind >= 13 && kind <= 19) {
      const open = decodeControl(sent);
      if (open.kind !== "open") return;
      this.#deliver(boundWelcomeBytes(
        {
          kind: "welcome",
          offers: ["base", "d52-compact", "editor-occurrence"],
          principal: did,
          expires: BigInt(Date.now() + 600_000),
          renewalNonce: nonce,
          retryWindowMs: 1n,
          limits: { message: 65536, window: 65536, eventsPerSecond: 100 },
          token: new Uint8Array(32),
          serverKey: this.#key.publicKey,
          serverSignature: this.#key.signCoseSign1(
            welcomeStatement(open.clientNonce, did),
          ),
        },
        this.#key.did,
        nonce,
        open,
      ));
    } else if (kind === 20) {
      const request = decodeResolution(sent);
      if (request.kind !== "resolve") throw new Error("Expected a resolution");
      this.#deliver(encodeResolution({
        kind: "resolved",
        seq: ++this.#seq,
        requestId: request.requestId,
        spaceKey: this.#person.publicKey,
        result: {
          kind: "found",
          target: { kind: "instance", lineage: "11".repeat(32), plan },
          space,
          entity: instance,
          canonical: request.address,
        },
      }));
    } else if (kind === 22) {
      this.#deliver(encodeDescription({
        kind: "described",
        seq: ++this.#seq,
        requestId: decodeDescription(sent).requestId,
        lineage: "11".repeat(32),
        planHash: plan,
        exports: [{
          kind: "view",
          id: 0,
          name: "[UI]",
          parameters: [],
          effects: [],
          requirements: [],
          work: {
            rowsReturned: true,
            changesSinceRead: true,
            relationsScanned: [],
            referenceHops: 0,
            otherSpaces: 0,
            firstResultRoundTrips: 1,
          },
          rows: { kind: "record", fields: [] },
        }],
      }));
    } else if (kind === 24) {
      this.asked.resolve();
    } else if (kind === 41) {
      const event = decodeSigned(sent);
      if (event.kind !== "event") throw new Error("Expected an event");
      const clientEventId = event.clientEventId.toHex();
      this.events.push(clientEventId);
      this.received.resolve();
      if (this.confirms) this.confirm();
    } else {
      const request = decodeClientMessage(sent);
      if (request.kind !== "subscribe") return;
      this.worker.view(request.subId);
      const names = new FrameWriter("payload");
      names.identifier("55".repeat(16));
      names.text(did);
      names.identifier(space);
      names.identifier(instance);
      names.bytes(Uint8Array.fromHex(plan));
      this.#deliver(encodeMessage({
        kind: "first",
        seq: ++this.#seq,
        subId: request.subId,
        requestId: request.requestId,
        positions: { generation: 1n, space: 1n, user: 0n },
        plans: none,
        identifiers: names.finish(),
        rows: none,
        supportRows: none,
        labels: none,
      }));
    }
  }
}
