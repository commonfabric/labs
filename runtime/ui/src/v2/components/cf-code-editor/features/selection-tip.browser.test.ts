/**
 * Checks when a mounted editor shows the children of its `selection` slot,
 * and where. Focus and where text is drawn are for the browser to say, so the
 * tests run in one. The tests register through `test()`, as `deno-web-test`
 * requires.
 */

import { expect } from "@std/expect";
import type { EditorView } from "@codemirror/view";
import { test } from "@commonfabric/test-support/test";

import { CFCodeEditor } from "../index.ts";

/** Three short lines. */
const TEXT = "first line\nsecond line\nthird line";

/**
 * Mounts an editor holding {@link TEXT} with a button in its `selection`
 * slot, in `parent`, and gives the editor focus.
 */
async function mount(
  parent: Element | ShadowRoot = document.body,
): Promise<{
  editor: CFCodeEditor;
  view: EditorView;
  button: HTMLButtonElement;
  tip: HTMLElement;
}> {
  const editor = new CFCodeEditor();
  editor.value = TEXT;
  editor.style.width = "600px";
  const button = document.createElement("button");
  button.slot = "selection";
  button.textContent = "Comment";
  editor.append(button);
  parent.append(editor);
  await editor.updateComplete;
  const view = editor.editorView;
  if (view === undefined) throw new Error("The editor view is missing.");
  const tip = editor.shadowRoot?.querySelector(".selection-tip");
  if (!(tip instanceof HTMLElement)) throw new Error("The tip is missing.");
  view.focus();
  return { editor, view, button, tip };
}

/**
 * Resolves once the view's next measurement has written. A change the tip
 * follows asks for the tip's measurement before this asks for its own, and a
 * measurement writes in the order it was asked for, so the tip has written by
 * then.
 */
function afterNextMeasure(view: EditorView): Promise<void> {
  return new Promise((resolve) =>
    view.requestMeasure({ read: () => {}, write: () => resolve() })
  );
}

/** Selects `from` up to `to` and waits for the tip to be placed. */
async function select(view: EditorView, from: number, to: number) {
  view.dispatch({ selection: { anchor: from, head: to } });
  await afterNextMeasure(view);
}

/** Resolves once `tip` is shown, or hidden where `shown` is `false`. */
function until(tip: HTMLElement, shown: boolean): Promise<void> {
  return new Promise((resolve) => {
    if (tip.hasAttribute("data-shown") === shown) return resolve();
    const observer = new MutationObserver(() => {
      if (tip.hasAttribute("data-shown") !== shown) return;
      observer.disconnect();
      resolve();
    });
    observer.observe(tip, {
      attributes: true,
      attributeFilter: ["data-shown"],
    });
  });
}

test("the selection tip shows below the end of a selection holding text, and hides once nothing is selected", async () => {
  const { editor, view, button, tip } = await mount();
  try {
    const end = TEXT.indexOf(" line", 11);
    await select(view, TEXT.indexOf("second"), end);

    expect(tip.hasAttribute("data-shown")).toBe(true);
    const text = view.coordsAtPos(end, -1);
    const shown = button.getBoundingClientRect();
    expect(text).not.toBeNull();
    expect(Math.round(shown.top - text!.bottom)).toBe(6);
    expect(Math.abs(shown.left - text!.right)).toBeLessThan(1);

    await select(view, end, end);
    expect(tip.hasAttribute("data-shown")).toBe(false);
  } finally {
    editor.remove();
  }
});

test("the selection tip hides while neither the editor nor the tip has focus", async () => {
  const { editor, view, tip } = await mount();
  const elsewhere = document.createElement("input");
  document.body.append(elsewhere);
  try {
    await select(view, 0, 5);
    expect(tip.hasAttribute("data-shown")).toBe(true);

    elsewhere.focus();
    await until(tip, false);
  } finally {
    editor.remove();
    elsewhere.remove();
  }
});

test("the selection tip keeps showing while one of its children has focus", async () => {
  const { editor, view, button, tip } = await mount();
  try {
    await select(view, 0, 5);
    button.focus();
    await afterNextMeasure(view);

    expect(tip.hasAttribute("data-shown")).toBe(true);
  } finally {
    editor.remove();
  }
});

test("the selection tip keeps showing while its focused child sits in an editor inside another shadow tree", async () => {
  const host = document.createElement("div");
  document.body.append(host);
  const { view, button, tip } = await mount(
    host.attachShadow({ mode: "open" }),
  );
  try {
    await select(view, 0, 5);
    button.focus();
    await afterNextMeasure(view);

    expect(tip.hasAttribute("data-shown")).toBe(true);
  } finally {
    host.remove();
  }
});

test("a press on the selection tip lets the focus leave the editor, and keeps the tip shown until the press ends", async () => {
  const { editor, view, button, tip } = await mount();
  const elsewhere = document.createElement("input");
  document.body.append(elsewhere);
  const pointer = (type: string) =>
    new PointerEvent(type, {
      bubbles: true,
      cancelable: true,
      composed: true,
      button: 0,
    });
  try {
    await select(view, 0, 5);
    const press = pointer("pointerdown");
    button.dispatchEvent(press);
    elsewhere.focus();
    await afterNextMeasure(view);

    expect(press.defaultPrevented).toBe(false);
    expect(tip.hasAttribute("data-shown")).toBe(true);

    button.dispatchEvent(pointer("pointerup"));
    await until(tip, false);
  } finally {
    editor.remove();
    elsewhere.remove();
  }
});

test("a child given to the selection slot gives the editor no margin", async () => {
  const { editor } = await mount();
  try {
    const layout = editor.shadowRoot?.querySelector(".layout");

    expect(layout?.classList.contains("has-margin")).toBe(false);
  } finally {
    editor.remove();
  }
});
