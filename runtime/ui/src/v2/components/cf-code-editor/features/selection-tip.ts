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
 * Places a tip `tipWidth` wide just below `end`, the box of the selection's
 * last character, as an offset from `frame`, the tip's containing block. Its
 * left edge is where the selection ends, moved left as far as it needs to
 * keep {@link TIP_INSET} inside `visible`, the part of the text the view
 * shows, and no further left than that inset from `visible`'s left side, so
 * the tip covers neither the margin beside the text nor anything past it.
 * Returns `undefined` where the end of the selection lies outside `visible`,
 * scrolled away in either direction.
 */
export function placeSelectionTip(
  end: TipBox,
  frame: TipBox,
  visible: TipBox,
  tipWidth: number,
): TipPlacement | undefined {
  if (
    end.bottom <= visible.top || end.top >= visible.bottom ||
    end.right < visible.left || end.left > visible.right
  ) {
    return undefined;
  }
  const leftmost = visible.left - frame.left + TIP_INSET;
  const widest = visible.right - frame.left - tipWidth - TIP_INSET;
  return {
    top: end.bottom - frame.top + TIP_GAP,
    left: Math.max(leftmost, Math.min(end.right - frame.left, widest)),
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
 * has focus or a press on the tip is under way, and no pointer pressed in the
 * text is still down, and places it whenever the selection, the text, its
 * layout, the tip's size, or the scroll position changes.
 */
class SelectionTip implements PluginValue {
  #view: EditorView;
  #elements: SelectionTipElements;
  #pressed = false;
  #tipPressed = false;
  #sizes = new ResizeObserver(() => this.#schedule());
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
    if (!this.#pressed && !this.#tipPressed) return;
    this.#pressed = false;
    this.#tipPressed = false;
    this.#schedule();
  };

  // A press on the tip takes the focus out of the editor, as a press on any
  // button does, so what is typed next does not replace the selected text.
  // The press ends in the click that acts on the selection, so the tip stays
  // until then even where the focus leaves both the editor and the tip.
  #onTipPress = (event: PointerEvent) => {
    if (event.button === 0) this.#tipPressed = true;
  };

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
    tip.addEventListener("pointerdown", this.#onTipPress);
    tip.addEventListener("focusin", this.#schedule);
    tip.addEventListener("focusout", this.#schedule);
    slot.addEventListener("slotchange", this.#schedule);
    // A child can change its width with no change to the slot, which moves
    // where the tip has to stop at the text's right side.
    this.#sizes.observe(tip);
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
    tip.removeEventListener("pointerdown", this.#onTipPress);
    tip.removeEventListener("focusin", this.#schedule);
    tip.removeEventListener("focusout", this.#schedule);
    slot.removeEventListener("slotchange", this.#schedule);
    this.#sizes.disconnect();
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
    // `:focus-within` sees focus inside a child's own shadow tree, and holds
    // where the editor sits in a shadow tree of its own, which retargets
    // `document.activeElement` to that tree's host.
    const focused = view.hasFocus || this.#tipPressed ||
      shown.some((element) => element.matches(":focus-within"));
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
