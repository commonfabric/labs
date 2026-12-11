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
  subscribe(change: (kind?: "reset") => void): () => void;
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
  onReset(): void;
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
  let pending = false;
  let handle: TextHandle | undefined;
  let unsubscribe: (() => void) | undefined;
  const sync = (kind?: "reset") => {
    if (!handle || (pending && kind !== "reset")) return;
    if (kind === "reset") {
      timing.cancel();
      pending = false;
      options.onReset();
    }
    value = handle.read();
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
      pending = false;
    },
  });
  return {
    bind(next) {
      if (next === handle) return;
      if (typeof next !== "string" && !textHandle(next)) {
        throw new TypeError(
          "The portable cf-input binds plain text or a TextHandle",
        );
      }
      timing.cancel();
      pending = false;
      unsubscribe?.();
      handle = typeof next === "string" ? undefined : next;
      unsubscribe = handle?.subscribe(sync);
      value = typeof next === "string" ? next : next.read();
    },
    getValue: () => value,
    setValue(next) {
      if (value === next) return;
      const previous = value;
      value = next;
      pending = true;
      host.requestUpdate();
      timing.schedule(() => {
        pending = false;
        handle?.write(next);
        options.onChange(next, previous);
      });
    },
    flush: () => timing.flush(),
    onBlur: () => timing.onBlur(),
    updateTimingOptions: (next) => timing.updateOptions(next),
  };
};
