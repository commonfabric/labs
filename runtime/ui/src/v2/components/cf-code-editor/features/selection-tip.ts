/**
 * Shows the editor's `selection` slot at its main selection, just below where
 * the selected text ends. `../docs/selection-tip.md` describes when it shows.
 */

import type { Extension } from "@codemirror/state";
import {
  type EditorView,
  type PluginValue,
  ViewPlugin,
  type ViewUpdate,
} from "@codemirror/view";

/** The name of the slot whose children the editor shows at its selection. */
export const SELECTION_TIP_SLOT = "selection";

/** How far below the end of the selection the tip's top sits, in pixels. */
const TIP_GAP = 6;

/** How close to either side of its frame the tip may come, in pixels. */
const TIP_INSET = 8;

/** A box on the page, as `getBoundingClientRect()` reports one. */
export type TipBox = Pick<DOMRectReadOnly, "top" | "bottom" | "left" | "right">;

/** Where the tip's top left corner goes, in pixels from its frame's. */
export interface TipPlacement {
  top: number;
  left: number;
}

/**
 * Places a tip `tipWidth` wide in `frame`, just below `end`, the box of the
 * selection's last character: its left edge where the selection ends, moved
 * left as far as it needs to keep {@link TIP_INSET} inside the frame, and no
 * further left than that inset. Returns `undefined` where the end of the
 * selection lies outside `visible`, the part of the text the view shows.
 */
export function placeSelectionTip(
  end: TipBox,
  frame: TipBox,
  visible: TipBox,
  tipWidth: number,
): TipPlacement | undefined {
  if (end.bottom <= visible.top || end.top >= visible.bottom) {
    return undefined;
  }
  const widest = frame.right - frame.left - tipWidth - TIP_INSET;
  return {
    top: end.bottom - frame.top + TIP_GAP,
    left: Math.max(TIP_INSET, Math.min(end.right - frame.left, widest)),
  };
}

/** The elements the editor draws its selection tip with. */
export interface SelectionTipElements {
  /**
   * The element the tip is placed in, which holds the view and is the tip's
   * containing block.
   */
  frame: HTMLElement;

  /** The tip, in the editor's shadow root, holding {@link slot}. */
  tip: HTMLElement;

  /** The slot named {@link SELECTION_TIP_SLOT}. */
  slot: HTMLSlotElement;
}

/**
 * Shows the tip while the main selection holds text, the editor or the tip
 * has focus, and no pointer pressed in the text is still down, and places it
 * whenever the selection, the text, its layout, or the scroll position
 * changes.
 */
class SelectionTip implements PluginValue {
  #view: EditorView;
  #elements: SelectionTipElements;
  #pressed = false;
  #schedule = () => {
    this.#view.requestMeasure({
      key: this,
      read: () => this.#measure(),
      write: (placement) => this.#write(placement),
    });
  };
  #onPress = (event: PointerEvent) => {
    if (event.button !== 0) return;
    this.#pressed = true;
    this.#schedule();
  };
  #onRelease = () => {
    if (!this.#pressed) return;
    this.#pressed = false;
    this.#schedule();
  };

  // A press on the tip leaves the focus, and with it the selection, where it
  // is, so that what the tip does acts on the selection it was shown for.
  #keepFocus = (event: Event) => event.preventDefault();

  constructor(view: EditorView, elements: SelectionTipElements) {
    this.#view = view;
    this.#elements = elements;
    const { tip, slot } = elements;
    view.contentDOM.addEventListener("pointerdown", this.#onPress);
    // CodeMirror tells a change of focus a moment after it happens, and the
    // tip follows the focus as it moves.
    view.dom.addEventListener("focusin", this.#schedule);
    view.dom.addEventListener("focusout", this.#schedule);
    document.addEventListener("pointerup", this.#onRelease);
    document.addEventListener("pointercancel", this.#onRelease);
    view.scrollDOM.addEventListener("scroll", this.#schedule, {
      passive: true,
    });
    tip.addEventListener("pointerdown", this.#keepFocus);
    tip.addEventListener("mousedown", this.#keepFocus);
    tip.addEventListener("focusin", this.#schedule);
    tip.addEventListener("focusout", this.#schedule);
    slot.addEventListener("slotchange", this.#schedule);
    this.#schedule();
  }

  update(update: ViewUpdate): void {
    if (
      update.selectionSet || update.docChanged || update.focusChanged ||
      update.geometryChanged || update.viewportChanged
    ) {
      this.#schedule();
    }
  }

  destroy(): void {
    const view = this.#view;
    const { tip, slot } = this.#elements;
    view.contentDOM.removeEventListener("pointerdown", this.#onPress);
    view.dom.removeEventListener("focusin", this.#schedule);
    view.dom.removeEventListener("focusout", this.#schedule);
    document.removeEventListener("pointerup", this.#onRelease);
    document.removeEventListener("pointercancel", this.#onRelease);
    view.scrollDOM.removeEventListener("scroll", this.#schedule);
    tip.removeEventListener("pointerdown", this.#keepFocus);
    tip.removeEventListener("mousedown", this.#keepFocus);
    tip.removeEventListener("focusin", this.#schedule);
    tip.removeEventListener("focusout", this.#schedule);
    slot.removeEventListener("slotchange", this.#schedule);
    this.#write(undefined);
  }

  /**
   * Where the tip goes, or `undefined` while it is hidden. The tip is drawn
   * hidden rather than taken out of the layout, so its width is there to
   * read before it is first shown.
   */
  #measure(): TipPlacement | undefined {
    const view = this.#view;
    const { frame, tip, slot } = this.#elements;
    const shown = slot.assignedElements();
    const focused = view.hasFocus ||
      shown.some((element) => element.contains(document.activeElement));
    const { to, empty } = view.state.selection.main;
    if (empty || this.#pressed || !focused || shown.length === 0) {
      return undefined;
    }
    const end = view.coordsAtPos(to, -1);
    if (end === null) return undefined;
    return placeSelectionTip(
      end,
      frame.getBoundingClientRect(),
      view.scrollDOM.getBoundingClientRect(),
      tip.offsetWidth,
    );
  }

  /** Shows the tip at `placement`, or hides it where that is `undefined`. */
  #write(placement: TipPlacement | undefined): void {
    const { tip } = this.#elements;
    if (placement === undefined) {
      tip.removeAttribute("data-shown");
      return;
    }
    tip.setAttribute("data-shown", "");
    tip.style.top = `${Math.round(placement.top)}px`;
    tip.style.left = `${Math.round(placement.left)}px`;
  }
}

/**
 * Shows the children of the editor's {@link SELECTION_TIP_SLOT} slot just
 * below the end of the main selection, as {@link SelectionTip} decides.
 */
export function selectionTip(elements: SelectionTipElements): Extension {
  return ViewPlugin.define((view) => new SelectionTip(view, elements));
}
