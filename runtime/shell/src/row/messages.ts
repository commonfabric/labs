/** Shows the shell's own messages inside the window. */

import { element } from "./controls.ts";

/**
 * Adds a message to the ones that the page shows. They stay until the person
 * dismisses them or the shell replaces the page. The page's styles keep them at
 * the lower edge of the window, since the page before them can fill it.
 */
export function showMessage(text: string) {
  let messages = document.querySelector("body > .row-messages > [role=alert]");
  if (!messages) {
    const box = element("aside");
    box.className = "row-messages";
    messages = element("div");
    messages.setAttribute("role", "alert");
    const dismiss = element("button", "Dismiss");
    dismiss.onclick = () => box.remove();
    box.append(messages, dismiss);
    document.body.append(box);
  }
  // A message that comes again moves to the end.
  for (const shown of messages.children) {
    if (shown.textContent === text) shown.remove();
  }
  const message = element("p", text);
  messages.append(message);
  message.scrollIntoView({ block: "nearest" });
}
