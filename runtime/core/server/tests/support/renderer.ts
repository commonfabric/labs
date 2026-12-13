/** Runs one row-client renderer over an isolated test DOM for a native browser core. */

import { browserCoreCodec, encodeMessage } from "../../../abi/browser-codec.ts";
import { componentBindings } from "../../../../row-client/src/bindings/mod.ts";
import type { SubmitResult } from "../../../../row-client/src/host/core-codec.ts";
import {
  Renderer,
  type RenderEvent,
} from "../../../../row-client/src/render/mod.ts";
import { testDom } from "../../../../row-client/test/dom.ts";

const { document, root } = testDom();
const events: RenderEvent[] = [];
const renderer = new Renderer(document, root, {
  components: componentBindings,
  onEvent: (event) => events.push(event),
});

/** Matches the compiler's length-prefixed pipe framing. */
function read(length: number) {
  const bytes = new Uint8Array(length);
  let offset = 0;
  while (offset < length) {
    const n = Deno.stdin.readSync(bytes.subarray(offset));
    if (n === null) throw new Error("Truncated renderer request");
    offset += n;
  }
  return bytes;
}

function write(bytes: Uint8Array) {
  const prefix = new Uint8Array(4);
  new DataView(prefix.buffer).setUint32(0, bytes.length);
  for (let part of [prefix, bytes]) {
    while (part.length) part = part.subarray(Deno.stdout.writeSync(part));
  }
}

/** Keeps DOM order across nested regions and keyed list moves. */
function elements(parent: typeof root): (typeof root)[] {
  return parent.elements().flatMap((child) => [child, ...elements(child)]);
}

/** Sends a snapshot for assertions and the optional CRAB event for the socket. */
function paint(batch: SubmitResult) {
  for (const { key, definition, constants } of batch.templates ?? []) {
    renderer.registerTemplate(key, definition, constants);
  }
  const issues = renderer.apply(batch.changes);
  if (issues.length) throw new Error(JSON.stringify(issues));
  const view = {
    refused: batch.changes.some((change) => change.kind === "Refused"),
    elements: elements(root).map((element) => ({
      tag: element.localName,
      text: element.textContent,
      attributes: Object.fromEntries(element.attributes),
      value: element.value,
      events: [...element.listeners.keys()],
    })),
  };
  write(new TextEncoder().encode(JSON.stringify(view)));
  write(batch.event ? encodeMessage(batch.event) : new Uint8Array());
}

/** Only a mounted listener can produce the instance, binding index and handles. */
function dispatch(bytes: Uint8Array) {
  const { index, event, detail } = JSON.parse(new TextDecoder().decode(bytes));
  const target = elements(root)[index];
  target.dispatch(new CustomEvent(event, { detail, cancelable: true }));
  if (events.length !== 1) throw new Error("Expected one bound gesture");
  write(browserCoreCodec.encodeGesture(events.pop()!));
}

const op = new Uint8Array(1);
while (Deno.stdin.readSync(op) !== null) {
  const payload = read(new DataView(read(4).buffer).getUint32(0));
  switch (String.fromCharCode(op[0])) {
    case "G":
      dispatch(payload);
      break;
    case "S":
      paint(browserCoreCodec.decodeSubmit(payload));
      break;
    case "T":
      paint(browserCoreCodec.decodeChanges(payload));
      break;
    default:
      throw new Error("Unknown renderer request");
  }
}
