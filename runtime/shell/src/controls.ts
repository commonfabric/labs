/** Builds shell controls with text-only labels and explicit failure reporting. */

export function element<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  text = "",
) {
  const node = document.createElement(tag);
  node.textContent = text;
  return node;
}

/** Prevents a second gesture until the first has a result. */
export function action(
  parent: HTMLElement,
  label: string,
  run: () => Promise<unknown>,
) {
  const button = element("button", label);
  const status = element("output");
  button.onclick = async (event) => {
    if (!event.isTrusted || button.disabled) return;
    button.disabled = true;
    status.textContent = "";
    try {
      await run();
    } catch (error) {
      status.textContent = error instanceof Error
        ? error.message
        : "Action failed";
    } finally {
      button.disabled = false;
    }
  };
  parent.append(button, status);
  return button;
}
