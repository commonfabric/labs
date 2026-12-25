/** Limits how long views that were left stay open for typed text. */

/**
 * How long a view that was left keeps its session open for typed text, and how
 * many such views a document keeps. Text that is still unsaved then stays in
 * the tab, and the next page of its space sends it.
 */
const leaveMs = 10_000, maxLeaving = 4;

/** Ends the wait of each view that was left, the oldest first. */
const leaving = new Set<() => void>();

/** Waits until the text of a view is saved, but no longer than allowed. */
export function untilSaved(saved: Promise<void>): Promise<void> {
  const { promise, resolve } = Promise.withResolvers<void>();
  const end = () => {
    clearTimeout(timer);
    leaving.delete(end);
    resolve();
  };
  const timer = setTimeout(end, leaveMs);
  const [oldest] = leaving;
  if (leaving.size >= maxLeaving) oldest!();
  leaving.add(end);
  saved.then(end);
  return promise;
}
