/** Applies one native reader's released changes to one embedded web view. */

import "./encoding.ts";
import { componentBindings } from "../../../runtime/client/src/bindings/mod.ts";
import { registerComponents } from "../../../runtime/client/src/boot/components.ts";
import { readCoreReply } from "../../../runtime/client/src/protocol/binary.ts";
import {
  Renderer,
  type RenderEvent,
} from "../../../runtime/client/src/render/mod.ts";
import { browserCoreCodec } from "../../../runtime/core/abi/browser-codec.ts";

import { type GuestOptions, type Result, services } from "./services.ts";

type Post = (message: string) => void;
type Feature = "review" | "navigation" | "files";

interface Displays {
  start?: number;
  ended?: number[];
}

type Input =
  | ({ kind: "changes"; seq: number; data: string } & Displays)
  | ({ kind: "display"; seq: number } & Displays)
  | { kind: "stored"; text: string; expires: number }
  | { kind: "configure"; features: Feature[]; guests?: GuestOptions }
  | Result
  | { kind: "cancelled"; seq: number; id: number }
  | { kind: "notice"; text: string | null }
  | { kind: "visibility"; visible: boolean }
  | { kind: "reset" }
  | { kind: "close" };

declare global {
  interface Window {
    fabricReceive?: (json: string) => void;
    webkit?: { messageHandlers?: { fabric?: { postMessage: Post } } };
  }
}

const root = document.querySelector("main")!;
// What the host says about the person's last action. It stays outside the
// element that a pattern draws.
const notice = document.createElement("aside");
notice.setAttribute("role", "status");
interface Pane {
  visible: boolean;
  next: number;
}

function connect(post: Post, pane: Pane, restart: () => void) {
  const lifetime = new AbortController();
  let last = 0;
  let pending = false;
  let closed = false;
  let configured = false;
  const hidden = () => document.hidden || !pane.visible;
  let features = new Set<Feature>();
  let review: number | undefined;
  const captures = new Map<number, RenderEvent>();
  let storedUntil: number | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function send(message: object) {
    if (!closed) post(JSON.stringify(message));
  }

  function finish(reason?: string) {
    if (closed) return;
    closed = true;
    pending = false;
    lifetime.abort();
    clearTimeout(timer);
    review = undefined;
    captures.clear();
    renderer.pendingDisplays.clear();
    service.close();
    renderer.dispose();
    root.replaceChildren();
    notice.remove();
    if (reason) post(JSON.stringify({ kind: "error", reason }));
  }

  function gesture(event: RenderEvent, target?: object) {
    if (closed || !last || hidden()) return;
    try {
      const data = browserCoreCodec.encodeGesture(event).toBase64();
      let display: number | undefined;
      if (
        !target && !pending && review === undefined && captures.size < 32 &&
        renderer.pendingDisplays.captured(event)
      ) {
        display = ++pane.next;
        captures.set(display, event);
      }
      send({ kind: "gesture", seq: last, data, display, ...target });
    } catch {
      finish("gesture");
    }
  }

  const service = services(
    (message) => send({ ...message, seq: last }),
    () => finish("guest"),
    hidden,
    () => ++pane.next,
  );
  const renderer = new Renderer(document, root, {
    components: componentBindings,
    onGuest: service.onGuest,
    get files() {
      return features.has("files") ? service.files : undefined;
    },
    get guests() {
      return service.guests;
    },
    onEvent: gesture,
    onDeferredIssue: () => finish("sink"),
    onOpenAddress(address, newTab) {
      if (features.has("navigation") && !hidden()) {
        send({ kind: "navigate", seq: last, address, newTab });
      }
    },
    onReview(target) {
      if (!features.has("review")) return;
      const seq = last;
      return (event) => {
        // The host only accepts a review for an acknowledged delivery.
        if (pending || seq !== last || hidden() || review !== undefined) return;
        review = ++pane.next;
        const { node, handler, view, windowId, owningRow } = target;
        gesture(event, {
          kind: "review",
          id: review,
          node,
          handler,
          view,
          windowId,
          owningRow,
        });
      };
    },
  });

  // There is at most one unacknowledged batch. Visibility can change between
  // applying a batch and its next paint, so preserve the credit while hidden.
  function acknowledge() {
    if (pending && !hidden()) {
      pending = false;
      send({ kind: "applied", seq: last });
    }
  }
  function checkStored() {
    if (storedUntil === undefined) return;
    clearTimeout(timer);
    const remaining = storedUntil - Date.now();
    if (remaining <= 0) root.replaceChildren();
    else timer = setTimeout(checkStored, Math.min(remaining, 1000));
  }
  function updateVisibility() {
    checkStored();
    if (hidden()) {
      review = undefined;
      captures.clear();
    }
    send({ kind: "visibility", visible: !hidden() });
    if (!hidden()) requestAnimationFrame(acknowledge);
  }
  document.addEventListener("visibilitychange", updateVisibility, {
    signal: lifetime.signal,
  });
  document.defaultView!.addEventListener("pagehide", () => finish(), {
    once: true,
    signal: lifetime.signal,
  });

  // A display number identifies a local capture. The host never sends
  // arbitrary text, control references or client event IDs.
  function updateDisplays({ start, ended }: Displays) {
    // A settled preview and the next gesture can share an output.
    if (ended?.length) {
      for (const number of ended) captures.delete(number);
      const ids = new Set(ended.map(String));
      renderer.pendingDisplays.clear((id) => ids.has(id));
    }
    if (start !== undefined) {
      const event = captures.get(start);
      captures.delete(start);
      if (event) renderer.pendingDisplays.start(event, String(start));
    }
  }

  function receive(json: string) {
    if (closed) return;
    try {
      const input: Input = JSON.parse(json);
      if (
        storedUntil !== undefined &&
        !["visibility", "close", "reset"].includes(input.kind)
      ) {
        return finish("stored");
      }
      switch (input.kind) {
        case "stored": {
          if (
            last || configured || typeof input.text !== "string" ||
            !Number.isSafeInteger(input.expires)
          ) return finish("stored");
          storedUntil = input.expires;
          if (storedUntil <= Date.now()) return;
          const badge = document.createElement("aside");
          badge.setAttribute("role", "status");
          badge.textContent = "Stored · read only";
          const body = document.createElement("div");
          body.style.whiteSpace = "pre-wrap";
          body.textContent = input.text;
          root.replaceChildren(badge, body);
          checkStored();
          return;
        }
        case "visibility":
          if (typeof input.visible !== "boolean") return finish("visibility");
          pane.visible = input.visible;
          updateVisibility();
          return;
        case "reset":
          finish();
          return restart();
        case "close":
          return finish();
        case "configure":
          if (last || configured || !Array.isArray(input.features)) {
            return finish("configuration");
          }
          configured = true;
          features = new Set(input.features);
          if (input.guests) service.enable(input.guests);
          return;
        case "result":
          service.resolve(input);
          return;
        case "cancelled":
          if (input.seq === last && input.id === review) review = undefined;
          return;
        case "notice":
          if (input.text === null) return notice.remove();
          if (typeof input.text !== "string") return finish("notice");
          notice.textContent = input.text;
          root.before(notice);
          return;
        case "display":
          if (!last || input.seq !== last) return finish("sequence");
          updateDisplays(input);
          return;
        case "changes": {
          if (
            pending || input.seq !== last + 1 ||
            !Number.isSafeInteger(input.seq)
          ) {
            return finish("sequence");
          }
          const bytes = Uint8Array.fromBase64(input.data);
          const batch = browserCoreCodec.decodeChanges(readCoreReply(bytes));
          if (batch.publications?.length) return finish("publication");
          for (const { key, definition, constants } of batch.templates ?? []) {
            renderer.registerTemplate(key, definition, constants);
          }
          if (renderer.apply(batch.changes).length) return finish("render");
          review = undefined;
          updateDisplays(input);
          captures.clear();
          last = input.seq;
          pending = true;
          requestAnimationFrame(acknowledge);
          return;
        }
        default:
          finish("message");
      }
    } catch {
      finish("batch");
    }
  }
  return receive;
}

registerComponents();
function start(post: Post, subscribe: (receive: Post) => void) {
  // A reconnect starts a fresh renderer on the same private transport. Keep
  // request IDs unique so late service results cannot resolve new requests.
  const pane: Pane = { visible: true, next: 0 };
  let receive: Post;
  function restart() {
    receive = connect(post, pane, restart);
    post(
      JSON.stringify({
        kind: "ready",
        visible: pane.visible && !document.hidden,
      }),
    );
  }
  subscribe((message) => receive(message));
  restart();
}

const native = document.defaultView!.webkit?.messageHandlers?.fabric;
if (native) {
  start((message) => native.postMessage(message), (receive) => {
    document.defaultView!.fabricReceive = receive;
  });
} else {
  // Android transfers a private port from the application once per document.
  const accept = (event: MessageEvent) => {
    if (event.source !== null || event.ports.length !== 1) return;
    document.defaultView!.removeEventListener("message", accept);
    const port = event.ports[0];
    start((message) => port.postMessage(message), (receive) => {
      port.onmessage = ({ data }) => receive(data);
    });
  };
  document.defaultView!.addEventListener("message", accept);
}
