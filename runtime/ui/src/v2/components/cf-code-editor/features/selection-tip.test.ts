// First, so that the document it installs is there when CodeMirror loads.
import { settle, window } from "../../../test-utils/dom.ts";

import { expect } from "@std/expect";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, it } from "@commonfabric/test-support/test";

import {
  placeSelectionTip,
  SELECTION_TIP_SLOT,
  selectionTip,
  type TipBox,
} from "./selection-tip.ts";

/** A box from `left` to `right` across and `top` to `bottom` down. */
const box = (
  left: number,
  top: number,
  right: number,
  bottom: number,
): TipBox => ({ left, top, right, bottom });

/** An editor frame 400 wide and 300 tall, 100 down and 50 across the page. */
const FRAME = box(50, 100, 450, 400);

/** The text's visible part, the left 300 of {@link FRAME}, the margin beside. */
const TEXT = box(50, 100, 350, 400);

/** How far each line of {@link LINES} is drawn below the top of the page. */
const LINE_HEIGHT = 20;

/** Five lines, `line 1` to `line 5`. */
const LINES = Array.from({ length: 5 }, (_, at) => `line ${at + 1}`).join(
  "\n",
);

/** What {@link openTip} sets up. */
interface OpenTip {
  view: EditorView;

  /** Stands for the editor element, whose `selection` slot the tip shows. */
  host: HTMLElement;

  tip: HTMLElement;

  /** The child given to the `selection` slot. */
  button: HTMLButtonElement;
}

/** Every view {@link openTip} has opened and not yet destroyed. */
const openViews: EditorView[] = [];

/** Gives `element` the box `box`, as a browser would lay it out. */
function lay(element: Element, box: TipBox): void {
  Object.defineProperty(element, "getBoundingClientRect", {
    configurable: true,
    value: () =>
      DOMRect.fromRect({
        x: box.left,
        y: box.top,
        width: box.right - box.left,
        height: box.bottom - box.top,
      }),
  });
}

/**
 * A view of {@link LINES} in the frame {@link FRAME}, its text drawn in
 * {@link TEXT}, with a tip 80 wide whose slot holds one button. The view and
 * the tip sit in the shadow tree of a host, as they do in the editor, and
 * each character of a line ends 10 further right than the one before it.
 */
function openTip(): OpenTip {
  const host = document.createElement("div");
  document.body.append(host);
  const root = host.attachShadow({ mode: "open" });
  const frame = document.createElement("div");
  const tip = document.createElement("div");
  const slot = document.createElement("slot");
  slot.name = SELECTION_TIP_SLOT;
  tip.append(slot);
  root.append(frame);
  const view = new EditorView({
    state: EditorState.create({
      doc: LINES,
      extensions: selectionTip({ frame, tip, slot }),
    }),
    parent: frame,
  });
  frame.append(tip);
  openViews.push(view);
  lay(frame, FRAME);
  lay(view.scrollDOM, TEXT);
  Object.defineProperty(tip, "offsetWidth", { configurable: true, value: 80 });
  Object.defineProperty(view, "coordsAtPos", {
    configurable: true,
    value: (pos: number) => {
      const line = view.state.doc.lineAt(pos);
      const top = FRAME.top + (line.number - 1) * LINE_HEIGHT;
      const right = TEXT.left + (pos - line.from) * 10;
      return { top, bottom: top + LINE_HEIGHT, left: right - 10, right };
    },
  });
  const button = document.createElement("button");
  button.slot = SELECTION_TIP_SLOT;
  host.append(button);
  return { view, host, tip, button };
}

/** Selects from `anchor` to `head` in `view`. */
function select(view: EditorView, anchor: number, head = anchor): void {
  view.dispatch({ selection: { anchor, head } });
}

/** A press of the main pointer button, or of `button`, as one bubbles. */
const press = (type: string, button = 0) =>
  new PointerEvent(type, { bubbles: true, composed: true, button });

/** Where the tip is shown, or `undefined` while it is hidden. */
const shownAt = (tip: HTMLElement) =>
  tip.hasAttribute("data-shown")
    ? { top: tip.style.top, left: tip.style.left }
    : undefined;

describe("selection-tip", () => {
  afterEach(() => {
    for (const view of openViews.splice(0)) view.destroy();
    window.document.body.replaceChildren();
  });

  describe("placeSelectionTip()", () => {
    it("returns a place 6 below the end of the selection, with its left edge where the selection ends", () => {
      expect(placeSelectionTip(box(140, 180, 150, 200), FRAME, FRAME, 80))
        .toEqual({ top: 106, left: 100 });
    });

    it("returns a left edge 8 inside the visible text's right side for a tip that would pass it", () => {
      expect(placeSelectionTip(box(320, 180, 330, 200), FRAME, TEXT, 80))
        .toEqual({ top: 106, left: 212 });
    });

    it("returns a left edge 8 inside the visible text's left side for a tip wider than the room beside it", () => {
      expect(placeSelectionTip(box(50, 180, 55, 200), FRAME, TEXT, 600))
        .toEqual({ top: 106, left: 8 });
    });

    it("returns `undefined` for a selection ending left of the visible text", () => {
      expect(placeSelectionTip(box(20, 180, 30, 200), FRAME, TEXT, 80))
        .toBeUndefined();
    });

    it("returns `undefined` for a selection ending right of the visible text", () => {
      expect(placeSelectionTip(box(700, 180, 710, 200), FRAME, TEXT, 80))
        .toBeUndefined();
    });

    it("returns `undefined` for a selection ending above the visible text", () => {
      expect(
        placeSelectionTip(
          box(140, 60, 150, 80),
          FRAME,
          box(50, 100, 450, 400),
          80,
        ),
      ).toBeUndefined();
    });

    it("returns `undefined` for a selection ending below the visible text", () => {
      expect(
        placeSelectionTip(
          box(140, 400, 150, 420),
          FRAME,
          box(50, 100, 450, 400),
          80,
        ),
      ).toBeUndefined();
    });
  });

  describe("selectionTip()", () => {
    it("shows the slot's child 6 below the end of a selection while the editor has focus", async () => {
      const { view, tip } = openTip();
      view.focus();
      select(view, 0, 4);
      await settle();

      expect(shownAt(tip)).toEqual({ top: "26px", left: "40px" });
    });

    it("hides the tip once the selection holds no text", async () => {
      const { view, tip } = openTip();
      view.focus();
      select(view, 0, 4);
      await settle();
      select(view, 4);
      await settle();

      expect(shownAt(tip)).toBeUndefined();
    });

    it("hides the tip while the editor and the tip have no focus", async () => {
      const { view, tip } = openTip();
      select(view, 0, 4);
      await settle();

      expect(shownAt(tip)).toBeUndefined();
    });

    it("hides the tip while a pointer pressed in the text is down, and shows it once the pointer is up", async () => {
      const { view, tip } = openTip();
      view.focus();
      view.contentDOM.dispatchEvent(press("pointerdown"));
      select(view, 0, 4);
      await settle();
      expect(shownAt(tip)).toBeUndefined();

      document.dispatchEvent(press("pointerup"));
      await settle();
      expect(shownAt(tip)).toEqual({ top: "26px", left: "40px" });
    });

    it("keeps the tip shown through a pointer release with no press under way", async () => {
      const { view, tip } = openTip();
      view.focus();
      select(view, 0, 4);
      await settle();
      document.dispatchEvent(press("pointerup"));
      await settle();

      expect(shownAt(tip)).toEqual({ top: "26px", left: "40px" });
    });

    it("hides the tip while the view draws no box for the end of the selection", async () => {
      const { view, tip } = openTip();
      Object.defineProperty(view, "coordsAtPos", {
        configurable: true,
        value: () => null,
      });
      view.focus();
      select(view, 0, 4);
      await settle();

      expect(shownAt(tip)).toBeUndefined();
    });

    it("shows the tip through a press in the text with a button other than the main one", async () => {
      const { view, tip } = openTip();
      view.focus();
      view.contentDOM.dispatchEvent(press("pointerdown", 2));
      select(view, 0, 4);
      await settle();

      expect(shownAt(tip)).toEqual({ top: "26px", left: "40px" });
    });

    it("keeps the tip shown while a press on it is under way after the focus leaves the editor, and hides it once the press ends", async () => {
      // The press goes to the tip itself: happy-dom does not carry an event
      // from a slotted child up through its slot, as a browser does.
      // `selection-tip.browser.test.ts` presses the child.

      const { view, tip } = openTip();
      view.focus();
      select(view, 0, 4);
      await settle();

      tip.dispatchEvent(press("pointerdown"));
      view.contentDOM.blur();
      await settle();
      expect(shownAt(tip)).toEqual({ top: "26px", left: "40px" });

      document.dispatchEvent(press("pointercancel"));
      await settle();
      expect(shownAt(tip)).toBeUndefined();
    });

    it("hides the tip once the slot has no child", async () => {
      const { view, tip, button } = openTip();
      view.focus();
      select(view, 0, 4);
      await settle();
      button.remove();
      await settle();

      expect(shownAt(tip)).toBeUndefined();
    });

    it("hides the tip when the view is destroyed", async () => {
      const { view, tip } = openTip();
      view.focus();
      select(view, 0, 4);
      await settle();
      openViews.splice(openViews.indexOf(view), 1);
      view.destroy();

      expect(shownAt(tip)).toBeUndefined();
    });
  });
});
