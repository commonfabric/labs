/** Upgrades display wrappers only after the first screen has been checked. */

import { registerRowComponents } from "../../../ui/src/v2/row-components.ts";

import { registerRowControls } from "../bindings/controls.ts";

const styles = {
  "cf-theme": "display:block;color:inherit;font:inherit",
  "cf-screen": "display:flex;flex-direction:column;min-height:100%;gap:1rem",
  "cf-card":
    "display:block;padding:1rem;border:1px solid #8884;border-radius:.75rem",
  "cf-badge":
    "display:inline-flex;align-items:center;padding:.15em .6em;border-radius:1em;background:#8882;font-size:.875em",
  "cf-avatar":
    "display:inline-grid;place-items:center;width:2.5em;aspect-ratio:1;border-radius:50%;overflow:hidden;background:#8882",
  "cf-markdown": "display:block;line-height:1.5;overflow-wrap:anywhere",
};

/** Reserves Markdown for the renderer and upgrades the remaining controls. */
export function registerComponents() {
  for (const [tag, style] of Object.entries(styles)) {
    if (customElements.get(tag)) continue;
    customElements.define(
      tag,
      class extends HTMLElement {
        constructor() {
          super();
          const shadow = this.attachShadow({ mode: "open" });
          const sheet = document.createElement("style");
          sheet.textContent = ":host{" + style + "}";
          shadow.append(sheet);
          for (const name of ["header", "main", "", "footer"]) {
            const slot = document.createElement("slot");
            slot.name = name;
            shadow.append(slot);
          }
        }
      },
    );
  }
  registerRowControls();
  registerRowComponents();
}
