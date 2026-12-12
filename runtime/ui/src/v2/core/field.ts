/** Field binding selected when the host registers a control. */

import type { ReactiveControllerHost } from "lit";

import {
  InputTimingController,
  type InputTimingOptions,
} from "./input-timing-controller.ts";
import type { CellHandle } from "@commonfabric/runtime-client";

/** The legacy renderer can supply an opaque binding instead of a scalar. */
export type FieldValue<T> = T | CellHandle<T>;

/** The subset used by form buffering, edits and component timing. */
interface Field<T> {
  bind(value: FieldValue<T>): void;
  getValue(): T;
  setValue(value: T): void;
  getCell(): { setStrict(value: T): Promise<void> } | null;
  toggle?(): Promise<void>;
  flush(): void;
  onBlur(): void;
  updateTimingOptions(options: InputTimingOptions): void;
}

/** Component options shared by the two renderers. */
type Options<T> = {
  timing: InputTimingOptions;
  onChange?(value: T, old: T): void;
};

/** Registration hook for the renderer's editing and transaction semantics. */
export type FieldFactory<T> = (
  host: ReactiveControllerHost,
  options: Options<T>,
) => Field<T>;

/** A row control emits edits to its host. Only a core delivery changes its value. */
export function rowField<T>(
  host: ReactiveControllerHost,
  options: Options<T>,
): Field<T> {
  const timing = new InputTimingController(host, options.timing);
  let current: T;
  let generation = 0;
  const invalidate = () => {
    generation++;
    timing.cancel();
  };
  // Lit skips the property update when only the inner editor has changed.
  if (host instanceof EventTarget) {
    host.addEventListener("row-value-reset", invalidate);
  }
  return {
    bind(value) {
      if (current !== value) invalidate();
      current = value as T;
    },
    getValue: () => current,
    getCell: () => null,
    setValue(value) {
      const old = current;
      const edit = generation;
      timing.schedule(() => {
        if (edit === generation) options.onChange?.(value, old);
      });
    },
    flush: () => timing.flush(),
    onBlur: () => timing.onBlur(),
    updateTimingOptions: (options) => timing.updateOptions(options),
  };
}
