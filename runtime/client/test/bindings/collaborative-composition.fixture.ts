/** Runs one editor in a page, with a core that only maps offsets. */

import {
  CollaborativeEditor,
  editorProperty,
} from "../../src/bindings/collaborative.ts";
import { FrameReader, FrameWriter } from "../../src/protocol/binary.ts";
import {
  type EditorRequest,
  readChanges,
  type Replacement,
  type TextEdit,
  writeChanges,
} from "../../src/protocol/collaborative.ts";

/** The address of the editor, whose number in its tab is 9. */
export const address = {
  subId: 1,
  view: 2,
  hole: 3,
  at: {
    space: "a1".repeat(32),
    instance: "a2".repeat(32),
    path: [],
    planHash: "a3".repeat(32),
    template: 4,
    mount: 9,
  },
};

/** Moves an offset past the changes before it. */
function move(at: number, changes: readonly Replacement[]) {
  return changes.reduce(
    (sum, c) => c.to <= at ? sum + c.insert.length - (c.to - c.from) : sum,
    at,
  );
}

/** Maps edits that do not touch each other, which these tests keep to. */
function map(bytes: Uint8Array<ArrayBuffer>) {
  const r = new FrameReader(bytes);
  r.u64();
  r.u32();
  const committed = readChanges(r), pending = readChanges(r);
  const offsets = r.list(() => {
    const at = r.u32();
    r.bool();
    return at;
  });
  r.end();
  const across = (own: Replacement[], other: Replacement[]) =>
    own.map((c) => ({
      ...c,
      from: move(c.from, other),
      to: move(c.to, other),
    }));
  const remote = across(committed, pending);
  const w = new FrameWriter();
  w.u8(0);
  writeChanges(w, remote);
  writeChanges(w, across(pending, committed));
  w.list(offsets, (at) => w.u32(move(at, remote)));
  return w.finish();
}

const refuse = () => {
  throw new Error("An editor only maps offsets");
};

export const sent: EditorRequest[] = [];

/** Whether the page has a connection that takes messages. */
export const connection = { open: true };

/** Text that the host shows after the page has removed the editor. */
export const unsaved: string[] = [];
export const edits: TextEdit[] = [];
export const ids: string[] = [];

/** Changes that the editor has taken, whether or not it shows them. */
export const taken: string[] = [];

/** Runs when the core gets offsets to map and before it returns them. */
export const mapping: { step?: () => void } = {};

const element = document.querySelector<HTMLElement>("cf-code-editor")!;
export const input = () => element.shadowRoot!.querySelector("textarea")!;
export const property = (name: string, value: unknown) =>
  editorProperty(element, name)!(value);

export const editor = new CollaborativeEditor(element, {
  core: {
    deliver: refuse,
    submit: (bytes) => {
      const step = mapping.step;
      mapping.step = undefined;
      step?.();
      return Promise.resolve(map(bytes));
    },
    tick: refuse,
    unsubscribe: refuse,
  },
  send: (message) => connection.open && !!sent.push(message),
  unsaved: (notice) => unsaved.push(notice.textContent ?? ""),
  submit(edit, id) {
    ids.push(id);
    edits.push(edit);
  },
});

/**
 * Hands an edit to the editor, as the host's queue does. It belongs to another
 * person, unless `own` names the event of this one.
 */
export function insert(
  version: number,
  from: number,
  text: string,
  own?: string,
) {
  editor.receive({
    kind: "edit",
    ...address,
    version: BigInt(version),
    clientEventId: own,
    changes: [{ from, to: from, insert: text }],
  }).then(() => taken.push(text), (error) => taken.push(String(error)));
}

/** Refuses the edit with this event, as the server does. */
export const refused = (clientEventId: string) =>
  editor.settle({
    kind: "refused",
    clientEventId,
    reason: { class: "policy" },
    generation: 0n,
  });

/** Hands the saved text to the editor. */
export const snapshot = (version: number, text: string) =>
  editor.receive({
    kind: "snapshot",
    ...address,
    version: BigInt(version),
    text,
  });

/** Sends the events of a composition that shows `texts` one after the other. */
export function compose(...texts: string[]) {
  const node = input();
  const before = node.value;
  node.dispatchEvent(new CompositionEvent("compositionstart"));
  for (const data of texts) {
    const init = {
      data,
      inputType: "insertCompositionText",
      isComposing: true,
    };
    // Browsers send these two in either order.
    node.dispatchEvent(new CompositionEvent("compositionupdate", { data }));
    node.dispatchEvent(new InputEvent("beforeinput", init));
    node.value = before + data;
    node.dispatchEvent(new InputEvent("input", init));
  }
}

editor.connect(address);
await snapshot(4, "Bring cups");
input().focus();
input().setSelectionRange(10, 10);
