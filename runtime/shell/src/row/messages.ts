/** Shows the shell's own messages inside the window. */

import { element } from "./controls.ts";

/**
 * Adds a message to the ones that the window shows. On a page they stand below
 * its navigation, also while it is scrolled, until the person dismisses them or
 * the shell replaces the page. Without a page they are the text of the window,
 * and also while the notice of an interruption hides the page.
 */
export function showMessage(text: string) {
  const message = element("p", text);
  // A message that comes again moves to the end.
  const append = (place: Element) => {
    for (const shown of [...place.children]) {
      if (shown.localName === "p" && shown.textContent === text) shown.remove();
    }
    place.append(message);
  };
  const nav = document.body.querySelector(
    ".row-shell:not(:has(~ .row-interruption)) > nav",
  );
  if (!nav) return append(document.body);
  let messages = document.body.querySelector(
    ".row-shell > .row-messages > [role=alert]",
  );
  if (!messages) {
    messages = element("div");
    messages.setAttribute("role", "alert");
    const box = element("div");
    box.className = "row-messages";
    const dismiss = element("button", "Dismiss");
    dismiss.onclick = () => box.remove();
    box.append(messages, dismiss);
    nav.after(box);
  }
  append(messages);
  messages.scrollTop = messages.scrollHeight;
}
