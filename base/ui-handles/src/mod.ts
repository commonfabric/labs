/** Component bindings shared by renderers with different storage models. */

/** A component observes the current value and may offer edits to its owner. */
export interface ValueHandle<T> {
  /** Absence requests the component's empty state. */
  read(): T | undefined;

  /** Registers for subsequent changes and returns a cancellation function. */
  subscribe(listener: (value: T | undefined) => void): () => void;

  /** Offers an edit when the value is writable. */
  write?(value: T): void;

  /** Clears the value when the owner permits it. */
  reset?(): void;
}

// A custom event has no browser trust bit of its own. Keep its origin
// only during the component's synchronous dispatch to the renderer.
const forwarded = new WeakMap<Event, { origin: Event; host: EventTarget }>();
const consumed = new WeakSet<Event>();

/** Forwards one activation from a control's own click or keyboard listener. */
export function forwardActivation(
  host: EventTarget,
  source: Event,
  event: Event,
) {
  const original = forwarded.get(source)?.origin ?? source;
  if (
    original.isTrusted && original.eventPhase !== Event.NONE &&
    source.composedPath().includes(host) &&
    (original.type === "click" ||
      (original.type === "keydown" && original.cancelable &&
        "key" in original &&
        ["Enter", " ", "Spacebar"].includes(String(original.key)) &&
        "repeat" in original && !original.repeat &&
        "isComposing" in original && !original.isComposing))
  ) forwarded.set(event, { origin: original, host });
  try {
    host.dispatchEvent(event);
  } finally {
    forwarded.delete(event);
  }
}

/** A click can bubble through several bindings but approves only one action. */
export function takeActivation(event: Event) {
  const activation = forwarded.get(event);
  // A component can emit its own semantic event. Its bubbling click
  // cannot also identify a different control as the one activated.
  if (activation && activation.host !== event.currentTarget) return false;
  const origin = activation?.origin ??
    (event.type === "click" && event.isTrusted ? event : undefined);
  if (!origin || origin.eventPhase === Event.NONE || consumed.has(origin)) {
    return false;
  }
  // A native submitter can generate another trusted click for this key.
  // Cancel that default action before accepting the forwarded gesture.
  if (origin.type === "keydown") {
    origin.preventDefault();
    if (!origin.defaultPrevented) return false;
  }
  consumed.add(origin);
  return true;
}

/** A single destination for a gesture's payload. */
export interface EventHandle<E> {
  /** Delivers one gesture. */
  send(event: E): void;
}

/** Services scoped to one mounted component. */
export interface ComponentHostServices {
  /** Applies current and future values until the binding is removed. */
  follow<T>(
    source: ValueHandle<T>,
    apply: (value: T | undefined) => void,
  ): () => void;

  /** Routes a single semantic event to its declared destination. */
  listen<E>(
    type: string,
    target: EventHandle<E>,
    decode: (event: Event) => E,
  ): () => void;
}

/** Binds the host's event target without assuming a particular DOM wrapper. */
export function componentHost(
  element: Pick<EventTarget, "addEventListener" | "removeEventListener">,
): ComponentHostServices {
  return {
    follow(source, apply) {
      const stop = source.subscribe(apply);
      try {
        apply(source.read());
        return stop;
      } catch (error) {
        stop();
        throw error;
      }
    },
    listen(type, target, decode) {
      const listener = (event: Event) => target.send(decode(event));
      element.addEventListener(type, listener);
      return () => element.removeEventListener(type, listener);
    },
  };
}

/** The host services of a registered component, outside its template properties. */
export const services = Symbol("component host services");
