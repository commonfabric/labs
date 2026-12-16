/** Registers the row host's controls using the UI package's element classes. */

import { RowCFThemeProvider as CFThemeProvider } from "./components/cf-theme/row.ts";
import { RowCFAvatar as CFAvatar } from "./components/cf-avatar/row.ts";
import { CFBadge } from "./components/cf-badge/cf-badge.ts";
import { CFButton } from "./components/cf-button/cf-button.ts";
import { CFCopyButton } from "./components/cf-copy-button/cf-copy-button.ts";
import { CFCard } from "./components/cf-card/cf-card.ts";
import { RowCFCheckbox as CFCheckbox } from "./components/cf-checkbox/row.ts";
import { CFChip } from "./components/cf-chip/cf-chip.ts";
import { RowCFDragSource as CFDragSource } from "./components/cf-drag-source/row.ts";
import { CFDropZone } from "./components/cf-drop-zone/cf-drop-zone.ts";
import { CFFile } from "./components/cf-file/cf-file.ts";
import { CFHeading } from "./components/cf-heading/cf-heading.ts";
import { CFHStack } from "./components/cf-hstack/cf-hstack.ts";
import { RowCFIframe as CFIframe } from "./components/cf-iframe/row.ts";
import { RowCFInput as CFInput } from "./components/cf-input/row.ts";
import { CFListItem } from "./components/cf-list-item/cf-list-item.ts";
import { RowCFMarkdown as CFMarkdown } from "./components/cf-markdown/row.ts";
import { CFPrincipal, CFPrincipalInput } from "./components/principal.ts";
import { CFSpaceAct } from "./components/space-act.ts";
import { CFScreen } from "./components/cf-screen/cf-screen.ts";
import { RowCFSelect as CFSelect } from "./components/cf-select/row.ts";
import { CFSeparator } from "./components/cf-separator/cf-separator.ts";
import { CFText } from "./components/cf-text/cf-text.ts";
import { RowCFTextarea as CFTextarea } from "./components/cf-textarea/row.ts";
import { CFVStack } from "./components/cf-vstack/cf-vstack.ts";

/** Upgrades only after the shell checks the pre-rendered markup. */
export function registerRowComponents() {
  register({
    "cf-theme": CFThemeProvider,
    "cf-avatar": CFAvatar,
    "cf-badge": CFBadge,
    "cf-button": CFButton,
    "cf-card": CFCard,
    "cf-copy-button": CFCopyButton,
    "cf-checkbox": CFCheckbox,
    "cf-chip": CFChip,
    "cf-drag-source": CFDragSource,
    "cf-drop-zone": CFDropZone,
    "cf-file": CFFile,
    "cf-heading": CFHeading,
    "cf-hstack": CFHStack,
    "cf-iframe": CFIframe,
    "cf-input": CFInput,
    "cf-list-item": CFListItem,
    "cf-markdown": CFMarkdown,
    "cf-principal": CFPrincipal,
    "cf-principal-input": CFPrincipalInput,
    "cf-space-act": CFSpaceAct,
    "cf-screen": CFScreen,
    "cf-select": CFSelect,
    "cf-separator": CFSeparator,
    "cf-text": CFText,
    "cf-textarea": CFTextarea,
    "cf-vstack": CFVStack,
  });
}

/** Leaves elements installed by the surrounding application in place. */
export function register(components: Record<string, CustomElementConstructor>) {
  for (const [tag, component] of Object.entries(components)) {
    if (!customElements.get(tag)) customElements.define(tag, component);
  }
}
