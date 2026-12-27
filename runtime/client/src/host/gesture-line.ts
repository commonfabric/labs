/** Keeps gestures in order while one of them waits for an answer. */

/** One gesture that is about to enter the core. */
export interface Gesture {
  /** Enters the core, or keeps its place in the line. */
  readonly run: () => void | Promise<void>;

  /** Whether an answer that is on its way still decides about the gesture. */
  readonly waits?: () => boolean;
}

/**
 * The gestures from the first one that waits, in the order the person made
 * them. A later gesture can depend on what the first one does, so it does not
 * overtake it.
 */
export class GestureLine {
  #waiting: Gesture[] = [];

  /** Returns whether the gesture has to wait, and keeps it in that case. */
  keep(gesture: Gesture): boolean {
    if (!this.#waiting.length && !gesture.waits?.()) return false;
    this.#waiting.push(gesture);
    return true;
  }

  /** Returns every gesture of the line once the first no longer waits. */
  release(): readonly Gesture[] {
    const [first] = this.#waiting;
    if (!first || first.waits?.()) return [];
    const ready = this.#waiting;
    this.#waiting = [];
    return ready;
  }
}
