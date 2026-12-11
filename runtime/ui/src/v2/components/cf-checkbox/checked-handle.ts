// Value services for the registered checkbox.

import type { ValueHandle } from "@commonfabric/component-host";
import type { ReactiveControllerHost } from "lit";
import type { CellControllerLike } from "../../core/form-field-controller.ts";

export interface CheckboxValueSources {
  plain: boolean;
  handle: ValueHandle<boolean>;
}

export type CheckboxValue = CheckboxValueSources[keyof CheckboxValueSources];

export interface CheckboxController extends CellControllerLike<boolean> {
  bind(value: CheckboxValue): void;
  toggle(): Promise<void>;
  isBound(value: CheckboxValue): boolean;
}

export type CheckboxControllerFactory = (
  host: ReactiveControllerHost,
  changed: (checked: boolean) => void,
) => CheckboxController;

function isHandle(value: unknown): value is ValueHandle<boolean> {
  return typeof value === "object" && value !== null &&
    "read" in value && "write" in value && "subscribe" in value &&
    "reset" in value;
}

export const portableCheckboxController: CheckboxControllerFactory = (
  host,
  changed,
) => {
  let value = false;
  let handle: ValueHandle<boolean> | undefined;
  let unsubscribe: (() => void) | undefined;
  let connected = false;
  const refresh = () => {
    if (handle) value = handle.read();
    host.requestUpdate();
  };
  host.addController({
    hostConnected() {
      connected = true;
      unsubscribe = handle?.subscribe(refresh);
      if (handle) refresh();
    },
    hostDisconnected() {
      connected = false;
      unsubscribe?.();
      unsubscribe = undefined;
    },
  });
  const write = (next: boolean) => {
    if (next === value) return;
    handle?.write(next);
    value = next;
    changed(next);
    host.requestUpdate();
  };
  return {
    bind(next) {
      if (typeof next !== "boolean" && !isHandle(next)) {
        throw new TypeError("Expected a boolean or a checkbox value handle");
      }
      const source = typeof next === "boolean" ? undefined : next;
      if (source !== handle) {
        unsubscribe?.();
        handle = source;
        unsubscribe = connected ? handle?.subscribe(refresh) : undefined;
      }
      value = typeof next === "boolean" ? next : next.read();
    },
    getValue: () => value,
    setValue: write,
    isBound: isHandle,
    toggle() {
      write(!(handle?.read() ?? value));
      return Promise.resolve();
    },
  };
};
