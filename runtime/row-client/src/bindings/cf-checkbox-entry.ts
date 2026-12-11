// Browser entry for the shared Common UI checkbox.
import {
  bindComponentEvent,
  type ValueHandle,
} from "@commonfabric/component-host";
import { CFCheckbox } from "../../../ui/src/v2/components/cf-checkbox/cf-checkbox.ts";

if (!customElements.get("cf-checkbox")) {
  customElements.define("cf-checkbox", CFCheckbox);
}
export { CFCheckbox };

/** Binds one authorized projection to the original checkbox. */
export function bindCheckbox(
  element: CFCheckbox,
  initial: boolean,
  change: () => void,
) {
  let confirmed = initial;
  let checked = initial;
  const listeners = new Set<() => void>();
  const publish = (next: boolean) => {
    confirmed = next;
    checked = next;
    for (const listener of listeners) listener();
  };
  const handle: ValueHandle<boolean> = {
    read: () => checked,
    write: (next) => {
      checked = next;
    },
    reset: () => publish(confirmed),
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
  element.checked = handle;
  const unbind = bindComponentEvent(element, "cf-change", {
    send() {
      change();
      // The authored projection owns the state until the write is confirmed.
      publish(confirmed);
    },
  });
  return {
    publish,
    dispose() {
      unbind();
      listeners.clear();
    },
  };
}
