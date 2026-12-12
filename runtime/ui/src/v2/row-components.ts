/** Registers the row host's controls using the UI package's element classes. */

import { CFDragSource } from "./components/cf-drag-source/cf-drag-source.ts";
import { CFDropZone } from "./components/cf-drop-zone/cf-drop-zone.ts";
import { CFButton } from "./components/cf-button/cf-button.ts";
import { CFHStack } from "./components/cf-hstack/cf-hstack.ts";
import { CFVStack } from "./components/cf-vstack/cf-vstack.ts";
import { CFCheckbox } from "./components/cf-checkbox/cf-checkbox.ts";
import { CFIframe } from "./components/cf-iframe/cf-iframe.ts";
import { CFMarkdown } from "./components/cf-markdown/cf-markdown.ts";
import { CFInput } from "./components/cf-input/cf-input.ts";
import { CFSelect } from "./components/cf-select/cf-select.ts";
import { CFTextarea } from "./components/cf-textarea/cf-textarea.ts";

/** Upgrades only after the shell checks the pre-rendered markup. */
export function registerRowComponents() {
  for (
    const [tag, component] of Object.entries({
      "cf-button": CFButton,
      "cf-drag-source": CFDragSource,
      "cf-drop-zone": CFDropZone,
      "cf-vstack": CFVStack,
      "cf-hstack": CFHStack,
      "cf-iframe": CFIframe,
      "cf-markdown": CFMarkdown,
      "cf-input": CFInput,
      "cf-textarea": CFTextarea,
      "cf-select": CFSelect,
      "cf-checkbox": CFCheckbox,
    })
  ) {
    if (!customElements.get(tag)) customElements.define(tag, component);
  }
}
