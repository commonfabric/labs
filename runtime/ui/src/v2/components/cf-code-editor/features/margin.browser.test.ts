/**
 * Checks where a mounted editor's margin puts its children: beside the text
 * at the anchors they name while the margin is beside the text, and in their
 * order once it wraps below it. Where text is drawn is for the browser's
 * layout to say, so the tests run in one. The tests register through
 * `Deno.test`, as `deno-web-test` requires.
 */

import { expect } from "@std/expect";
import type { EditorView } from "@codemirror/view";
import type { FieldAnchors } from "@commonfabric/runtime-client";
import { test } from "@commonfabric/test-support/test";

import { CFCodeEditor } from "../index.ts";
import { setHighlightAnchorsEffect } from "./highlights.ts";

/** Twenty lines, `line 1` to `line 20`. */
const TEXT = Array.from({ length: 20 }, (_, at) => `line ${at + 1}`).join(
  "\n",
);

/** The offset where line `number` of {@link TEXT} starts. */
const lineStart = (number: number): number =>
  TEXT.split("\n").slice(0, number - 1).join("\n").length +
  (number > 1 ? 1 : 0);

/** A block of `height` pixels, naming `anchor` where one is given. */
function block(height: number, anchor?: string): HTMLElement {
  const element = document.createElement("div");
  element.style.height = `${height}px`;
  if (anchor !== undefined) element.setAttribute("data-anchor", anchor);
  return element;
}

/**
 * Mounts an editor `width` wide holding {@link TEXT}, with `children` and
 * the field's `anchors`, in `parent`.
 */
async function mount(
  width: string,
  children: HTMLElement[],
  anchors: FieldAnchors,
  parent: HTMLElement = document.body,
): Promise<{ editor: CFCodeEditor; view: EditorView }> {
  const editor = new CFCodeEditor();
  editor.value = TEXT;
  editor.style.width = width;
  editor.append(...children);
  parent.append(editor);
  await editor.updateComplete;
  const view = editor.editorView;
  if (view === undefined) throw new Error("The editor view is missing.");
  view.dispatch({ effects: setHighlightAnchorsEffect.of(anchors) });
  return { editor, view };
}

/**
 * Resolves once `holds` returns `true`, checking now and after each change
 * to the `style` of `editor` or anything in it.
 */
function until(editor: CFCodeEditor, holds: () => boolean): Promise<void> {
  return new Promise((resolve) => {
    if (holds()) return resolve();
    const observer = new MutationObserver(() => {
      if (!holds()) return;
      observer.disconnect();
      resolve();
    });
    observer.observe(editor, {
      attributes: true,
      subtree: true,
      attributeFilter: ["style"],
    });
  });
}

/**
 * Resolves once the view's next measurement has written. A change the margin
 * observes asks for the margin's measurement from a microtask, which runs
 * before this asks for its own, and a measurement writes in the order it was
 * asked for, so the margin has written by then.
 */
async function afterNextMeasure(view: EditorView): Promise<void> {
  await Promise.resolve();
  await new Promise<void>((resolve) =>
    view.requestMeasure({ read: () => {}, write: () => resolve() })
  );
}

/** Whether `element` is drawn level with the text at `offset`. */
const levelWith = (
  view: EditorView,
  element: HTMLElement,
  offset: number,
): boolean => {
  const text = view.coordsAtPos(offset, 1);
  return text !== null &&
    Math.abs(element.getBoundingClientRect().top - text.top) < 1;
};

test("the margin moves a child naming an anchor beside the text there, and the child after it with it", async () => {
  // The child naming `late` comes first in the document and its anchor
  // comes later in the text, so the two anchored children change places.

  const late = block(30, "late");
  const follower = block(10);
  const early = block(30, "early");
  const { editor, view } = await mount(
    "900px",
    [block(20), late, follower, early],
    { early: lineStart(5), late: lineStart(12) },
  );
  try {
    await until(
      editor,
      () =>
        levelWith(view, early, lineStart(5)) &&
        levelWith(view, late, lineStart(12)),
    );

    expect(
      Math.round(
        follower.getBoundingClientRect().top -
          late.getBoundingClientRect().bottom,
      ),
    ).toBe(8);
  } finally {
    editor.remove();
  }
});

test("the margin returns a child to the column once it no longer names an anchor", async () => {
  const note = block(30, "late");
  const { editor, view } = await mount("900px", [block(20), note], {
    late: lineStart(12),
  });
  try {
    await until(editor, () => levelWith(view, note, lineStart(12)));
    const column = note.getBoundingClientRect().top -
      Number.parseFloat(note.style.translate.split(" ")[1]);

    note.removeAttribute("data-anchor");
    await afterNextMeasure(view);

    expect(note.style.translate).toBe("");
    expect(note.getBoundingClientRect().top).toBeCloseTo(column, 0);
  } finally {
    editor.remove();
  }
});

test("the margin returns a child to the column once the child it moved with is removed", async () => {
  const anchored = block(30, "late");
  const follower = block(10);
  const { editor, view } = await mount("900px", [anchored, follower], {
    late: lineStart(12),
  });
  try {
    await until(editor, () => levelWith(view, anchored, lineStart(12)));
    expect(follower.style.translate).not.toBe("");

    anchored.remove();
    await afterNextMeasure(view);

    expect(follower.style.translate).toBe("");
  } finally {
    editor.remove();
  }
});

test("the margin keeps the children before the first naming an anchor at the top of the view while the editor scrolls past it", async () => {
  const scroller = document.createElement("div");
  scroller.style.height = "150px";
  scroller.style.overflowY = "auto";
  document.body.append(scroller);
  const header = block(20);
  const note = block(30, "late");
  const { editor, view } = await mount(
    "900px",
    [header, note],
    { late: lineStart(12) },
    scroller,
  );
  try {
    await until(editor, () => levelWith(view, note, lineStart(12)));
    expect(header.style.translate).toBe("");

    scroller.scrollTop = 100;
    const top = () =>
      header.getBoundingClientRect().top -
      scroller.getBoundingClientRect().top;
    await until(editor, () => Math.abs(top()) < 1);

    expect(levelWith(view, note, lineStart(12))).toBe(true);
  } finally {
    scroller.remove();
  }
});

test("the margin leaves its children unmoved, in their order, once it wraps below the text", async () => {
  const late = block(30, "late");
  const early = block(30, "early");
  const { editor, view } = await mount("900px", [late, early], {
    early: lineStart(5),
    late: lineStart(12),
  });
  try {
    await until(editor, () => levelWith(view, early, lineStart(5)));

    editor.style.width = "300px";
    await until(
      editor,
      () => late.style.translate === "" && early.style.translate === "",
    );

    expect(
      Math.round(
        early.getBoundingClientRect().top - late.getBoundingClientRect().bottom,
      ),
    ).toBe(8);
    expect(late.getBoundingClientRect().top).toBeGreaterThanOrEqual(
      view.dom.getBoundingClientRect().bottom,
    );
  } finally {
    editor.remove();
  }
});
