// Connects an installed form's public text draft to the original CFInput.
let component;

export function bindTextField(element, { write, reset }) {
  let value = "";
  let disposed = false;
  const listeners = new Set();

  const publish = (next) => {
    value = next;
    for (const listener of listeners) listener();
  };
  const handle = {
    read: () => value,
    write(next) {
      value = next;
      write(next);
    },
    reset() {
      publish(reset());
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
  element.addEventListener("cf-submit", (event) => {
    if (event.target === element) element.closest("form")?.requestSubmit();
  });

  // deno-lint-ignore cf-imports/no-inline-module-import -- Load Lit only for a mounted registered input.
  component ??= import("./cf-input.js");
  component.then(() => {
    if (!disposed) element.textHandle = handle;
  }).catch(() => element.setAttribute("aria-invalid", "true"));

  return {
    publish,
    dispose() {
      disposed = true;
      listeners.clear();
    },
  };
}
