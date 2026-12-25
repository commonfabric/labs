/** Closes a control whose value its reader may not see. */

import type { DomElement, DomNode } from "./dom.ts";
import { UnavailableValue, WITHHELD_TEXT } from "./sinks.ts";

/**
 * Controls in which a person enters what one of their `VALUES` shows. A
 * `cf-code-editor` gets its text in a stream of its own and takes no input
 * until that arrives.
 */
const CONTROLS = new Set([
  "cf-checkbox",
  "cf-input",
  "cf-message-input",
  "cf-select",
  "cf-submit-input",
  "cf-textarea",
  "input",
  "select",
  "textarea",
]);

const VALUES = new Set(["checked", "initialValue", "value"]);

/** A closed control. */
interface Closed {
  /** The properties whose value is withheld. */
  readonly withheld: Set<string>;

  /** The words next to the control. */
  readonly note: DomElement;

  /** Gives the control the `disabled` that its template asks for. */
  reopen: () => unknown;
}

const closed = new WeakMap<DomNode, Closed>();

/** Whether a control takes no input because its value is withheld. */
export function isClosed(element: DomNode): boolean {
  return closed.has(element);
}

function close(element: DomElement, property: string): void {
  const current = closed.get(element);
  if (current) {
    current.withheld.add(property);
    return;
  }
  const host = element.ownerDocument!;
  const note = host.createElement("span");
  note.insertBefore(host.createTextNode(WITHHELD_TEXT), null);
  const slot = element.getAttribute("slot");
  if (slot) note.setAttribute("slot", slot);
  const disabled = Reflect.get(element, "disabled") ?? false;
  closed.set(element, {
    withheld: new Set([property]),
    note,
    reopen: () => Reflect.set(element, "disabled", disabled),
  });
  // Leaving the control ends a composition, whose text nobody receives now.
  const inner = Reflect.get(element, "shadowRoot")?.activeElement ?? element;
  inner.blur?.();
  Reflect.set(element, "disabled", true);
  element.parentNode?.insertBefore(note, element.nextSibling);
}

function open(element: DomElement, property: string): void {
  const current = closed.get(element);
  if (!current?.withheld.delete(property) || current.withheld.size) return;
  closed.delete(element);
  current.note.parentNode?.removeChild(current.note);
  current.reopen();
}

/**
 * Wraps the writer of a property. A withheld value closes a control that a
 * person enters it in, so that nobody replaces what they cannot see, and the
 * next value opens it. Every other property gets its default for one.
 */
export function withholding(
  node: DomNode,
  property: string,
  write: (value: unknown) => boolean,
): (value: unknown) => boolean {
  const element = node as DomElement;
  if (property === "disabled") {
    return (value) => {
      const current = closed.get(element);
      const wanted = value instanceof UnavailableValue ? undefined : value;
      if (!current) return write(wanted);
      current.reopen = () => write(wanted);
      return true;
    };
  }
  const entered = CONTROLS.has(element.localName) && VALUES.has(property);
  return (value) => {
    if (value instanceof UnavailableValue) {
      if (entered) close(element, property);
      return write(undefined);
    }
    const accepted = write(value);
    if (entered && accepted) open(element, property);
    return accepted;
  };
}
