// Host-side text value port for the registered input.

import type { CellHandle } from "@commonfabric/runtime-client";
import type { ReactiveControllerHost } from "lit";
import type { CellControllerLike } from "../../core/form-field-controller.ts";
import {
  InputTimingController,
  type InputTimingOptions,
} from "../../core/input-timing-controller.ts";

export interface TextHandle {
  read(): string;
  write(value: string): void;
  reset(): void;
  subscribe(change: () => void): () => void;
}

export type InputValue = string | CellHandle<string> | TextHandle;

export interface InputController extends CellControllerLike<string> {
  bind(value: InputValue): void;
  updateTimingOptions(options: InputTimingOptions): void;
  onBlur(): void;
}

export interface InputControllerOptions {
  timing: InputTimingOptions;
  onChange(value: string, oldValue: string): void;
  onSync(): void;
}

export type InputControllerFactory = (
  host: ReactiveControllerHost,
  options: InputControllerOptions,
) => InputController;

function textHandle(value: InputValue): value is TextHandle {
  return typeof value === "object" && value !== null && "read" in value &&
    "write" in value && "reset" in value && "subscribe" in value;
}

/** Controls plain text and host handles without any cell runtime in the graph. */
export const portableInputController: InputControllerFactory = (
  host,
  options,
) => {
  const timing = new InputTimingController(host, options.timing);
  let value = "";
  let handle: TextHandle | undefined;
  let unsubscribe: (() => void) | undefined;
  const sync = () => {
    if (!handle) return;
    timing.cancel();
    value = handle.read();
    options.onSync();
    host.requestUpdate();
  };
  host.addController({
    hostConnected() {
      unsubscribe?.();
      unsubscribe = handle?.subscribe(sync);
      sync();
    },
    hostDisconnected() {
      unsubscribe?.();
      unsubscribe = undefined;
    },
  });
  return {
    bind(next) {
      if (textHandle(next)) {
        if (next === handle) return;
        unsubscribe?.();
        handle = next;
        unsubscribe = handle.subscribe(sync);
        sync();
      } else {
        unsubscribe?.();
        unsubscribe = undefined;
        handle = undefined;
        timing.cancel();
        value = typeof next === "string" ? next : "";
      }
    },
    getValue: () => value,
    setValue(next) {
      if (value === next) return;
      const previous = value;
      value = next;
      host.requestUpdate();
      timing.schedule(() => {
        handle?.write(next);
        options.onChange(next, previous);
      });
    },
    flush: () => timing.flush(),
    onBlur: () => timing.onBlur(),
    updateTimingOptions: (next) => timing.updateOptions(next),
  };
};
