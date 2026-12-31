/** Connects registered controls to scalar values and gestures in a row view. */

import {
  type ComponentHostServices,
  type EventHandle,
  services,
  type ValueHandle,
} from "@commonfabric/ui-handles";

import type { ComponentBindingRegistry, DomElement } from "../render/mod.ts";
import { editorProperty } from "./collaborative.ts";
import { registerRowControls } from "./controls.ts";
import { registerTabs } from "./tabs.ts";

export type {
  ComponentHostServices,
  EventHandle,
  ValueHandle,
} from "@commonfabric/ui-handles";

/** A writable, instance-local core output and its listener lifetime. */
interface Binding<T> extends ValueHandle<T> {
  write(value: T | undefined): void;
  reset(): void;
  dispose(): void;
}

/** Supplies scalar deliveries, including explicit resets, to a kept control. */
function bindValue<T>(
  element: DomElement & { [services]?: ComponentHostServices },
  apply: (value: T | undefined) => void,
  release: () => void,
): Binding<T> {
  let initialized = false;
  let value: T | undefined;
  const listeners = new Set<(value: T | undefined) => void>();
  const binding: Binding<T> = {
    read: () => value,
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    write(next) {
      initialized = true;
      value = next;
      for (const listener of listeners) listener(next);
    },
    reset: () => binding.write(undefined),
    dispose() {
      cancel();
      listeners.clear();
      release();
    },
  };
  const host = element[services];
  const cancel = host
    ? host.follow(binding, (next) => {
      if (initialized) apply(next);
    })
    : binding.subscribe(apply);
  return binding;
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
): Binding<string> {
  let composing = false;
  let deferred: string | undefined;
  let composed: string | undefined;
  const write = (value = "") => {
    if (typeof value !== "string") throw new TypeError("Expected text");
    if (composing) {
      deferred = value;
      return;
    }
    // Invalidate buffered edits synchronously, before a blur can flush one.
    if (element instanceof EventTarget) {
      element.dispatchEvent(new Event("row-value-reset"));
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
        // the completed text through the template's existing listeners, in
        // the order of an ordinary edit.
        element.dispatchEvent(
          new CustomEvent(eventType, { detail: { value } }),
        );
        element.dispatchEvent(
          new Event("input", { bubbles: true, composed: true }),
        );
      }
    }
    composed = undefined;
  };
  const change = (event: Event) => {
    if (!Object.is(event.target, element)) return;
    if (composing) composed = text(element, event);
    else edit?.send(text(element, event));
  };
  const send = (event: Event) => {
    if (!Object.is(event.target, element)) return;
    if (composing) {
      event.preventDefault();
      return;
    }
    submit?.send(text(element, event));
  };
  element.addEventListener("compositionstart", start);
  element.addEventListener("compositionend", end);
  element.addEventListener(eventType, change);
  if (submit) element.addEventListener("cf-submit", send);
  return bindValue<string>(element, write, () => {
    element.removeEventListener("compositionstart", start);
    element.removeEventListener("compositionend", end);
    element.removeEventListener(eventType, change);
    if (submit) element.removeEventListener("cf-submit", send);
    deferred = undefined;
  });
}

/** Binds a component property and its single semantic event. */
function control<T>(
  element: DomElement,
  name: string,
  reset: T,
  change?: EventListener,
  type = "cf-change",
): Binding<T> {
  if (change) element.addEventListener(type, change);
  return bindValue<T>(element, (value = reset) => {
    Reflect.set(element, name, value);
  }, () => {
    if (change) element.removeEventListener(type, change);
  });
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
      if (!Object.is(event.target, element)) return;
      const checked = detail(event, "checked");
      if (typeof checked === "boolean") change.send(checked);
    }),
  );
}

/** Binds a single string selection on a `cf-select` or `cf-tabs`. */
export function bindSelect(element: DomElement, change?: EventHandle<string>) {
  return control(
    element,
    "value",
    "",
    change && ((event) => {
      if (!Object.is(event.target, element)) return;
      const value = detail(event, "value");
      if (typeof value === "string") change.send(value);
    }),
  );
}

export {
  isPersonAddress,
  type PeopleProvider,
  type PersonAnswer,
  type PersonReference,
  type PersonResult,
  type PersonState,
  providePeople,
} from "./people.ts";
import { sentReference } from "./people.ts";

/**
 * Binds a list of references of one kind. A compiled template says which
 * kind by the property it sends the list to; what is no reference is left
 * out.
 */
function references(
  element: DomElement,
  property: string,
  kind: "principal" | "address",
) {
  return bindValue<unknown>(element, (value) => {
    Reflect.set(
      element,
      property,
      Array.isArray(value)
        ? value.flatMap((one) => sentReference(kind, one) ?? [])
        : [],
    );
  }, () => {});
}

/**
 * Property and event reads for compiled templates. The renderer owns the
 * template's event listeners and disposes each returned value handle.
 */
export const componentBindings: ComponentBindingRegistry = {
  register() {
    registerTabs();
    registerRowControls();
  },
  bindProperty(element, property) {
    switch (element.localName) {
      case "cf-copy-button":
        if (property === "text") return control(element, "text", "");
        break;
      case "cf-profile-badge":
        if (property === "profile" || property === "$profile") {
          return control(element, "profile", undefined);
        }
        if (property === "person") return control(element, "person", undefined);
        // A compiled template says which kind of reference it sends by the
        // property it sends it to. What is no reference draws a blank.
        if (property === "personPrincipal" || property === "personAddress") {
          const kind = property === "personPrincipal" ? "principal" : "address";
          return bindValue<unknown>(element, (value) => {
            Reflect.set(
              element,
              "person",
              value === undefined
                ? undefined
                : sentReference(kind, value) ?? null,
            );
          }, () => {});
        }
        break;
      case "cf-person-input":
        if (property === "placeholder") {
          return control(element, "placeholder", "");
        }
        if (property === "allowAddress") {
          return control(element, "allowAddress", false);
        }
        if (property === "includeSelf") {
          return control(element, "includeSelf", false);
        }
        if (property === "excludePrincipals") {
          return references(element, property, "principal");
        }
        if (property === "excludeAddresses") {
          return references(element, property, "address");
        }
        break;
      case "cf-people":
        if (property === "max") return control(element, "max", 5);
        if (property === "principals") {
          return references(element, property, "principal");
        }
        if (property === "addresses") {
          return references(element, property, "address");
        }
        break;
      case "cf-cell-link":
        if (property === "$cell" || property === "cell") {
          return control(element, "cell", undefined);
        }
        if (property === "link") return control(element, "link", undefined);
        break;
      case "cf-code-editor":
        return editorProperty(element, property);
      case "cf-input":
      case "cf-textarea":
        if (property === "value") return bindTextField(element);
        break;
      case "cf-tabs":
      case "cf-select":
        if (property === "value") return bindSelect(element);
        break;
      case "cf-checkbox":
        if (property === "checked") return bindCheckbox(element);
        break;
      case "cf-drag-source":
        if (property === "cell") return control(element, property, "");
        break;
      case "cf-button":
        if (property === "disabled") return bindButton(element);
    }
  },
  readText(element) {
    const tag = element.localName;
    if (tag === "cf-input" || tag === "cf-textarea") {
      return editor(element)?.value;
    }
  },
  readPayload(element, event, name) {
    if (
      event.type === "cf-submit" && name === "value" &&
      Object.is(event.target, element) &&
      (element.localName === "cf-input" || element.localName === "cf-textarea")
    ) {
      return editor(element)?.value;
    }
  },
  readHandle(element, event, name) {
    const tag = element.localName;
    if (!Object.is(event.target, element)) return { handled: false };
    if (
      tag === "cf-drop-zone" && name === "sourceCell" &&
      (event.type === "cf-drop" || event.type === "cf-drag-enter")
    ) {
      const row = detail(event, name);
      // The core compares the row with those that it drew on this page.
      if (typeof row === "string" || typeof row === "object" && row !== null) {
        return { handled: true, value: row };
      }
    }
    if (
      name === "value" && (tag === "cf-input" || tag === "cf-textarea") &&
      ["cf-input", "cf-change", "cf-submit"].includes(event.type)
    ) {
      return { handled: true, value: text(element, event) };
    }
    if (
      event.type !== "cf-change" &&
      !(tag === "cf-select" && event.type === "change")
    ) {
      return { handled: false };
    }
    const value = detail(event, name);
    if (
      (name === "checked" && tag === "cf-checkbox" &&
        typeof value === "boolean") ||
      (name === "value" && (tag === "cf-select" || tag === "cf-tabs") &&
        typeof value === "string")
    ) {
      return { handled: true, value };
    }
    return { handled: false };
  },
};
