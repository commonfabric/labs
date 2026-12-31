/** Shared cf-drag-source rendering with scalar bindings for row hosts. */

import { css, html, type PropertyValues } from "lit";
import { property } from "lit/decorators.js";

import { BaseElement } from "../../core/base-element.ts";
import {
  type DragItem,
  dragReference,
  endDrag,
  startDrag,
  updateDragPointer,
} from "../../core/drag-channel.ts";

/** How long a finger rests on the source before it drags instead of scrolling. */
const HOLD_MS = 300;

/** How far a pointer moves before it drags, or before a finger scrolls. */
const THRESHOLD_PX = 5;

/**
 * CFDragSource - Wraps draggable content and initiates drag operations
 *
 * This component makes any content draggable and manages the drag lifecycle.
 * A finger rests on the content for a moment first, so that a list of sources
 * still scrolls. A drag that the browser cancels drops nothing.
 *
 * @element cf-drag-source
 *
 * @property {CellHandle} cell - Required: the cell being dragged
 * @property {string} type - Optional: type identifier for filtering drop zones
 * @property {boolean} disabled - Disable dragging
 *
 * @fires cf-drag-start - Fired when drag starts with { cell: SigilLink }
 * @fires cf-drag-end - Fired when drag ends with { cell: SigilLink }
 *
 * What a drop delivers is the cell that `cell` resolves to when the press
 * begins, which a drop zone waits for. `cell` itself is what the preview
 * shows and what `cf-drag-start` and `cf-drag-end` name. Resolving at any
 * other time would drop a stale row: a `.map()` row keeps its `cell` while
 * the list moves another entry into that row, and a resolution through an
 * inline list entry names that entry's content as it was. Where that
 * resolution fails, a drop delivers nothing.
 *
 * Each detail carries the dragged cell's link rather than its `CellHandle`,
 * so that the detail is a `FabricValue` and can cross to a handler in the
 * worker; `cf-drop-zone` says the same of its events.
 *
 * @slot - Default slot for draggable content
 *
 * @example
 * <cf-drag-source .cell=${myCellHandle} type="item">
 *   <div>Drag me!</div>
 * </cf-drag-source>
 */
export class RowCFDragSource extends BaseElement {
  static override styles = [
    BaseElement.baseStyles,
    css`
      :host {
        display: block;
      }

      :host([disabled]) {
        opacity: 0.5;
        cursor: not-allowed;
      }

      :host(:not([disabled])) .drag-body {
        cursor: grab;
      }

      :host(:not([disabled])) .drag-body.dragging {
        cursor: grabbing;
        opacity: 0.5;
      }

      @media (pointer: coarse) {
        /* A long press would otherwise select the text. */
        :host(:not([disabled])) .drag-body {
          -webkit-touch-callout: none;
          -webkit-user-select: none;
          user-select: none;
        }
      }
    `,
  ];

  @property({ attribute: false })
  accessor cell: DragItem | undefined = undefined;

  @property({ type: String })
  accessor type: string | undefined = undefined;

  @property({ type: Boolean, reflect: true })
  accessor disabled: boolean | undefined = undefined;

  /** The cell being dragged, from the start of a drag until it ends. */
  #draggedCell: DragItem | undefined;
  /** What `cell` resolved to when the press under way began. */
  #pressedCell: Promise<DragItem> | undefined;
  private _isTracking = false;
  private _startX = 0;
  private _startY = 0;
  private _pointerId?: number;

  /** Runs while a finger rests on the source and does not drag yet. */
  #hold: ReturnType<typeof setTimeout> | undefined;

  /** Whether the pointer moved after the drag began. */
  #moved = false;

  private _preview?: HTMLElement;
  private _boundPointerMove = this._handlePointerMove.bind(this);
  private _boundPointerUp = this._handlePointerUp.bind(this);

  constructor() {
    super();
    // The browser scrolls with a finger unless the page prevents it here.
    const keep = (event: Event) => {
      if (this.#draggedCell && event.cancelable) event.preventDefault();
    };
    this.addEventListener("touchmove", keep, { passive: false });
    this.addEventListener("contextmenu", keep);
  }

  override disconnectedCallback() {
    super.disconnectedCallback();
    // A press removed before it became a drag starts none. A drag under way
    // runs on until release, as a list reordering mid-drag removes and
    // re-adds its source, and ending the drag here would drop it at once.
    if (!this.#draggedCell) this.#stopTracking();
  }

  protected override willUpdate(changedProperties: PropertyValues) {
    super.willUpdate(changedProperties);
    // A press that has not yet become a drag drops what the cell bound now
    // resolves to.
    if (
      changedProperties.has("cell") && this.cell && this._isTracking &&
      !this.#draggedCell
    ) {
      this.#resolvePress(this.cell);
    }
  }

  private _handlePointerDown(e: PointerEvent) {
    if (
      this.disabled || !this.cell || (e.pointerType === "touch" && !e.isPrimary)
    ) {
      return;
    }

    // Skip if clicking on interactive elements
    const target = e.target as HTMLElement;
    if (this._isInteractiveElement(target)) {
      return;
    }

    if (this._isTracking) {
      // The first of two fingers stays the one that drags.
      if (e.pointerId !== this._pointerId) return;
      this.#stopTracking();
    }

    // Don't preventDefault or setPointerCapture here - wait until we confirm
    // it's a drag. This allows clicks to work on non-interactive content.

    // Store initial position
    this._startX = e.clientX;
    this._startY = e.clientY;
    this._pointerId = e.pointerId;
    this._isTracking = true;
    this.#moved = false;
    this.#resolvePress(this.cell);
    if (e.pointerType === "touch") {
      this.#hold = setTimeout(() => {
        this.#hold = undefined;
        this.#beginDrag(e);
      }, HOLD_MS);
    }

    // Add document-level listeners for move and up
    document.addEventListener("pointermove", this._boundPointerMove);
    document.addEventListener("pointerup", this._boundPointerUp);
    document.addEventListener("pointercancel", this._boundPointerUp);
  }

  private _handlePointerMove(e: PointerEvent) {
    // Ignore events from other pointers (multi-touch, secondary mouse buttons)
    if (!this.cell || !this._isTracking || e.pointerId !== this._pointerId) {
      return;
    }

    const deltaX = e.clientX - this._startX;
    const deltaY = e.clientY - this._startY;
    const distance = Math.sqrt(deltaX * deltaX + deltaY * deltaY);

    if (distance > THRESHOLD_PX) {
      if (this.#hold !== undefined) {
        // The finger scrolls the page.
        this.#stopTracking();
        return;
      }
      this.#moved = true;
      if (!this.#draggedCell) this.#beginDrag(e);
    }

    // Update preview position and notify drop zones if dragging
    if (this.#draggedCell && this._preview) {
      this._preview.style.left = `${e.clientX + 10}px`;
      this._preview.style.top = `${e.clientY + 10}px`;
      // Update drag state so drop zones can check intersection
      updateDragPointer(e.clientX, e.clientY);
    }
  }

  private _handlePointerUp(e: PointerEvent) {
    // Ignore events from other pointers (multi-touch releases shouldn't cancel drag)
    if (e.pointerId !== this._pointerId) {
      return;
    }

    const drop = e.type === "pointerup" && this.#moved;
    if (drop && this.#draggedCell) updateDragPointer(e.clientX, e.clientY);
    this.#stopTracking(drop);
  }

  #beginDrag(e: PointerEvent): void {
    if (!this.cell || this.disabled) {
      this.#stopTracking();
      return;
    }
    this.#draggedCell = this.cell;
    this._startDrag(e, this.#draggedCell, this.#pressedCell);
  }

  /**
   * Stops following the pointer pressed on the source, ending the drag it
   * started, if any. Drop zones detect a drop themselves, from the drag state,
   * if the person let go of it.
   */
  #stopTracking(dropped = false): void {
    clearTimeout(this.#hold);
    this.#hold = undefined;
    document.removeEventListener("pointermove", this._boundPointerMove);
    document.removeEventListener("pointerup", this._boundPointerUp);
    document.removeEventListener("pointercancel", this._boundPointerUp);

    if (this.#draggedCell) this._endDrag(this.#draggedCell, dropped);

    this.#draggedCell = undefined;
    this.#pressedCell = undefined;
    this._isTracking = false;
    this._pointerId = undefined;
  }

  /** Starts resolving `cell` for the press under way. */
  #resolvePress(cell: DragItem): void {
    this.#pressedCell = Promise.resolve(cell);
  }

  private _isInteractiveElement(element: HTMLElement): boolean {
    // Check if element or any ancestor (up to this component) is interactive.
    // This ensures clicks on descendants of buttons/links work correctly.
    const interactiveSelector =
      "input, button, select, textarea, a, [role='button']";
    const interactive = element.closest(interactiveSelector);
    return interactive !== null && this.contains(interactive);
  }

  private _startDrag(
    e: PointerEvent,
    cell: DragItem,
    droppedCell: Promise<DragItem> | undefined,
  ) {
    // Now that we're actually dragging, capture the pointer and add dragging class
    const body = this.shadowRoot?.querySelector(".drag-body") as HTMLElement;
    if (body) {
      if (this._pointerId !== undefined) {
        body.setPointerCapture(this._pointerId);
      }
      body.classList.add("dragging");
    }

    const preview = document.createElement("div");
    preview.textContent = this.type ?? "";
    preview.style.cssText = "position:fixed;pointer-events:none;z-index:10000";
    this._preview = preview;
    document.body.appendChild(this._preview);

    // Position preview near cursor
    this._preview.style.left = `${e.clientX + 10}px`;
    this._preview.style.top = `${e.clientY + 10}px`;

    // Start drag in drag state
    startDrag({
      cell,
      droppedCell,
      type: this.type,
      sourceElement: this,
      preview: this._preview,
      pointerX: e.clientX,
      pointerY: e.clientY,
    });

    // Emit drag start event
    this.emit("cf-drag-start", { cell: dragReference(cell) });
  }

  private _endDrag(cell: DragItem, dropped: boolean) {
    // Remove dragging class
    this.shadowRoot?.querySelector(".drag-body")?.classList.remove("dragging");

    // End drag in drag state (this will clean up preview)
    // Drop zones handle their own detection and emit cf-drop events
    endDrag(dropped);

    // Emit drag end event
    this.emit("cf-drag-end", { cell: dragReference(cell) });

    this._preview = undefined;
  }

  override render() {
    return html`
      <div class="drag-body" @pointerdown="${this._handlePointerDown}">
        <slot></slot>
      </div>
    `;
  }
}

declare global {
  interface HTMLElementTagNameMap {
    "cf-drag-source": RowCFDragSource;
  }
}
