// Connects an installed form's public text draft to the original CFInput.
let component;
let componentAttempts = 0;

function loadComponent() {
  // A new URL permits retrying a failed module fetch on a later mount.
  const attempt = componentAttempts++;
  const path = attempt ? `./cf-input.js?retry=${attempt}` : "./cf-input.js";
  // Load Lit only for a mounted registered input.
  return import(path).catch((error) => {
    component = undefined;
    throw error;
  });
}

export function bindTextField(element, { write, reset }) {
  let value = "";
  let disposed = false;
  const listeners = new Set();

  const publish = (next, kind) => {
    if (value === next && kind !== "reset") return;
    value = next;
    for (const listener of listeners) listener(kind);
  };
  /** @type {import("@commonfabric/component-host").ValueHandle<string>} */
  const handle = {
    read: () => value,
    write(next) {
      value = next;
      write(next);
    },
    reset() {
      publish(reset(), "reset");
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
  let unbindSubmit;

  component ??= loadComponent();

  return {
    ready: component.then(({ bindComponentEvent }) => {
      if (disposed) return;
      unbindSubmit = bindComponentEvent(element, "cf-submit", {
        send: () => element.closest("form")?.requestSubmit(),
      });
      element.textHandle = handle;
    }),
    publish,
    dispose() {
      disposed = true;
      unbindSubmit?.();
      listeners.clear();
    },
  };
}
