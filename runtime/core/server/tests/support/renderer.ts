/** Runs one client renderer over an isolated test DOM for a native browser core. */

import { browserCoreCodec, encodeMessage } from "../../../abi/browser-codec.ts";
import { componentBindings } from "../../../../client/src/bindings/mod.ts";
import type { SubmitResult } from "../../../../client/src/host/core-codec.ts";
import {
  type InstanceRef,
  Renderer,
  type RenderEvent,
  type TemplateDef,
  type TemplateNode,
} from "../../../../client/src/render/mod.ts";
import { compileTemplate } from "../../../../client/src/render/template.ts";
import { bumpSecond } from "../../../../client/test/guest/compiled.ts";
import { testDom } from "../../../../client/test/dom.ts";

const { document, root } = testDom();
let guest: ReturnType<typeof compileTemplate>["guests"][number] | undefined;
const definitions = new Map<number, TemplateDef>();
let instance: { instance: InstanceRef; region: number } | undefined;
const values = new Map<number, unknown>();
const receipt = Promise.withResolvers<{ kind: "committed" | "fault" }>();
let outcome: ReturnType<typeof bumpSecond> | undefined;
const events: RenderEvent[] = [];
let review: unknown;
const renderer = new Renderer(document, root, {
  components: componentBindings,
  onEvent: (event) => events.push(event),
  onReview: ({ templateHash, node, disclosed }) => (event) => {
    review = { templateHash, node, disclosed, inputs: event.payload ?? {} };
    events.push(event);
  },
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

/** The regions of a template in document order. */
function regions(
  node: TemplateNode,
): Extract<TemplateNode, { kind: "Region" }>[] {
  if (node.kind === "Region") return [node];
  return "children" in node ? node.children.flatMap(regions) : [];
}

/** Sends a snapshot for assertions and the optional CRAB event for the socket. */
function paint(batch: SubmitResult) {
  for (const { key, definition, constants } of batch.templates ?? []) {
    renderer.registerTemplate(key, definition, constants);
    definitions.set(key.templateId, definition);
    if (definition.root.kind === "Guest") {
      guest = compileTemplate(document, definition, constants).guests[0];
    }
  }
  if (guest) {
    for (const change of batch.changes) {
      if (change.kind === "Mount" && change.parent.kind === "root") {
        // A guest has a template and a region of its own in the page.
        const page = definitions.get(change.templateKey.templateId)!;
        const region = regions(page.root).findIndex(({ arms }) =>
          [...arms.values()].some((id) =>
            definitions.get(id)?.root.kind === "Guest"
          )
        );
        if (region >= 0) instance = { instance: change.instance, region };
      }
      if (
        change.kind === "SetHole" && typeof change.instance === "object" &&
        change.instance.instance === instance?.instance &&
        change.instance.region === instance.region
      ) {
        values.set(change.hole, change.value);
      }
    }
  }
  const issues = renderer.apply(batch.changes);
  if (issues.length) throw new Error(JSON.stringify(issues));
  const view = {
    refused: batch.changes.some((change) => change.kind === "Refused"),
    replaced: batch.changes.some((change) => change.kind === "Baseline"),
    wait: "wait" in batch ? batch.wait : undefined,
    unreturned: batch.changes.some((change) => change.kind === "Unreturned"),
    elements: elements(root).map((element) => ({
      tag: element.localName,
      text: element.textContent,
      attributes: Object.fromEntries(element.attributes),
      value: element.value,
      events: [...element.listeners.keys()],
      cell: Reflect.get(element, "cell"),
    })),
  };
  write(new TextEncoder().encode(JSON.stringify(view)));
  const restated = batch.changes.find((change) => change.kind === "Restated");
  const event = batch.event ?? restated?.event;
  write(event ? encodeMessage(event) : new Uint8Array());
}

/** Only a mounted listener can produce the instance, binding index and handles. */
function dispatch(bytes: Uint8Array) {
  const { index, event, detail } = JSON.parse(new TextDecoder().decode(bytes));
  const target = elements(root)[index];
  review = undefined;
  target.dispatch(new CustomEvent(event, { detail, cancelable: true }));
  if (events.length !== 1) throw new Error("Expected one bound gesture");
  write(browserCoreCodec.encodeGesture(events.pop()!));
}

const op = new Uint8Array(1);
while (Deno.stdin.readSync(op) !== null) {
  const payload = read(new DataView(read(4).buffer).getUint32(0));
  switch (String.fromCharCode(op[0])) {
    case "B": {
      if (!guest || instance === undefined) throw new Error("Missing guest");
      const submitted = Promise.withResolvers<RenderEvent>();
      outcome = bumpSecond(
        guest.node,
        instance,
        guest.index,
        values,
        (event) => {
          submitted.resolve(event);
          return receipt.promise;
        },
      );
      const event = await Promise.race([
        submitted.promise,
        outcome.then((reply) => {
          throw new Error("Unexpected guest outcome " + reply.kind);
        }),
      ]);
      write(browserCoreCodec.encodeGesture(event));
      break;
    }
    case "O":
      if (!outcome) throw new Error("Missing guest call");
      receipt.resolve({ kind: payload[0] ? "committed" : "fault" });
      write(new TextEncoder().encode((await outcome).kind));
      break;
    case "R":
      write(new TextEncoder().encode(JSON.stringify(review ?? null)));
      break;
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
