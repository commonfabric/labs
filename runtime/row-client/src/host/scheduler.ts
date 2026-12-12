/** Browser scheduling and the host-owned clock. */

/** Provides the time supplied to the row core and used for retry deadlines. */
export interface Clock {
  /** Returns current time in milliseconds. */
  now(): number;
}

/** Schedules future work and returns functions that cancel it. */
export interface FrameScheduler {
  /** Schedules work at the next animation frame. */
  requestFrame(callback: () => void): () => void;

  /** Schedules work after a server-requested retry delay. */
  delay(callback: () => void, delayMs: number): () => void;
}

/** The browser clock for core entry points. */
export const browserClock: Clock = { now: () => Date.now() };

/** Scheduling through browser animation frames and timers. */
export const browserFrameScheduler: FrameScheduler = {
  requestFrame(callback) {
    const id = requestAnimationFrame(callback);
    return () => cancelAnimationFrame(id);
  },
  delay(callback, delayMs) {
    const id = setTimeout(callback, Math.min(delayMs, 0x7fff_ffff));
    return () => clearTimeout(id);
  },
};
