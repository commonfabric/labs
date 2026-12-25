/** Shared pointer state. Row handles are opaque values owned by the host. */

export type DragItem = string | Readonly<Record<string, unknown>>;

/** A drag event names the item that was bound when the gesture began. */
export function dragReference(item: DragItem) {
  return item;
}

/**
 * State information for an active drag operation.
 */
export interface DragState {
  /**
   * The row handle or cell being dragged, what the preview shows and what the drag's
   * other events name.
   */
  cell: DragItem;

  /**
   * The cell a drop delivers, where that is not `cell` and is still being
   * worked out when the drag starts. A drop waits for it, and delivers
   * nothing where it fails. Without it, a drop delivers `cell`.
   *
   * `cf-drag-source` sets it to what its bound cell resolves to when the
   * press begins, which can differ from `cell` read later: a `.map()` row's
   * bound cell reads whatever entry the list has moved into that row.
   */
  droppedCell?: Promise<DragItem>;

  /** Optional type identifier for filtering drop zones */
  type?: string;

  /** The source element that initiated the drag */
  sourceElement: HTMLElement;

  /** The preview element being shown during drag */
  preview: HTMLElement;

  /** Optional cleanup function to call when drag ends */
  previewCleanup?: () => void;

  /** Current pointer X position (updated during drag) */
  pointerX: number;

  /** Current pointer Y position (updated during drag) */
  pointerY: number;
}

/**
 * Callback function invoked when drag state changes.
 * Receives the new drag state, or null when drag ends.
 */
export type DragListener = (state: DragState | null) => void;

//
// Module-level singleton state
//

let currentDrag: DragState | null = null;
const listeners: Set<DragListener> = new Set();

/**
 * Begin a drag operation with the given state.
 * Notifies all subscribers of the new drag state.
 *
 * @param state - The drag state to set
 */
export function startDrag(state: DragState): void {
  currentDrag = state;
  notifyListeners(state);
}

/**
 * End the current drag operation.
 * If the person let go, first notifies the listeners of the end with the final
 * state, so that drop zones can emit drop events. Then cleans up the preview
 * element and notifies with null.
 *
 * @param dropped - Whether the person let go. A canceled drag drops nothing.
 */
export function endDrag(dropped = true): void {
  if (!currentDrag) {
    return;
  }

  // Store reference before clearing
  const finalState = currentDrag;

  // Notify listeners that drag is ending (with isEnding flag)
  // Drop zones use this to emit cf-drop if pointer is over them
  if (dropped) notifyListenersOfEnd(finalState);

  // Call cleanup function if provided
  if (finalState.previewCleanup) {
    finalState.previewCleanup();
  }

  // Remove preview element from DOM
  if (finalState.preview.parentNode) {
    finalState.preview.parentNode.removeChild(finalState.preview);
  }

  // Clear state
  currentDrag = null;

  // Notify all subscribers that drag has ended
  notifyListeners(null);
}

/** A callback run when a drag is ending, before cleanup. */
type DragEndListener = (state: DragState) => void;

/** The registered such callbacks; drop zones use them to emit drop events. */
const endListeners: Set<DragEndListener> = new Set();

/**
 * Subscribe to drag end events.
 * Called with the final drag state BEFORE it's cleared.
 * Use this to emit drop events if the pointer is over your drop zone.
 *
 * @param listener - Callback invoked when drag ends
 * @returns Unsubscribe function
 */
export function subscribeToEndDrag(listener: DragEndListener): () => void {
  endListeners.add(listener);
  return () => {
    endListeners.delete(listener);
  };
}

/**
 * Internal helper to notify end listeners.
 */
function notifyListenersOfEnd(state: DragState): void {
  endListeners.forEach((listener) => {
    try {
      listener(state);
    } catch (error) {
      console.error("[drag-state] Error in drag end listener:", error);
    }
  });
}

/**
 * Get the current drag state.
 *
 * @returns The current drag state, or null if no drag is active
 */
export function getCurrentDrag(): DragState | null {
  return currentDrag;
}

/**
 * Check if a drag operation is currently active.
 *
 * @returns true if a drag is active, false otherwise
 */
export function isDragging(): boolean {
  return currentDrag !== null;
}

/**
 * Update the current pointer position during drag.
 * This is called by drag-source on pointermove to keep drop zones informed.
 *
 * @param x - Current pointer X position
 * @param y - Current pointer Y position
 */
export function updateDragPointer(x: number, y: number): void {
  if (!currentDrag) {
    return;
  }

  currentDrag.pointerX = x;
  currentDrag.pointerY = y;

  // Notify listeners of position update
  notifyListeners(currentDrag);
}

/**
 * Subscribe to drag state changes.
 * The listener will be called immediately with the current state,
 * and then on every state change.
 *
 * @param listener - Callback function to invoke on state changes
 * @returns Unsubscribe function to remove the listener
 */
export function subscribeToDrag(listener: DragListener): () => void {
  listeners.add(listener);

  // Call immediately with current state
  listener(currentDrag);

  // Return unsubscribe function
  return () => {
    listeners.delete(listener);
  };
}

/**
 * Swallows the `click` a browser dispatches when the pointer that ended a drag
 * of `element` is released over it, so that dragging does not also activate
 * what the drag started on. The next `pointerdown` on `element` ends the
 * suppression when no such click comes, as when the pointer was released over
 * something else.
 */
export function suppressClickAfterDrag(element: HTMLElement): void {
  const swallow = (event: Event) => {
    event.stopPropagation();
    event.preventDefault();
    end();
  };
  const end = () => {
    element.removeEventListener("click", swallow, true);
    element.removeEventListener("pointerdown", end, true);
  };
  element.addEventListener("click", swallow, true);
  element.addEventListener("pointerdown", end, true);
}

/** A drag preview element and, when it renders a piece, its teardown. */
export interface DragPreview {
  /** The preview element (not yet added to the DOM). */
  preview: HTMLElement;

  /** Stops the preview's render; pass as {@link DragState.previewCleanup}. */
  cleanup?: () => void;
}

/**
 * Internal helper to notify all listeners of state change.
 */
function notifyListeners(state: DragState | null): void {
  listeners.forEach((listener) => {
    try {
      listener(state);
    } catch (error) {
      console.error("[drag-state] Error in drag listener:", error);
    }
  });
}
