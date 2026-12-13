/** Registers the row host's controls using the UI package's element classes. */

import { CFBadge } from "./components/cf-badge/cf-badge.ts";
import { CFButton } from "./components/cf-button/cf-button.ts";
import { CFCard } from "./components/cf-card/cf-card.ts";
import { CFCheckbox } from "./components/cf-checkbox/cf-checkbox.ts";
import { CFDragSource } from "./components/cf-drag-source/cf-drag-source.ts";
import { CFDropZone } from "./components/cf-drop-zone/cf-drop-zone.ts";
import { CFHStack } from "./components/cf-hstack/cf-hstack.ts";
import { CFIframe } from "./components/cf-iframe/cf-iframe.ts";
import { CFInput } from "./components/cf-input/cf-input.ts";
import { CFMarkdown } from "./components/cf-markdown/cf-markdown.ts";
import { CFScreen } from "./components/cf-screen/cf-screen.ts";
import { CFSelect } from "./components/cf-select/cf-select.ts";
import { CFTextarea } from "./components/cf-textarea/cf-textarea.ts";
import { CFVStack } from "./components/cf-vstack/cf-vstack.ts";

/** Upgrades only after the shell checks the pre-rendered markup. */
export function registerRowComponents() {
  register({
    "cf-badge": CFBadge,
    "cf-button": CFButton,
    "cf-card": CFCard,
    "cf-checkbox": CFCheckbox,
    "cf-drag-source": CFDragSource,
    "cf-drop-zone": CFDropZone,
    "cf-hstack": CFHStack,
    "cf-iframe": CFIframe,
    "cf-input": CFInput,
    "cf-markdown": CFMarkdown,
    "cf-screen": CFScreen,
    "cf-select": CFSelect,
    "cf-textarea": CFTextarea,
    "cf-vstack": CFVStack,
  });
}

/**
 * Registers the complete set in hosts with the cell runtime. Load these
 * modules after adoption because some register nested elements on import.
 */
export async function registerRowComponentsWithRuntime() {
  registerRowComponents();
  const [
    { CFAvatar },
    { CFCellLink },
    { CFCodeEditor },
    { CFProfileBadge },
    { CFSubmitInput },
    { CFThemeProvider },
  ] = await Promise.all([
    // deno-lint-ignore cf-imports/no-inline-module-import -- Requires the cell runtime.
    import("./components/cf-avatar/cf-avatar.ts"),
    // deno-lint-ignore cf-imports/no-inline-module-import -- Requires the cell runtime.
    import("./components/cf-cell-link/cf-cell-link.ts"),
    // deno-lint-ignore cf-imports/no-inline-module-import -- Requires the cell runtime.
    import("./components/cf-code-editor/cf-code-editor.ts"),
    // deno-lint-ignore cf-imports/no-inline-module-import -- Requires the cell runtime.
    import("./components/cf-profile-badge/cf-profile-badge.ts"),
    // deno-lint-ignore cf-imports/no-inline-module-import -- Requires the cell runtime.
    import("./components/cf-submit-input/cf-submit-input.ts"),
    // deno-lint-ignore cf-imports/no-inline-module-import -- Requires the cell runtime.
    import("./components/cf-theme/cf-theme.ts"),
  ]);
  register({
    "cf-avatar": CFAvatar,
    "cf-cell-link": CFCellLink,
    "cf-code-editor": CFCodeEditor,
    "cf-profile-badge": CFProfileBadge,
    "cf-submit-input": CFSubmitInput,
    "cf-theme": CFThemeProvider,
  });
}

/** Leaves elements installed by the surrounding application in place. */
function register(components: Record<string, CustomElementConstructor>) {
  for (const [tag, component] of Object.entries(components)) {
    if (!customElements.get(tag)) customElements.define(tag, component);
  }
}
