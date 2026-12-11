/** Value and gesture contracts shared by Common UI hosts. */

/** The message shown when a host has refused a read. */
export const CFC_POLICY_PLACEHOLDER_TEXT = "Content hidden by policy";

/** A subscription update that clears a component's draft and pending write. */
export type ValueChange = "reset";

/** A host value and its update stream. Components own editing and timing. */
export interface ValueHandle<T> {
  read(): T;
  write(value: T): void;
  reset(): void;
  subscribe(change: (kind?: ValueChange) => void): () => void;
}

/** The value services used by controlled form fields. */
export interface ValueController<T> {
  getValue(): T;
  setValue(value: T): void;

  /** Completes a pending write before a following read or commit. */
  flush?(): void;
}

/** The receiving side of a component gesture. The host admits its effect. */
export interface EventHandle<T> {
  send(detail: T): void;
}

/** Dispatches the bubbling, composed event shared by both renderers. */
export function emitComponentEvent<T>(
  target: EventTarget,
  name: string,
  detail?: T,
  options?: EventInit,
): boolean {
  return target.dispatchEvent(
    new CustomEvent(name, {
      detail,
      bubbles: true,
      composed: true,
      ...options,
    }),
  );
}

/** Connects the target's own custom event to a host-provided gesture handle. */
export function bindComponentEvent<T>(
  target: EventTarget,
  name: string,
  handle: EventHandle<T>,
): () => void {
  const listener = (event: Event) => {
    if (event.composedPath()[0] === target && event instanceof CustomEvent) {
      handle.send(event.detail);
    }
  };
  target.addEventListener(name, listener);
  return () => target.removeEventListener(name, listener);
}
