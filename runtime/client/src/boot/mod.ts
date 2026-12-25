/** First-screen preparation and adoption over the existing CRAB wire messages. */

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { componentBindings } from "../bindings/mod.ts";
import type { RowTransport, RowTransportListener } from "../host/mod.ts";
import {
  type Bytes,
  decodeClientMessage,
  decodeServerMessage,
  encodeMessage,
  FrameReader,
} from "../protocol/mod.ts";
import { type DomHost, Renderer, type SinkClass } from "../render/mod.ts";

/** Only the viewer-cleared projection can feed rows, support and filled holes. */
export function projectWindow<T>(
  rows: readonly T[],
  allowed: (row: T, field: string, sink: SinkClass) => boolean,
  fields: ReadonlyMap<string, SinkClass>,
  read: (row: T, field: string) => string,
) {
  return rows.map((row) => {
    const values = new Map<string, string>();
    for (const [field, sink] of fields) {
      if (!allowed(row, field, sink)) continue;
      const value = read(row, field);
      if (
        sink.kind === "Url" && (
          !/^(?:https?:\/\/[^/]|\/(?!\/)|\.\.?\/|#)/i.test(value) ||
          Array.from(value).some((c) =>
            c.charCodeAt(0) < 32 || c.charCodeAt(0) === 127
          ) ||
          /[\s\\]/.test(value) || !URL.canParse(value, "https://row.invalid/")
        )
      ) continue;
      values.set(field, value);
    }
    return values;
  });
}

/** Resolves each visible foreign key once under the caller's deadline. */
export async function readVisible<K, V>(
  keys: Iterable<K>,
  read: (key: K, signal: AbortSignal) => Promise<V>,
  signal: AbortSignal,
) {
  signal.throwIfAborted();
  const deadline = Promise.withResolvers<never>();
  const abort = () => deadline.reject(signal.reason);
  signal.addEventListener("abort", abort, { once: true });
  try {
    const entries = await Promise.race([
      deadline.promise,
      Promise.all(
        Array.from(
          new Set(keys),
          async (key) => [key, await read(key, signal)] as const,
        ),
      ),
    ]);
    signal.throwIfAborted();
    return new Map(entries);
  } finally {
    signal.removeEventListener("abort", abort);
  }
}

/** Carries the subscription, its server response and element order for adoption. */
interface State {
  generation: string;
  session: string;
  request: string;
  first: string;
  order: number[];
}

/** A consistency digest over the exact wire image, template and visible DOM. */
async function checksum(state: State, root: Element) {
  const shape = (node: Node): unknown =>
    node instanceof root.ownerDocument.defaultView!.Element
      ? [
        node.localName,
        Array.from(node.attributes, (a) => [a.name, a.value]),
        Array.from(node.childNodes, shape),
      ]
      : [node.nodeType, node.textContent];
  const bytes = new TextEncoder().encode(
    JSON.stringify([state, Array.from(root.childNodes, shape)]),
  );
  return new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)).toHex();
}

/**
 * Tracks each clone for adoption. Only the live browser supplies preferences
 * so the server's media settings cannot alter serialized styles or the digest.
 */
function cloning(
  doc: Document,
  defaultView: Document["defaultView"],
  visit: (fragment: DocumentFragment) => void,
): DomHost & Pick<Document, "defaultView"> {
  return {
    defaultView,
    get activeElement() {
      return doc.activeElement;
    },
    getSelection: () => doc.getSelection(),
    createComment: (text) => doc.createComment(text),
    createTextNode: (text) => doc.createTextNode(text),
    createElement: (name) => doc.createElement(name),
    createElementNS: (ns, name) => doc.createElementNS(ns, name) as SVGElement,
    createDocumentFragment: () => doc.createDocumentFragment(),
    importNode(node, deep) {
      const clone = doc.importNode(node as DocumentFragment, deep);
      visit(clone);
      return clone;
    },
  };
}

/**
 * Serializes only a checked server release. The core's release step performs
 * clearance before encoding rows and recomputes the filled batch from them.
 * An invalid sink aborts the entire response, including inline state.
 */
export async function firstScreen(
  doc: Document,
  generation: string,
  request: Bytes,
  released: Bytes,
) {
  const first = decodeServerMessage(released);
  if (first.kind !== "first" || !first.changes) {
    throw new Error("Missing filled first frame");
  }
  const session = new FrameReader(first.identifiers, "payload").identifier();
  const elements: Element[] = [];
  const root = doc.createElement("main");
  const renderer = new Renderer(
    cloning(doc, null, (fragment) => {
      for (const node of fragment.querySelectorAll("*")) elements.push(node);
    }),
    root,
  );
  const batch = browserCoreCodec.decodeChanges(first.changes);
  for (const { key, definition, constants } of batch.templates ?? []) {
    renderer.registerTemplate(key, definition, constants);
  }
  if (renderer.apply(batch.changes).length) {
    throw new Error("First screen refused");
  }
  const indices = new Map(
    Array.from(root.querySelectorAll("*"), (el, i) => [el, i] as const),
  );
  const state: State = {
    generation,
    session,
    request: request.toBase64(),
    first: released.toBase64(),
    order: elements.map((e) => indices.get(e) ?? -1),
  };
  root.normalize();
  const digest = await checksum(state, root);
  const markup = root.outerHTML;
  renderer.dispose();
  const data = JSON.stringify({ state, digest }).replaceAll("<", "\\u003c");
  return {
    session,
    digest,
    html:
      `<!doctype html><meta charset=utf-8><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="icon" href="data:,">${markup}<script id="first" type="application/json">${data}</script>`,
  };
}

/**
 * Validates the document against the expected authenticated session before
 * activating any component. The core independently recomputes the change list
 * during delivery. The renderer binds the same element objects in clone order.
 */
export async function adoptFirst(
  root: HTMLElement,
  expected: { session: string; generation: string; digest: string },
) {
  const doc = root.ownerDocument;
  const { state, digest }: { state: State; digest: string } = JSON.parse(
    doc.getElementById("first")!.textContent!,
  );
  const first = Uint8Array.fromBase64(state.first);
  const request = Uint8Array.fromBase64(state.request);
  const message = decodeServerMessage(first);
  const sub = decodeClientMessage(request);
  if (
    state.session !== expected.session ||
    state.generation !== expected.generation || digest !== expected.digest ||
    message.kind !== "first" || !message.changes || message.seq !== 1n ||
    new FrameReader(message.identifiers, "payload").identifier() !==
      expected.session ||
    sub.kind !== "subscribe" || !sub.includeChanges ||
    sub.subId !== message.subId || sub.requestId !== message.requestId ||
    await checksum(state, root) !== digest
  ) throw new Error("Unrelated first screen");
  const elements = Array.from(root.querySelectorAll("*"));
  let next = 0;
  const document = cloning(doc, doc.defaultView, (fragment) => {
    if (next >= state.order.length) return;
    const nodes = Array.from(fragment.querySelectorAll("*"));
    const live = nodes.map(() => elements[state.order[next++]]);
    for (let i = nodes.length - 1; i >= 0; i--) {
      const node = nodes[i], target = live[i];
      if (!target) continue;
      if (node.localName !== target.localName) {
        throw new Error("Invalid template order");
      }
      target.replaceChildren();
      while (node.firstChild) target.appendChild(node.firstChild);
      node.replaceWith(target);
    }
  });
  return { document, root, sub, first, request, components: componentBindings };
}

/** Buffers early socket frames until the numbered HTTP baseline is installed. */
export function firstTransport(
  request: Bytes,
  first: Bytes,
  live: RowTransport,
): RowTransport {
  let pending: Bytes[] | undefined = [];
  let listener: RowTransportListener;
  return {
    get welcome() {
      return live.welcome;
    },
    deliverySequence: (seq) => live.deliverySequence?.(seq) ?? seq,
    listen(target) {
      listener = target;
      listener.connected(true);
      return live.listen({
        connected(value, reason) {
          if (!pending) listener.connected(value, reason);
        },
        receive(bytes) {
          if (!pending) return listener.receive(bytes);
          if (pending.length >= 256) {
            return listener.fail(new Error("Too many early frames"));
          }
          pending.push(bytes);
        },
        fail: (error) => listener.fail(error),
      });
    },
    send(bytes) {
      if (!pending) return live.send(bytes);
      // The page states its time with each request, and the prefilled one has
      // none.
      const opening = decodeClientMessage(bytes);
      const untimed = opening.kind === "subscribe"
        ? encodeMessage({ ...opening, sentAtMs: undefined })
        : bytes;
      if (
        untimed.length !== request.length ||
        !untimed.every((v, i) => v === request[i])
      ) throw new Error("Unrelated first subscription");
      const early = pending;
      pending = undefined;
      listener.receive(first);
      for (const frame of early) listener.receive(frame);
      return true;
    },
    close: () => live.close(),
  };
}
export * from "./budget.ts";
export { browserSupport, type BuildManifest, loadBuild } from "./manifest.ts";
export {
  DeploymentUnavailable,
  newestBuild,
  reloadForUpdate,
  type SignedDescription,
} from "./reload.ts";
export {
  PendingEventsStore,
  type UnconfirmedAction,
} from "../host/pending-events.ts";
export { SessionRetention } from "./retention.ts";
