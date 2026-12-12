/** Connects registered controls to scalar values and gestures in a row view. */

import type { ComponentBindingRegistry, DomElement } from "../render/mod.ts";

/** A destination for a gesture's payload. */
export interface EventHandle<E> {
  /** Delivers one gesture to its bound event. */
  send(event: E): void;
}

/** An instance-local property destination owned by the renderer. */
export interface ValueHandle<T> {
  /** Applies the core value, using the component's reset for absence. */
  write(value: T | undefined): void;

  /** Removes listeners and discards any deferred write. */
  dispose(): void;
}

/** The part of an editor a binding can synchronize. */
type FindEditor = (tag: "input" | "textarea") => { value: string } | null;

/** The editing surface exposed by a text component. */
interface TextControl extends DomElement {
  /** Open shadow tree of a registered control. */
  readonly shadowRoot?: { querySelector: FindEditor } | null;

  /** Light DOM fallback for hosts without a shadow tree. */
  querySelector?: FindEditor;
}

/** Finds the current editor after a component render. */
function editor(element: TextControl) {
  const tag = element.localName === "cf-input" ? "input" : "textarea";
  return element.shadowRoot?.querySelector(tag) ?? element.querySelector?.(tag);
}

/** Reads a data property without invoking accessors in an event payload. */
function detail(event: Event, name: string): unknown {
  if (!(event instanceof CustomEvent) || event.detail == null) return;
  return Object.getOwnPropertyDescriptor(event.detail, name)?.value;
}

/** Uses the live editor for submit when the component buffers changes. */
function text(element: TextControl, event: Event): string {
  const value = detail(event, "value");
  const inner = editor(element);
  if (event.type === "cf-submit" && inner) return inner.value;
  if (typeof value === "string") return value;
  return inner?.value ?? Reflect.get(element, "value") ?? "";
}

/**
 * Binds a `cf-input` or `cf-textarea`. Listening to one component event
 * preserves its timing strategy and ignores the native event of the same
 * gesture. A template may select immediate edits with `cf-input`.
 */
export function bindTextField(
  element: TextControl,
  edit?: EventHandle<string>,
  submit?: EventHandle<string>,
  eventType: "cf-input" | "cf-change" = "cf-input",
): ValueHandle<string> {
  let composing = false;
  let deferred: string | undefined;
  let composed: string | undefined;
  const write = (value = "") => {
    if (typeof value !== "string") throw new TypeError("Expected text");
    if (composing) {
      deferred = value;
      return;
    }
    Reflect.set(element, "value", value);
    const inner = editor(element);
    if (inner && inner.value !== value) inner.value = value;
  };
  const start = () => {
    composing = true;
    composed = undefined;
  };
  const end = () => {
    composing = false;
    const pending = deferred;
    deferred = undefined;
    if (pending !== undefined) write(pending);
    else if (composed !== undefined) {
      const value = editor(element)?.value ?? composed;
      if (edit) edit.send(value);
      else if (element instanceof EventTarget) {
        // The renderer suppressed the edits inside the composition. Deliver
        // the completed text through the template's existing listener.
        element.dispatchEvent(
          new CustomEvent(eventType, { detail: { value } }),
        );
      }
    }
    composed = undefined;
  };
  const change = (event: Event) => {
    if (composing) composed = text(element, event);
    else edit?.send(text(element, event));
  };
  const send = (event: Event) => {
    if (composing) {
      event.preventDefault();
      return;
    }
    const value = text(element, event);
    if (submit) {
      submit.send(value);
      return;
    }
    const payload = detail(event, "value");
    if (
      event instanceof CustomEvent && event.target === event.currentTarget &&
      typeof payload === "string" && payload !== value
    ) {
      // Compiled payload arguments read the component's own detail directly.
      // A debounced editor can be ahead of that value when Enter arrives.
      if (!Reflect.set(event.detail, "value", value)) {
        event.stopImmediatePropagation();
      }
    }
  };
  element.addEventListener("compositionstart", start);
  element.addEventListener("compositionend", end);
  element.addEventListener(eventType, change);
  element.addEventListener("cf-submit", send);
  return {
    write,
    dispose() {
      element.removeEventListener("compositionstart", start);
      element.removeEventListener("compositionend", end);
      element.removeEventListener(eventType, change);
      element.removeEventListener("cf-submit", send);
      deferred = undefined;
    },
  };
}

/** Binds a component property and its single semantic event. */
function control<T>(
  element: DomElement,
  name: string,
  reset: T,
  change?: EventListener,
  type = "cf-change",
): ValueHandle<T> {
  if (change) element.addEventListener(type, change);
  return {
    write(value = reset) {
      Reflect.set(element, name, value);
    },
    dispose() {
      if (change) element.removeEventListener(type, change);
    },
  };
}

/** Binds `cf-button` activation and its disabled state. */
export function bindButton(element: DomElement, click?: EventHandle<Event>) {
  return control(
    element,
    "disabled",
    false,
    click && ((e) => click.send(e)),
    "click",
  );
}

/** Binds the boolean state of a `cf-checkbox`. */
export function bindCheckbox(
  element: DomElement,
  change?: EventHandle<boolean>,
) {
  return control(
    element,
    "checked",
    false,
    change && ((event) => {
      const checked = detail(event, "checked");
      if (typeof checked === "boolean") change.send(checked);
    }),
  );
}

/** Binds a single string selection on a `cf-select`. */
export function bindSelect(element: DomElement, change?: EventHandle<string>) {
  return control(
    element,
    "value",
    "",
    change && ((event) => {
      const value = detail(event, "value");
      if (typeof value === "string") change.send(value);
    }),
  );
}

/**
 * Property and event reads for compiled templates. The renderer owns the
 * template's event listeners and disposes each returned value handle.
 */
export const componentBindings: ComponentBindingRegistry = {
  bindProperty(element, property) {
    switch (element.localName) {
      case "cf-input":
      case "cf-textarea":
        if (property === "value") return bindTextField(element);
        break;
      case "cf-select":
        if (property === "value") return bindSelect(element);
        break;
      case "cf-checkbox":
        if (property === "checked") return bindCheckbox(element);
        break;
      case "cf-button":
        if (property === "disabled") return bindButton(element);
    }
  },
  readHandle(element, event, name) {
    const tag = element.localName;
    if (name === "value" && (tag === "cf-input" || tag === "cf-textarea")) {
      return { handled: true, value: text(element, event) };
    }
    const value = detail(event, name);
    if (
      (name === "checked" && tag === "cf-checkbox" &&
        typeof value === "boolean") ||
      (name === "value" && tag === "cf-select" && typeof value === "string")
    ) {
      return { handled: true, value };
    }
    return { handled: false };
  },
};
