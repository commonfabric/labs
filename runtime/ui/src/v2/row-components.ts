/** Registers the row host's controls using the UI package's element classes. */

import { RowCFThemeProvider as CFThemeProvider } from "./components/cf-theme/row.ts";
import { RowCFAvatar as CFAvatar } from "./components/cf-avatar/row.ts";
import { CFAuthor } from "./components/cf-author/cf-author.ts";
import { CFBadge } from "./components/cf-badge/cf-badge.ts";
import { CFButton } from "./components/cf-button/cf-button.ts";
import { CFCopyButton } from "./components/cf-copy-button/cf-copy-button.ts";
import { CFCard } from "./components/cf-card/cf-card.ts";
import { RowCFCheckbox as CFCheckbox } from "./components/cf-checkbox/row.ts";
import { CFChip } from "./components/cf-chip/cf-chip.ts";
import { CFCollapsible } from "./components/cf-collapsible/cf-collapsible.ts";
import { RowCFDragSource as CFDragSource } from "./components/cf-drag-source/row.ts";
import { CFDropZone } from "./components/cf-drop-zone/cf-drop-zone.ts";
import { RowCFEmptyState as CFEmptyState } from "./components/cf-empty-state/row.ts";
import { CFFile } from "./components/cf-file/cf-file.ts";
import { CFHeading } from "./components/cf-heading/cf-heading.ts";
import { CFHoverReveal } from "./components/cf-hover-reveal/cf-hover-reveal.ts";
import { CFHStack } from "./components/cf-hstack/cf-hstack.ts";
import { RowCFIframe as CFIframe } from "./components/cf-iframe/row.ts";
import { RowCFInput as CFInput } from "./components/cf-input/row.ts";
import { RowCFKeybind as CFKeybind } from "./components/cf-keybind/cf-keybind.ts";
import { CFListItem } from "./components/cf-list-item/cf-list-item.ts";
import { CFMap } from "./components/cf-map/cf-map.ts";
import { RowCFMarkdown as CFMarkdown } from "./components/cf-markdown/row.ts";
import { CFMessageInput } from "./components/cf-message-input/cf-message-input.ts";
import { CFPrincipal, CFPrincipalInput } from "./components/principal.ts";
import { CFProgress } from "./components/cf-progress/cf-progress.ts";
import { CFSpaceAct } from "./components/space-act.ts";
import { CFResizableHandle } from "./components/cf-resizable-handle/cf-resizable-handle.ts";
import { CFResizablePanel } from "./components/cf-resizable-panel/cf-resizable-panel.ts";
import { CFResizablePanelGroup } from "./components/cf-resizable-panel-group/cf-resizable-panel-group.ts";
import { CFScreen } from "./components/cf-screen/cf-screen.ts";
import { RowCFSelect as CFSelect } from "./components/cf-select/row.ts";
import { CFSeparator } from "./components/cf-separator/cf-separator.ts";
import { CFText } from "./components/cf-text/cf-text.ts";
import { RowCFTextarea as CFTextarea } from "./components/cf-textarea/row.ts";
import { CFTones } from "./components/cf-tones/cf-tones.ts";
import { CFUrlParam } from "./components/url-param.ts";
import { CFVScroll } from "./components/cf-vscroll/cf-vscroll.ts";
import { CFVStack } from "./components/cf-vstack/cf-vstack.ts";

/** Upgrades only after the shell checks the pre-rendered markup. */
export function registerRowComponents() {
  const keybind = customElements.get("cf-keybind");
  if (keybind && keybind !== CFKeybind) {
    throw new Error("A compiled view requires a scoped `cf-keybind`");
  }
  register({
    "cf-theme": CFThemeProvider,
    "cf-author": CFAuthor,
    "cf-avatar": CFAvatar,
    "cf-badge": CFBadge,
    "cf-button": CFButton,
    "cf-card": CFCard,
    "cf-copy-button": CFCopyButton,
    "cf-checkbox": CFCheckbox,
    "cf-chip": CFChip,
    "cf-collapsible": CFCollapsible,
    "cf-drag-source": CFDragSource,
    "cf-drop-zone": CFDropZone,
    "cf-empty-state": CFEmptyState,
    "cf-file": CFFile,
    "cf-heading": CFHeading,
    "cf-hover-reveal": CFHoverReveal,
    "cf-hstack": CFHStack,
    "cf-iframe": CFIframe,
    "cf-input": CFInput,
    "cf-keybind": CFKeybind,
    "cf-list-item": CFListItem,
    "cf-map": CFMap,
    "cf-markdown": CFMarkdown,
    "cf-message-input": CFMessageInput,
    "cf-principal": CFPrincipal,
    "cf-principal-input": CFPrincipalInput,
    "cf-progress": CFProgress,
    "cf-space-act": CFSpaceAct,
    "cf-resizable-handle": CFResizableHandle,
    "cf-resizable-panel": CFResizablePanel,
    "cf-resizable-panel-group": CFResizablePanelGroup,
    "cf-screen": CFScreen,
    "cf-select": CFSelect,
    "cf-separator": CFSeparator,
    "cf-text": CFText,
    "cf-textarea": CFTextarea,
    "cf-tones": CFTones,
    "cf-url-param": CFUrlParam,
    "cf-vscroll": CFVScroll,
    "cf-vstack": CFVStack,
  });
}

/** Leaves elements installed by the surrounding application in place. */
export function register(components: Record<string, CustomElementConstructor>) {
  for (const [tag, component] of Object.entries(components)) {
    if (!customElements.get(tag)) customElements.define(tag, component);
  }
}
