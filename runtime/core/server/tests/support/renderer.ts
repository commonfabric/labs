/** Runs one client renderer over an isolated test DOM for a native browser core. */

import { browserCoreCodec, encodeMessage } from "../../../abi/browser-codec.ts";
import { componentBindings } from "../../../../client/src/bindings/mod.ts";
import type { SubmitResult } from "../../../../client/src/host/core-codec.ts";
import {
  Renderer,
  type RenderEvent,
} from "../../../../client/src/render/mod.ts";
import {
  type FileSession,
  fileSession,
} from "../../../../client/src/render/files.ts";
import { compileTemplate } from "../../../../client/src/render/template.ts";
import { bumpSecond } from "../../../../client/test/guest/compiled.ts";
import { testDom } from "../../../../client/test/dom.ts";

const { document, root } = testDom();
let guest: ReturnType<typeof compileTemplate>["guests"][number] | undefined;
let instance: number | undefined;
const values = new Map<number, unknown>();
const receipt = Promise.withResolvers<{ kind: "committed" | "fault" }>();
let outcome: ReturnType<typeof bumpSecond> | undefined;
const events: RenderEvent[] = [];
let review: unknown;
let title: string | undefined;

/** The requests of the page for files. The test passes them to the server. */
const requests: { request: Request; answer: (response: Response) => void }[] =
  [];
globalThis.fetch = (url, init) => {
  const request = new Request(url, init);
  const reply = Promise.withResolvers<Response>();
  const entry = { request, answer: reply.resolve };
  requests.push(entry);
  request.signal.addEventListener("abort", () => {
    if (requests.includes(entry)) requests.splice(requests.indexOf(entry), 1);
    reply.reject(request.signal.reason);
  });
  return reply.promise;
};
let token = "";
let files: FileSession | undefined;
/** What the page does with files now. */
const transfers: Promise<unknown>[] = [];
function transfer<T>(result: Promise<T>): Promise<T> {
  transfers.push(result);
  return result;
}
const renderer = new Renderer(document, root, {
  components: componentBindings,
  files: () =>
    files && {
      upload: (file, signal) => transfer(files!.upload(file, signal)),
      add: (address, signal) => transfer(files!.add(address, signal)),
      read: (location, signal) => transfer(files!.read(location, signal)),
    },
  onEvent: (event) => events.push(event),
  onTitleChange: (shown) => title = shown,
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

const numbers = new WeakMap<typeof root, number>();
let numbered = 0;

/** Returns the same number for an element as long as the page keeps it. */
function numberOf(element: typeof root): number {
  const known = numbers.get(element) ?? ++numbered;
  numbers.set(element, known);
  return known;
}

/** Keeps DOM order across nested regions and keyed list moves. */
function elements(parent: typeof root): (typeof root)[] {
  return parent.elements().flatMap((child) => [child, ...elements(child)]);
}

/** Text of an element without that of the elements inside it. */
function ownText(element: typeof root): string {
  return element.childNodes.filter((node) => node.kind === "text")
    .map((node) => node.textContent).join("");
}

/** What the renderer gave a component besides its attributes. */
function properties(element: typeof root): Record<string, unknown> {
  const plain = document.createElement(element.localName);
  return Object.fromEntries(
    Object.entries(element).filter(([name, value]) =>
      typeof value !== "function" && !(name in plain) &&
      (typeof value !== "object" || value === null || Array.isArray(value) ||
        Object.getPrototypeOf(value) === Object.prototype)
    ),
  );
}

/** Describes the elements of the page for assertions. */
function shown() {
  return elements(root).map((element) => ({
    number: numberOf(element),
    tag: element.localName,
    text: element.textContent,
    attributes: Object.fromEntries(element.attributes),
    value: element.value,
    events: [...element.listeners.keys()],
    cell: Reflect.get(element, "cell"),
    own: ownText(element),
    properties: properties(element),
    checked: element.checked,
  }));
}

function writeJson(value: unknown) {
  write(new TextEncoder().encode(JSON.stringify(value)));
}

/** Waits until the page has done all that it can do without an answer. */
function rest() {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

/** Sends a snapshot for assertions and the optional CRAB event for the socket. */
function paint(batch: SubmitResult) {
  for (const { key, definition, constants } of batch.templates ?? []) {
    renderer.registerTemplate(key, definition, constants);
    if (
      definition.root.kind === "Element" &&
      definition.root.children.some((child) => child.kind === "Guest")
    ) {
      guest = compileTemplate(document, definition, constants).guests[0];
    }
  }
  if (guest) {
    for (const change of batch.changes) {
      if (change.kind === "Mount" && change.parent.kind === "root") {
        instance = change.instance;
      }
      if (change.kind === "SetHole" && change.instance === instance) {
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
    title,
    elements: shown(),
  };
  writeJson(view);
  const restated = batch.changes.find((change) => change.kind === "Restated");
  const event = batch.event ?? restated?.event;
  write(event ? encodeMessage(event) : new Uint8Array());
}

/**
 * Only a mounted listener can produce the instance, binding index and handles.
 * Of several events, the first that gives a gesture counts. The answer is empty
 * if none does.
 */
function dispatch(bytes: Uint8Array) {
  const { index, event, detail, value } = JSON.parse(
    new TextDecoder().decode(bytes),
  );
  const target = elements(root)[index];
  if (detail?.files) {
    detail.files = detail.files.map((file: { name: string; text: string }) =>
      new File([file.text], file.name, { type: "image/png" })
    );
  }
  if (typeof value === "boolean") target.checked = value;
  else if (value !== undefined) target.value = value;
  review = undefined;
  for (const name of [event].flat()) {
    if (events.length > 0) break;
    target.dispatch(new CustomEvent(name, { detail, cancelable: true }));
  }
  if (events.length > 1) throw new Error("Expected one bound gesture");
  const gesture = events.pop();
  write(gesture ? browserCoreCodec.encodeGesture(gesture) : new Uint8Array());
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
    case "I": {
      const opened = JSON.parse(new TextDecoder().decode(payload));
      token = opened.token;
      files ??= fileSession(
        new URL("http://page.invalid/"),
        () => token,
        opened.space,
        opened.instance,
        () => true,
      );
      write(new Uint8Array());
      break;
    }
    case "F":
      await rest();
      writeJson(
        await Promise.all(requests.map(async ({ request }) => ({
          path: new URL(request.url).pathname,
          headers: [...request.headers],
          body: [...await request.bytes()],
        }))),
      );
      break;
    case "A": {
      const answers = JSON.parse(new TextDecoder().decode(payload));
      for (const { status, mediaType, body } of answers) {
        requests.shift()!.answer(
          new Response(Uint8Array.from(body), {
            status,
            headers: { "Content-Type": mediaType },
          }),
        );
      }
      await Promise.allSettled(transfers.splice(0));
      await rest();
      writeJson(shown());
      const picked = events.pop();
      write(picked ? browserCoreCodec.encodeGesture(picked) : new Uint8Array());
      break;
    }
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
