<!-- @reviewed 2026-06-10 docs-overhaul-phase-3 -->

# UI Components Reference

This file is the **agent-facing index plus usage narrative** for the Common
Fabric UI library. Division of labor:

- **This file** — complete component index (tag, purpose, bindable props) and
  the usage narrative that is not derivable from source.
- [`patterns/dev/catalog/catalog.tsx`](../../../patterns/dev/catalog/catalog.tsx)
  and the story files under
  [`patterns/dev/catalog/stories/`](../../../patterns/dev/catalog/stories/)
  — authoritative, type-checked live usage.
- Component source under
  [`runtime/ui/src/v2/components/`](../../../runtime/ui/src/v2/components/)
  — authoritative props, events, and JSDoc.
- [`runtime/ui/LLM-COMPONENT-INSTRUCTIONS.md`](../../../runtime/ui/LLM-COMPONENT-INSTRUCTIONS.md)
  — HTML attribute tables per component.

## Bidirectional Binding

Use the `$` prefix for explicit two-way sync. That is the normal authoring
form for Common Fabric controls. No handler is needed for simple updates.

```tsx
// Shown for illustration only.
<cf-checkbox $checked={item.done} />    // Auto-syncs checkbox state
<cf-input $value={title} />             // Auto-syncs text input
<cf-select $value={category} items={[...]} />
```

A `$` property binds a cell, or a record whose every field is a cell, such as
`<cf-iframe $context={{ state, output }} />`, whose component reaches each
field's cell by name. Anything else, a record with a field that is not a cell
among them, is refused when the view is built, since the binding would have
nothing live to hand over for it.

**Native HTML inputs are one-way only.** Always use the Common Fabric form
components for inputs.

A JSX prop sets the element's JavaScript property, so write the property's
name: `allowCustom`, `defaultSize`, `className`, `htmlFor`. Three kinds of name
are not properties and keep their hyphens: `data-*` and `aria-*`, which are set
as attributes, and an event prop, which starts with `on` and is spelled with the
event's own name (`onClick`, `oncf-change`). Any other hyphenated prop sets
nothing, since no property has that name, and the compiler refuses it, naming
the property to write. Because the property name is the only spelling, TypeScript checks every
prop against the component's declared props.

```tsx
// Shown for illustration only.
<cf-autocomplete allow-custom={true} />  // error: write `allowCustom`
<cf-autocomplete allowCustom={true} />
```

A component's HTML attribute names, such as `allow-custom` in a component's own
documentation, are for markup written as HTML, not for pattern JSX.

When a control is already bound to a cell via `$value`, treat that binding as
the primary value path. Avoid `oncf-change` handlers that simply write the same
value back into the same cell; use them only for dependent state or side
effects.

For when to use handlers vs binding — and the standard `equals()` idiom for
removing array items by identity — see
[two-way-binding](../patterns/two-way-binding.md).

### Testing note: Playwright `fill()`

Playwright's `fill()` does not work on `cf-input` hosts (they are custom
elements, not native inputs). Use `type @ref "text"` in agent-browser, or
`locator.pressSequentially()` in Playwright tests:

```bash
agent-browser snapshot -i              # → textbox "Title" [ref=e4]
agent-browser type @e4 "Quarterly plan"
```

### Accessibility shape for custom elements

Choose the semantic anchor from the component's interaction model:

- Put role, state, focus, and keyboard handling on the custom-element host when
  the component represents one logical control.
- Use separately named native controls inside the shadow root when a composite
  component exposes multiple independent actions. A single host role cannot
  represent actions such as both opening and removing a chip.
- Use list and list-item semantics for informational collections; do not turn
  information-only items into buttons or tab stops for automation.

The native-shadow approach is simpler and preserves browser behavior, but
shadow-blind DOM walkers cannot see those controls. The supported role/name
locators in agent-browser and Playwright consume the flattened accessibility
tree and do see them. See
[Testing Shadow DOM Components](../../development/UI_TESTING.md) for the full
decision table and fallback locator strategy.

`cf-checkbox` exposes its checked state through `aria-checked` on the host.
That state follows the rendered checkbox, including values delivered through
`$checked` after the first render. An indeterminate checkbox exposes `mixed`.

## Component Index

One row per component directory in `runtime/ui/src/v2/components/`. "Bindable
props" lists cell-bound (`$`-prefixed) properties verified in source; an empty
cell means none confirmed — check the component source before assuming.

| Tag | Purpose | Bindable props |
|-----|---------|----------------|
| `cf-accordion` | Container for collapsible content panels | |
| `cf-accordion-item` | Individual accordion panel | |
| `cf-alert` | Alert message with `status` (`info`, `error`, `warning`, `success`) and dismissible option | |
| `cf-area-mark` | Filled area mark rendered inside `cf-chart` | `$data` |
| `cf-aspect-ratio` | Maintains a fixed aspect ratio for its content | |
| `cf-attachments-bar` | Displays pinned cells as a horizontal list of chips | |
| `cf-audio-visualizer` | Real-time audio waveform visualization | |
| `cf-autocomplete` | Search input with filterable dropdown; single/multi select | `$value`, `$items` |
| `cf-autolayout` | Responsive multi-panel layout | |
| `cf-autostart` | Zero-UI element that emits a `start` event once on connect | |
| `cf-avatar` | Avatar showing image bytes, a data-URI image, an emoji glyph, or initials | |
| `cf-avatar-input` | Picks an image, cropped square and scaled down, stores it as a blob, and fires its bytes and the blob | |
| `cf-badge` | Status indicator / label with visual variants | |
| `cf-bar-mark` | Bar mark rendered inside `cf-chart` | `$data` |
| `cf-blob-link` | Link that downloads a blob from a space's blob store, given its reference `{ space, id }` (see [files](../capabilities/files.md)) | |
| `cf-button` | Interactive button with color/variant/size options | |
| `cf-calendar` | Month-grid mini calendar | `$value`, `$markedDates` |
| `cf-canvas` | Fixed-size canvas surface emitting `cf-canvas-click` with x/y | |
| `cf-card` | Content container with header/content/footer (built-in 1rem padding) | |
| `cf-cell-link` | Renders a link or cell as a clickable, draggable pill | |
| `cf-cfc-authorship` | Shows trusted authorship state for CFC-labeled content | `$value`, `$author` |
| `cf-cfc-label` | Renders the CFC label of a bound cell value; `variant="badge"` shows a compact pill for whether an integrity atom matches the `atom`/`kind` filter | `$value` |
| `cf-chart` | SVG charting container for line/area/bar/dot marks (see [cf-chart](#cf-chart)) | `$marks` (marks: `$data`) |
| `cf-chat` | Chat container handling message flow and tool-call correlation | `$messages` |
| `cf-chat-message` | Single chat message with markdown support | |
| `cf-checkbox` | Binary selection input with indeterminate support | `$checked` |
| `cf-chevron-button` | Minimal chevron button rotating between up/down | |
| `cf-chip` | Compact pill/label for status, tags, and filters | |
| `cf-code-editor` | Code/prose editor with syntax highlighting and `[[`-mention completion. With `mode="prose"`, its `math` attribute draws `$…$` and `$$…$$` TeX in Markdown with KaTeX, showing a formula's TeX where the cursor or a selection touches it. Its `highlights` attribute marks ranges of a collaborative field's text, each from one of the field's anchors to another (see [`anchorsOf`](../concepts/types-and-schemas/writable.md#anchoring-text-anchorsof)); `cf-highlight-click` names the highlight a click lands on, and `cf-selection-change` reports the selection with the editor's whole text, which a handler compares with the field before anchoring the selection. `cf-edit` tells an edit the viewer made, where `cf-change` also tells what another collaborator or the bound cell changed. Its element children are shown in a margin beside the text, each child whose `data-anchor` names one of the field's anchors beside the text at that anchor, and a child with `slot="selection"` floats just below the end of the selection while it holds text and the editor or that child has focus, such as a Comment button | `$value`, `$mentionable`, `$mentioned` |
| `cf-collapsible` | Single collapsible section with trigger and content | |
| `cf-copy-button` | Copy-to-clipboard button with visual feedback | |
| `cf-custody-seal` | Native confirmation that seals the actor's draft into a custody room, showing the runtime-verified room, readers, seats, policy and sources beside what the terms say (see [custody seal](#cf-custody-seal)) | `$draft`, `$terms`, `$policy`, `$sources`, `$box` |
| `cf-custody-answer` | Asks the trusted host to publish a custody room's answer once per instance, and shows the answer the seal published (see [custody answer](#cf-custody-answer)) | `$terms`, `$policy`, `$output` |
| `cf-dot-mark` | Scatter/dot mark rendered inside `cf-chart` | `$data` |
| `cf-drag-source` | Wraps draggable content; pairs with `cf-drop-zone` (see [drag-and-drop](../patterns/meta/drag-and-drop.md)) | `$cell` |
| `cf-draggable` | Absolutely-positioned draggable container (x/y) | |
| `cf-drop-zone` | Droppable region emitting `cf-drop` events (see [drag-and-drop](../patterns/meta/drag-and-drop.md)) | |
| `cf-empty-state` | Centered, muted placeholder for empty lists (see [cf-empty-state](#cf-empty-state)) | |
| `cf-fab` | Morphing floating action button that expands into a panel | |
| `cf-field` | Labeled field wrapper: muted label, optional required/error/help text (see [cf-field](#cf-field)) | |
| `cf-file-download` | File download button (encapsulates blob/anchor download) | `$data`, `$filename` |
| `cf-file-input` | Generic file upload to the space's blob store (see [files](../capabilities/files.md)) | |
| `cf-form` | Transactional form wrapper buffering field writes until submit (see [cf-form](#cf-form)) | |
| `cf-fragment` | Transparent wrapper element (`display: contents`) | |
| `cf-google-oauth` | Google OAuth login (wrapper over `cf-oauth`) | `$auth` |
| `cf-grid` | CSS Grid layout | |
| `cf-heading` | Theme-compliant heading replacing `h1`–`h6` | |
| `cf-hgroup` | Horizontal group with automatic gap management | |
| `cf-hover-card` | A card that appears beside its content on hover or focus (see [cf-hover-card](#cf-hover-card)) | |
| `cf-hover-reveal` | Content whose `actions` slot appears on hover or focus (see [cf-hover-reveal](#cf-hover-reveal)) | |
| `cf-hscroll` | Horizontal scroll container | |
| `cf-hstack` | Horizontal stack layout (flexbox) (see [stacks](#cf-vstack--cf-hstack)) | |
| `cf-iframe` | Sandboxed guest with explicit cell, stream, SQLite, service, or presence-room capabilities, bound as one record of cells, and static `assets` (see [iframe-first patterns](../ai/iframe-pattern-guide.md)) | `$context` |
| `cf-image` | Image from raw `bytes` and a `media-type`, or from a blob reference `{ space, id }` (see [files](../capabilities/files.md)) | |
| `cf-image-input` | Image capture/upload with compression and camera support | |
| `cf-input` | Text input with validation and reactive binding | `$value` |
| `cf-input-otp` | One-time-password input with individual digit fields | |
| `cf-kbd` | Inline keyboard hint element | |
| `cf-keybind` | Declarative keyboard shortcut listener | |
| `cf-label` | Form field label with accessibility features | |
| `cf-line-mark` | Line mark rendered inside `cf-chart` | `$data` |
| `cf-link` | Navigation link that emits `cf-route-change` for `cf-router` | |
| `cf-link-preview` | Rich link preview card for a URL | |
| `cf-list-item` | Generic list row (SwiftUI-List inspired) | |
| `cf-loader` | Inline spinner for pending async operations | |
| `cf-location` | Geolocation capture (single or continuous) | `$location` |
| `cf-map` | Interactive Leaflet/OpenStreetMap map (see [cf-map](#cf-map)) | `$value`, `$center`, `$zoom`, `$bounds` |
| `cf-markdown` | Renders markdown with syntax highlighting and copy buttons; safe for untrusted content, and raw HTML written into the markdown is not rendered | `$content` |
| `cf-message-beads` | Compact bead visualization of a message history | `$messages` |
| `cf-message-input` | Input + send button combo for chat-style item entry; emits a synthetic (untrusted) `cf-send` event, so use `cf-submit-input` when the submit must authorize an owner-protected write | |
| `cf-modal` | Accessible modal dialog with bottom-sheet presentation mode | `$open` |
| `cf-oauth` | Generic OAuth authentication | `$auth` |
| `cf-owner-view` | Sets a per-user presentation predicate from the runtime's acting principal and a stored creator attestation (see [owner view](#cf-owner-view)) | `$originator`, `$result` |
| `cf-pattern-install` | Button that installs one pattern onto one loom and says so in its own words ("Install “title” onto loom"); its real (trusted) click carries the surface's UI integrity, and it takes no text for its button (see [cf-pattern-install](#cf-pattern-install)) | |
| `cf-picker` | Carousel selection over cells with `[UI]` | `$items`, `$selectedIndex` |
| `cf-piece` | Provides piece context to child components | |
| `cf-profile-badge` | The blessed, trusted way to render a profile identity (avatar + name + the generative verification seal — an aura ring derived from the owner's DID and, for a profile, its space, + cursor glint, no shield icon); navigable to the profile. Variants `full`/`chip`/`circle`/`hero` + `size`/`noNavigate` attrs (CT-1761). Prefer it over a bare name/avatar anywhere an identity appears. | `$profile` |
| `cf-progress` | Progress bar, determinate or indeterminate | |
| `cf-prompt-input` | Multiline prompt input with `@`-mentions, attachments, voice | `$mentionable`, `$model` |
| `cf-question` | Asks a single question and collects the answer | |
| `cf-radio` | Single radio button used within `cf-radio-group` | |
| `cf-radio-group` | Radio group; declarative `items` or slotted `cf-radio` | `$value` |
| `cf-render` | Renders a cell containing a piece pattern at a UI variant — `full`/`chip`/`tile` (see [cf-render](#cf-render)) | `$cell`, `variant` |
| `cf-resizable-handle` | Drag handle between resizable panels | |
| `cf-resizable-panel` | Individual panel within a resizable panel group | |
| `cf-resizable-panel-group` | Container managing resizable panels and handles | |
| `cf-router` | Routes `cf-route-change` events into a path cell | `$path` |
| `cf-screen` | Full-height layout with header/main/footer slots (see [cf-screen](#cf-screen)) | |
| `cf-scroll-area` | Scrollable container with custom-styled scrollbars | |
| `cf-secret-viewer` | Trusted UI for revealing secret strings | `$value` |
| `cf-select` | Dropdown taking `{ label, value }` items — not `<option>` elements | `$value` |
| `cf-separator` | Visual divider line between content sections | |
| `cf-shelf` | A surface for what is private to its viewer, checked by the renderer (see [cf-shelf](#cf-shelf)) | |
| `cf-share-snapshot` | Native confirmation of an exact JSON snapshot and runtime-verified audience (see [snapshot sharing](#cf-share-snapshot)) | `$source`, `$recipient`, `$result` |
| `cf-shared-from` | Marks one person's data shared with everyone here, by a label the renderer verifies (see [cf-shared-from](#cf-shared-from)) | `$source`, `$profile` |
| `cf-skeleton` | Animated loading placeholder | |
| `cf-slider` | Range input slider | `$value` |
| `cf-space-create` | Label field + create button that creates a new space owned by the signed-in identity, with a random DID, and adds it to that identity's Home space list; fires `cf-space-created` with `{ did, label }`; the label is the entry's name | |
| `cf-space-link` | Renders a space as a clickable navigation pill; opens the space by `spaceDid` when given, else by the legacy `spaceName` | |
| `cf-submit-input` | Text field (or, with `multiline`, a textarea) + submit button whose real (trusted) click carries the typed text as `event.target.value` with the surface's UI integrity, so it can authorize an owner-protected runtime write; prefer over `cf-message-input` when the submit gesture must be trusted | `$draft` |
| `cf-suggestions` | Draws the ranked suggestion cards anchored at one thing, at a fixed size; emits take and seen events for the host to bind (see [cf-suggestions](#cf-suggestions)) | `$items`, `$about` |
| `cf-svg` | Renders SVG content from a string; safe for untrusted content, and anything that would run script is dropped | |
| `cf-switch` | Toggle switch for binary on/off state | `$checked` |
| `cf-tab` | Individual tab button used within `cf-tab-list` | |
| `cf-tab-bar` | Fixed navigation bar for app-like UIs (with `cf-tab-bar-item`) | `$value` |
| `cf-tab-bar-item` | Individual item within `cf-tab-bar` (value, label, icon) | |
| `cf-tab-list` | Container for tab buttons | |
| `cf-tab-panel` | Content panel associated with a tab | |
| `cf-table` | Semantic table with striped/hover/bordered styling | |
| `cf-tabs` | Container managing ARIA tab navigation and panels | `$value` |
| `cf-tags` | Tag pills with add/remove functionality | |
| `cf-text` | Generic text primitive for non-label typography (see [cf-text](#cf-text)) | |
| `cf-textarea` | Multi-line text input with auto-resize and reactive binding | `$value` |
| `cf-theme` | Provides a theme to a subtree and applies CSS variables | |
| `cf-tile` | Page/item preview tile with click handling | |
| `cf-toast` | Floating ephemeral notification (inside `cf-toast-provider`) | |
| `cf-toast-provider` | Region that hosts and displays `cf-toast` notifications | |
| `cf-toggle` | Pressable toggle button with variants and sizes | |
| `cf-toggle-group` | Toggle container with single or multiple selection | |
| `cf-tool-call` | Expandable tool-call display | |
| `cf-toolbar` | Horizontal toolbar for grouping controls | |
| `cf-tools-chip` | Pill revealing a read-only tool list on hover/tap | `$tools` |
| `cf-vgroup` | Vertical group with automatic gap management | |
| `cf-voice-input` | Voice recording and transcription | `$transcription` |
| `cf-vscroll` | Vertical scroll container (snap-to-bottom, fade edges) | |
| `cf-vstack` | Vertical stack layout (flexbox) (see [stacks](#cf-vstack--cf-hstack)) | |
| `cf-webhook` | Webhook integration: receives payloads into a stream | `$inbox`, `$config` |

---

## cf-submit-input

Clicking the submit button, or pressing Enter in a single-line field, sends a
trusted click to the host's `onClick` handler. Its `target.value` is the exact
displayed text. Without a binding, the field clears after dispatching that
click, whatever the handler does with it; `initialValue` can seed it once.

With `multiline`, the field is a `<textarea>` showing `rows` lines (3 unless
given). Enter then starts a new line, and only the button submits.

The text the handler acts on is the text the click carries. A handler that reads
it from a draft cell instead can run before the draft's latest write has
reached the store, and act on an older draft.

Bind `$draft` to a writable `{ value: string; revision: string }` cell to keep
drafts across placements and let the caller decide when to clear them. The field
writes a new revision for every input edit and carries that revision as
`target.dataset.draftRevision` on the submit click. The handler stores the event's
text, and clears the bound draft in the accepting transaction only if both its
revision and value still match the event. Keep the revision when clearing its
value. A refused send leaves the draft untouched, and a newer edit survives even
when its text is identical to the submitted text. The bound field uses
`CellController` to protect pending local edits from stale deliveries.

The draft binding supplies its own initial text and controls clearing; a bound
field does not use `initialValue` or clear itself after dispatch.

## cf-pattern-install

A trusted surface places it where a tap must authorize installing a pattern.
Its words are its own: from `patternTitle` (or `patternId` when there is no
title), an optional `author`, and `destinationName` (left out when absent), it
shows "Install “title” by author onto loom". It takes no button text, so a
caller chooses which pattern and which loom it names but cannot make it say
anything else. The element does not know what its host's `onClick` does, so
the surface placing it passes the title of the pattern a tap installs, taken
from the same source as the action. Each name is flattened to one line, with its quotation
marks turned into apostrophes, cut short when long, and drawn in a chip of its
own, so it cannot pass for the words around it.

Wire `onClick` on the element together with `data-ui-action`, inside an
ancestor carrying `data-ui-pattern` and `data-ui-event-integrity`, as with
`cf-submit-input`. The button is a native `<button>`, so Enter and Space on it
are trusted clicks as a pointer tap is. Only a trusted click on the enabled
button reaches the host's `onClick`: a scripted click, a click on the host's
box around the button, and a second click before the first has been handled
are stopped by a capture listener on the host. The pattern
catalog's `GetItButton` (`patterns/system/pattern-catalog/`) is the caller.

## cf-form

`cf-form` provides a "write gate" for transactional form submission:

- Fields buffer writes locally instead of immediately writing to cells
- On submit, all buffered values are validated and flushed atomically, then
  `cf-submit` is emitted
- On reset (`cf-button type="reset"` or `form.reset()`), buffered changes are
  discarded and fields restore their initial cell values
- Works for both "create" (fresh staging cell) and "edit" (existing cell) modes

All form-compatible fields (`cf-input`, `cf-select`, `cf-checkbox`,
`cf-textarea`) share the same behavior: **outside** `cf-form` they write to
the bound cell immediately; **inside** `cf-form` they buffer until submit.

```tsx
// Shown as JSX element children.
<cf-form oncf-submit={handleSubmit}>
  <cf-input name="email" $value={data.key("email")} required />
  <cf-button type="submit">Save</cf-button>
</cf-form>
```

### Create mode

Bind fields to a staging cell, then copy to the collection on submit:

```tsx
// Shown for illustration only.
const formData = new Writable({ name: "", email: "" });

<cf-form
  oncf-submit={handler((_, { formData, collection }) => {
    // cf-form flushes buffers to cells before emitting cf-submit,
    // so we can read the complete, typed object directly.
    // IMPORTANT: Copy the object to avoid sharing references!
    collection.push({ ...formData.get() });
  }, { formData, collection })}
>
  <cf-input name="name" $value={formData.key("name")} required />
  <cf-input name="email" $value={formData.key("email")} type="email" />
  <cf-button type="submit">Create</cf-button>
</cf-form>;
```

**The copy trap:** always copy with `{ ...formData.get() }` when adding to a
collection. The staging cell is reused between submissions, so pushing the same
object reference would make all items share the same data.

### Edit mode

Bind fields to a pointer (`Writable<Person>`) instead of using indices; on
submit, values are flushed to the bound cell:

```tsx
// Shown at module scope.
export const EditPerson = pattern<{ person: Writable<Person> }, { [UI]: VNode }>(
  ({ person }) => ({
    [UI]: (
      <cf-form oncf-submit={closeModal}>
        <cf-input name="name" $value={person.key("name")} required />
        <cf-input name="email" $value={person.key("email")} type="email" />
        <cf-button type="submit">Save</cf-button>
        <cf-button type="reset">Cancel</cf-button>
      </cf-form>
    ),
  }),
);
```

When choosing which item to edit from a list, store the pointer and find it
with `equals()` (see [two-way-binding](../patterns/two-way-binding.md)), not
array indices, which drift when lists change.

### Events and best practices

- `cf-submit` — emitted after validation passes and buffers are flushed. It
  carries no detail: handlers read from the bound cell directly (type-safe).
  It is cancelable; `preventDefault()` keeps a form with an `action` from
  submitting natively.
- `cf-form-invalid` — emitted when submit is attempted but validation fails;
  detail carries `{ errors: Array<{ element, message? }> }`.
- Fields use HTML5 constraint validation by default.
- When using `cf-modal` around a form, bind `$open` to a `Writable<boolean>`
  (not a `computed`) so the modal can update state.

Contributor-facing internals (FormFieldController, file organization, design
decisions) live in
[`runtime/ui/docs/forms-internals.md`](../../../runtime/ui/docs/forms-internals.md).

---

## cf-field

`cf-field` is a layout/typography wrapper for labeled form fields. It replaces
the hand-rolled label-above-control stack repeated throughout patterns:

```tsx
// Shown for illustration only.
// Before
<cf-vstack gap="1">
  <label style={{ fontSize: "12px", color: "#6b7280" }}>Email</label>
  <cf-input type="email" $value={address} />
</cf-vstack>

// After
<cf-field label="Email">
  <cf-input type="email" $value={address} />
</cf-field>
```

Attributes:

- `label` — small muted label rendered above the control
- `required` — appends a danger-colored asterisk to the label
- `error` — error text below the control in the danger color (replaces `help`
  while set)
- `help` — muted helper text below the control

The default slot takes any control (`cf-input`, `cf-select`, `cf-textarea`,
…). All colors and sizes come from theme tokens, so fields adapt to the
ambient `cf-theme`.

```tsx
// Shown as JSX element children.
<cf-field label="Username" required error={usernameError}>
  <cf-input $value={username} placeholder="Pick a username" />
</cf-field>

<cf-field label="Bio" help="Shown on your public profile.">
  <cf-textarea $value={bio} />
</cf-field>
```

Notes:

- `cf-field` is presentation only — it renders whatever `error` string it is
  given. Validation logic and submit gating belong to
  [`cf-form`](#cf-form) or the pattern.
- Shadow DOM prevents a native `for`/`id` association with the slotted
  control, so clicking the label focuses (and for custom elements, clicks)
  the first slotted element instead — same approach as `cf-label`. For full
  assistive-technology support, also set `aria-label` on the control itself.

---

## cf-render

Renders pattern instances for composition.

```tsx
// Shown at module scope.
import SubPattern from "./sub-pattern.tsx";

const subView = SubPattern({ items });

// Three equivalent ways:
<cf-render $cell={subView} />   // Most explicit
{subView}                        // Direct interpolation
<SubPattern items={items} />     // JSX syntax
```

**Use `$cell`, not `piece` or `pattern` attribute.**

Multiple patterns sharing data:

```tsx
// Shown inside a pattern body.
const listView = ListView({ items });
const gridView = GridView({ items });

<div style={{ display: "flex", gap: "1rem" }}>
  <cf-render $cell={listView} />
  <cf-render $cell={gridView} />
</div>
// Both views stay in sync automatically
```

See [composition](../patterns/composition.md) for more on pattern composition.

A piece bound to `cf-render` with `$cell` passes the same confidentiality gates
as when it is opened by its address, so what the viewer may not see renders as
the policy placeholder in the same places. The exceptions:

- A piece whose own document the viewer may not see shows nothing at all, where
  opening it shows the placeholder.
- A piece in a space the viewer cannot reach right now, as after being removed
  from it or before a grant arrives, shows the "Access unavailable"
  placeholder that any content of that space shows, and shows the piece again
  once the space is back in reach.
- A `cf-cfc-render-boundary` that only declassifies does not reach into the
  piece: what it would release shows as the placeholder. A boundary that also
  lowers the ceiling falls under the next item.
- Inside a `cf-cfc-render-boundary` that lowers the ceiling, or a
  `cf-cfc-authorship` that verifies text integrity, `cf-render` shows a piece
  only when the boundary's ceiling admits everything the piece reaches, and
  nothing otherwise. A nested render does not verify text integrity, so under
  an authorship boundary the piece's own text shows whether or not it carries
  the required endorsement.
- Inside a `cf-shelf`, or on an element carrying `shelfMark`, `cf-render`
  shows a piece only when everything the piece reaches is the viewer's alone.
  A piece's own view is stored without a label, so in practice a piece does
  not show inside a Shelf. Put the Shelf inside the piece.

Showing a piece bound to `cf-render` (full, its exported tile or chip, or the
default tile) opens it the way navigating to it does, so a view computed for
the viewer renders, and the piece keeps running after the display goes, as an
opened one does. The default chip only names the piece and opens nothing.

`cf-picker` shows each of its `$items` through a `cf-render` of its own, so
each item passes the same gates as a piece bound to `cf-render`, with the same
exceptions. Where a `cf-render` would show nothing for one item, the picker
shows nothing at all, since it is handed the whole list or none of it, and
where the list or an item lies in a space out of reach, the picker shows the
"Access unavailable" placeholder in its place.
`cf-map` shows each marker's and circle's `popup` the same way. Where the
`$value`'s type holds each popup as a cell, each popup passes the gates of a
piece bound to `cf-render`; otherwise the map reads everything its popups
reach, and shows its value only when the viewer may see all of it.

[Render-boundary composition](../../specs/cfc-render-boundary-composition.md)
holds the rules.

### UI variants (CT-1321)

A piece can expose a **size spectrum** of renderings as optional sibling output
keys, addressed by symbols vended from `commonfabric`:

| Variant | Output key | Symbol | Use |
| --- | --- | --- | --- |
| `full` | `"$UI"` | `UI` | Standalone rendering — the default, and the universal floor. |
| `chip` | `"$CHIP_UI"` | `CHIP_UI` | Inline rendering for text and lists. |
| `tile` | `"$TILE_UI"` | `TILE_UI` | Gallery/grid card. |

Pick a variant with the `variant` attribute (default `"full"`):

```tsx
// Shown as JSX element children.
<cf-render $cell={piece} variant="full" />   // default — standalone
<cf-render $cell={piece} variant="chip" />   // inline
<cf-render $cell={piece} variant="tile" />   // gallery/grid tile
```

**Failover — every piece renders at every variant.** When a piece doesn't
export the requested variant key, `cf-render` substitutes a per-variant platform
default:

- `chip` → a chip showing the piece's `[NAME]` and the short form of its id,
  which navigates to the piece when clicked and drags it as a `cf-cell-link`
  does. The name is a render of its own, so a name the viewer may not see shows
  as the policy placeholder.
- `tile` → the full `[UI]` rendered small at ~0.5 scale, clipped to a static
  preview and clickable to navigate to the piece (like `cf-cell-link`).

Because `full`/`[UI]` is the universal floor, a piece that exports only `[UI]`
still renders correctly at `chip` and `tile`.

A piece exports a variant when its own document holds any value at the key,
`null` included: `cf-render` decides by whether the key holds something, not by
what it holds, so a key holding `null` renders as an empty variant rather than
the default. Leave the key out to get the default.

A `cf-render` with no cell shows nothing of its own, only the "Access
unavailable" placeholder while its cell's space is out of reach; it shows its
loading state only while the cell it holds is rendering.

A pattern exports the spectrum by returning the sibling keys:

```tsx
// Shown for illustration only.
import { CHIP_UI, NAME, pattern, TILE_UI, UI } from "commonfabric";

export default pattern(({ title }) => ({
  [NAME]: title,
  [UI]: <FullView title={title} />,      // standalone (always provide this)
  [CHIP_UI]: <InlineChip title={title} />, // optional inline
  [TILE_UI]: <GridTile title={title} />,   // optional gallery tile
}));
```

`pattern()` types these variant keys at its return position: each is a `VNode`
or a `JSXElement` (a renderable sub-piece), or a reactive value of one, so a
value of the wrong shape under `[UI]`, `[CHIP_UI]` or `[TILE_UI]` is a compile
error at the pattern.

See `patterns/examples/ui-variants/ui-variants-demo.tsx` for a full example.

> Note: `sidebarUI` is a shell composition **slot**, a separate concept from
> size variants. Other exported subviews such as `settingsUI` are
> application-level conventions; the shell does not consume `fabUI`. A vended
> `uiVariant()` helper for render paths outside `cf-render` is a planned
> follow-up and does not exist yet.

### Views a host draws itself

A rendering is not the only thing a piece can offer. `[VIEWS]` is a single
output key holding **named groups of facts and streams** for a host that draws
with its own toolkit instead of rendering VDOM — a native application, say, or
one built on a different renderer. It is a sibling concept to the variants
above rather than a member of them: not a size, and not a shell slot.

One key rather than one key per view is what keeps discovery cheap: a host
learns what is on offer in one round, where probing well-known names one at a
time would make the common case slow. Two different schemas carry that, and
telling them apart is the thing to get right.

- **The pattern's own result schema** names every group and everything in it.
  A pattern declares `[VIEWS]` as the groups it offers — `{ inboxView:
  InboxView }` — and the emitted schema carries each group by name, each
  member's type, and each `Stream<T>`'s payload schema, which is where a host
  reads the event contract from. Declaring the field `unknown` instead is a
  compile error at the root of a result, for the same reason it is one under
  `[UI]`: see [`unknown`](../concepts/types-and-schemas/unknown.md).
- **A consumer's demand schema** is what that host reads with, and it is free
  to ask for less. Below the root, a consumer may describe a group as
  `unknown` and receive an opaque reference in place of the derived value —
  which is how a host learns *which* groups are on offer without the runtime
  computing any of them, and then reads for real only the one it will draw.

```tsx
import {
  handler,
  NAME,
  pattern,
  type Stream,
  UI,
  VIEWS,
  type Writable,
} from "commonfabric";

interface ThreadRow {
  at: number;
  title: string;
}

interface InboxView {
  threads: ThreadRow[];
  forQuery: string;
  setSearch: Stream<{ query: string }>;
}

const setSearch = handler<{ query: string }, { query: Writable<string> }>(
  ({ query }, state) => state.query.set(query),
);

export default pattern<
  { threads: ThreadRow[]; query: Writable<string> },
  { [NAME]: string; [VIEWS]: { inboxView: InboxView } }
>((state) => ({
  [NAME]: "Inbox",
  // The floor, reading the same values a host would draw itself.
  [UI]: <div>{state.query}</div>,
  // Every offered group, under one key.
  [VIEWS]: {
    inboxView: {
      threads: state.threads,
      forQuery: state.query,
      setSearch: setSearch(state),
    },
  },
}));
```

`pattern()` types `[VIEWS]` as an object and no further: what a group holds is
the pattern's to declare and its consumer's to demand through a schema. Two
properties of a group follow from who draws it.

- **`[UI]` stays the floor.** A host that knows none of the offered groups —
  or holds a schema the value does not satisfy — renders `[UI]`, so a piece
  that offers a group exports a complete `[UI]` as well.
- **A group carries facts, not renderings.** A timestamp beside any label it
  also offers, a count beside any "show 40 earlier", a named tint rather than a
  colour. A host that formats in its own idiom needs the fact; one that cannot
  still has the label.

A group is named output like any other, so nothing here needs a new mechanism:
TypeScript checks it, `resultSchema` carries it — streams and their payload
schemas included — and a member declared for one host under design reaches no
other host, because a reader receives only what its own demand declares.

### The piece context menu

Right-clicking a rendered piece opens `cf-piece-menu` for it. **View source**
shows the piece's retained authored files. **Origin and history** shows its
active origin and recorded source revisions. **Clone fresh piece into new
space** creates a space with a random DID, lists it in the user's Home space
list under the label `Piece copy`, copies the piece into it with default input
data, and opens the copy by the space's DID. A clone that fails takes the space
back out of the Home space list. **Clone piece and copy data into new space**
instead seeds the copy with detached snapshots of the selected piece's current
input and stateful internal data. Computed values are recomputed in the new
space. Data linked from another space is rejected because it cannot be captured
atomically. Both actions show their progress and any failure in a dialog. A
detached piece becomes the copy's origin. A piece that already follows an origin
passes that origin to the copy. A followed piece also has **Stop following
source**, which keeps the exact current source and clears the origin. Historical
entries can restore their retained source version or resume following their
earlier origin. Each entry links to its exact retained source. A mutable Fabric
piece origin links to that piece in its own space, and the space fact links to
the space's default piece. The menu warns before applying a structurally
incompatible historical source. Its confirmation remains bound to the exact
candidate that produced the warning.

**Data** shows the piece's argument and result values (both stay live while
the menu is open; linked cells appear as `{"@cell": …}` stubs), and
**Actions** lists the handler streams the piece's declared argument and
result schemas carry and dispatches an event to one, with an optional JSON
payload. A handler only appears if the stream is declared in the pattern's
output (or argument) type — the schema'd read is closed-world, so a handler
returned at runtime behind an index signature is invisible to it. Dispatches
from the menu are accepted-for-delivery acknowledgments (the commit is
asynchronous) and are not renderer-trusted, so a handler gated on UI
provenance will refuse them.

The piece-specific entries are followed by a divider and **Space access
rights...**. That dialog lists the space ACL for every reader. A principal with
`OWNER` access can add identities, change their `READ`, `WRITE`, or `OWNER`
capability, and remove entries. The memory server validates every change and
requires the ACL to retain at least one concrete owner.

The menu comes with `cf-render`. Importing the component registers it. It mounts
itself on `document.body` so a piece's clipping or a tile's scaling cannot reach
it. While the menu or one of its panels is open, the addressed piece carries an
animated light sweep and soft color glow. The visual layer sits over the piece,
does not receive pointer events, and does not change its size or layout. The
menu closes if that renderer disconnects or begins showing another piece.

The innermost rendered piece claims the click, so right-clicking a tile inside a
piece addresses the tile. Three cases keep the browser's own menu instead: a
click on a text entry, a click held with Shift, and a `cf-render` whose cell is a
value inside a piece rather than a whole piece.

Before opening, `cf-render` announces the click as `cf-piece-context-menu`; a host
can cancel that event to show its own menu for the piece instead. The seam is
written up in [host-embedding.md §3a](../../features/host-embedding.md).

---

## cf-screen

Full-height app layout with pinned header, auto-scrolling main area, and pinned
footer. Use instead of `<div style={{ height: "100%" }}>` which doesn't work
(parent has no explicit height).

Content in the default slot scrolls automatically when it overflows. Use
`cf-vscroll` inside `cf-screen` only when you need snap-to-bottom (chat),
fade-edges, or a styled/hidden scrollbar.

```tsx
// Shown for illustration only.
// Simple case — main area scrolls automatically
<cf-screen>
  <cf-heading slot="header" level={2}>Title</cf-heading>
  <cf-vstack gap="4" padding="4">
    {items}
  </cf-vstack>
</cf-screen>

// Chat case — snap-to-bottom + fade-edges
<cf-screen>
  <cf-heading slot="header" level={2}>Chat</cf-heading>
  <cf-vscroll flex snapToBottom fadeEdges>
    {messages}
  </cf-vscroll>
  <cf-message-input slot="footer" />
</cf-screen>
```

---

## cf-empty-state

Centered, muted placeholder for empty lists and regions. Use instead of ad-hoc
`<div style="text-align: center; color: ...; padding: 2rem;">` blocks.

The message comes from the `message` attribute (simple case) or the default
slot. Optional `icon` and `action` slots render above and below the message.

```tsx
// Shown inside a pattern body.
// Simple case — message attribute
{items.get().length === 0
  ? <cf-empty-state message="No items yet. Add one below!" />
  : null}

// With icon and a call to action
<cf-empty-state>
  <span slot="icon">📋</span>
  Your shopping list is empty.
  <cf-button slot="action" size="sm" onClick={addItem}>
    Add first item
  </cf-button>
</cf-empty-state>
```

---

## cf-hover-card

A small card that appears beside its content while the pointer rests on the
content or focus is inside it, as a reaction count shows who reacted. What the
card shows goes in the `card` slot. The card sits above the content, or below
when there is no room above, in the browser's top layer, so no ancestor that
clips its overflow can cut it off, and it follows the content as the page
scrolls. It hides when the pointer and focus have both left. The pointer cannot
reach the card, so what it shows is for reading, not for clicking; to have it
read as a description of its content, point `aria-describedby` from the content
to the element in the `card` slot.

Showing and hiding is the component's own, so hovering runs no handler and
writes no state.

```tsx
// Shown as JSX element children.
<cf-hover-card>
  <cf-button size="sm" aria-describedby="cats-reactors">😺 2</cf-button>
  <cf-vstack id="cats-reactors" slot="card" gap="1">
    <cf-text>Alice</cf-text>
    <cf-text>Bob</cf-text>
  </cf-vstack>
</cf-hover-card>
```

---

## cf-hover-reveal

Content with controls that appear while the pointer rests on it or focus is
inside it, as a chat message shows its reaction button. The controls go in the
`actions` slot and stay laid out while hidden, so revealing them never moves
the content. Set `revealed` to keep them shown, for instance while a picker
they opened is still open. On a device that cannot hover, they are always
shown.

The reveal is the component's own CSS, so hovering runs no handler and writes
no state.

```tsx
// Shown inside a pattern body.
const pickerOpen = new Writable.perSession(false);
const togglePicker = action(() => pickerOpen.set(!pickerOpen.get()));

<cf-hover-reveal revealed={pickerOpen}>
  <cf-text>Lunch at noon?</cf-text>
  <cf-button slot="actions" size="sm" onClick={togglePicker}>
    React
  </cf-button>
</cf-hover-reveal>
```

---

## cf-text

Generic text primitive for non-label typography: captions, helper copy,
metadata, descriptions. Use `cf-label` only when text labels a specific
control.

- `variant` — typography role: `caption`, `body-compact`, `body` (default),
  `body-large`, `heading-sm`, `heading-md`, `heading-lg`
- `tone` — semantic color: `default`, `muted`, `tertiary`, `disabled`,
  `primary`, `success`, `warning`, `error`
- `block` — render as block text instead of inline text
- `truncate` — clip overflowing text to a single line with an ellipsis. Use
  instead of ad-hoc
  `style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap;"`.
  `truncate` implies block display, so combining it with `block` is allowed
  but redundant. The host also gets `min-width: 0` so it shrinks and
  truncates correctly inside flex rows like `cf-hstack`.

```tsx
// Shown inside a pattern body.
// Truncated note next to fixed-width siblings in a row
<cf-hstack gap="2" align="center">
  <cf-text truncate tone="muted">{item.notes}</cf-text>
  <cf-badge size="xs">{item.status}</cf-badge>
</cf-hstack>
```

---

## cf-vstack / cf-hstack

Vertical and horizontal flexbox stacks. Shared layout props:

- `gap` — space between items (`0`–`24` numeric scale or `xs`–`xl`)
- `align` — cross-axis alignment: `start`, `center`, `end`, or `stretch`;
  `cf-hstack` also accepts `baseline`
- `justify` — main-axis alignment: `start`, `center`, `end`, `between`, `around`,
  or `evenly` (for example, `justify="between"` separates two items)
- `reverse` — reverse the direction (`wrap` is cf-hstack only)
- `padding` — uniform padding around the stack (same scale as `gap`)
- `px` / `py` — horizontal / vertical axis padding (same scale)
- `pt` / `pr` / `pb` / `pl` — single-side padding (same scale)

Padding precedence: single-side props (`pt`/`pr`/`pb`/`pl`) override the axis
props (`px`/`py`) on their side, which override the uniform `padding`. Use
these instead of inline `style="padding-top: ..."` overrides.

```tsx
// Shown for illustration only.
// Uniform padding, but tighter on top
<cf-vstack gap="2" padding="4" pt="2">
  {items}
</cf-vstack>

// Axis-only padding
<cf-hstack gap="2" px="4" py="1">
  {toolbarButtons}
</cf-hstack>
```

---

## cf-map

Interactive map component using Leaflet with OpenStreetMap tiles. No API key required.

### Properties

| Property | Type | Default | Description |
|----------|------|---------|-------------|
| `value` / `$value` | `MapValue \| Writable<MapValue>` | `{}` | Map data with markers, circles, polylines |
| `center` / `$center` | `LatLng \| Writable<LatLng>` | San Francisco | Map center coordinates (bidirectional) |
| `zoom` / `$zoom` | `number \| Writable<number>` | `13` | Zoom level 0-18 (bidirectional) |
| `bounds` / `$bounds` | `Bounds \| Writable<Bounds>` | - | Visible map bounds (bidirectional) |
| `fitToBounds` | `boolean` | `false` | Auto-fit to show all features |
| `interactive` | `boolean` | `true` | Enable pan/zoom |

### Types

```tsx
// Shown at module scope.
interface LatLng { lat: number; lng: number; }
interface Bounds { north: number; south: number; east: number; west: number; }

interface MapValue {
  markers?: MapMarker[];
  circles?: MapCircle[];
  polylines?: MapPolyline[];
}

interface MapMarker {
  position: LatLng;
  title?: string;
  description?: string;
  icon?: string;        // Emoji or icon name
  popup?: Reactive<any>; // Advanced: pattern reference for rich popup
  draggable?: boolean;
}

interface MapCircle {
  center: LatLng;
  radius: number;       // meters
  color?: string;
  fillOpacity?: number;
  strokeWidth?: number;
  title?: string;
  description?: string;
  popup?: Reactive<any>;
}

interface MapPolyline {
  points: LatLng[];
  color?: string;
  strokeWidth?: number;
  dashArray?: string;   // e.g., "5, 10" for dashed
}
```

### Events

| Event | Detail | Description |
|-------|--------|-------------|
| `cf-click` | `{ lat, lng }` | Map background clicked |
| `cf-bounds-change` | `{ bounds, center, zoom, userInitiated }` | Viewport changed; `userInitiated` is true when a person moved the map, false when cf-map did (bound values, fitting, resize) |
| `cf-marker-click` | `{ marker, index, lat, lng }` | Marker clicked |
| `cf-marker-drag-end` | `{ marker, index, position, oldPosition }` | Marker drag completed |
| `cf-circle-click` | `{ circle, index, lat, lng }` | Circle clicked |

**Note:** Polylines do not emit click events. For clickable segments, use circles as waypoints.

**Who moves the map:** while a person is dragging, zooming, or gliding after a drag, cf-map holds its own moves (a feature fit, a bound `center`/`zoom`/ `bounds` value) until their move ends. The person's view then wins: a refit set off by changed features and any queued bound value are dropped, while a fit asked for meanwhile (turning `fitToBounds` on) still runs. The first bound `bounds` value the map is given, the stored view, applies ahead of a bound `center`/`zoom`, whether it is there at mount or loads later; while `fitToBounds` is on, the fit to the features wins over it. Later `bounds` values always apply.

### Usage

```tsx
// Shown for illustration only.
// Simple: Display locations
const mapData = {
  markers: stores.map(store => ({
    position: { lat: store.lat, lng: store.lng },
    title: store.name,
    icon: "📍"
  }))
};
<cf-map $value={mapData} fitToBounds />

// Interactive: Click to add marker
<cf-map
  $value={mapData}
  oncf-click={(e) => {
    markers.push({
      position: { lat: e.detail.lat, lng: e.detail.lng },
      title: "New Location",
      draggable: true
    });
  }}
/>

// Draggable markers
<cf-map
  $value={mapData}
  oncf-marker-drag-end={(e) => {
    markers.key(e.detail.index).key("position").set(e.detail.position);
  }}
/>

// Coverage areas with circles
const mapData = {
  circles: areas.map(area => ({
    center: { lat: area.lat, lng: area.lng },
    radius: area.radiusMeters,
    color: area.available ? "#22c55e" : "#ef4444",
    fillOpacity: 0.2,
    title: area.name
  }))
};

// Route visualization
const mapData = {
  polylines: [{
    points: route.waypoints,
    color: "#3b82f6",
    strokeWidth: 4
  }],
  markers: [
    { position: route.start, icon: "🚀" },
    { position: route.end, icon: "🏁" }
  ]
};
```

### Notes

- **Bundle size:** Leaflet adds ~40KB gzipped
- **Zoom range:** 0 (world) to 18 (street level)
- **Default center:** San Francisco (37.7749, -122.4194)
- **Emoji markers:** Use any emoji as the `icon` property
- **Rich popups:** Pass a pattern reference via `popup` for interactive popup content

---

## cf-chart

SVG charting components. Compose mark elements inside a `cf-chart` container.

### Elements

- **`cf-chart`** - Container that discovers child marks, computes scales, renders SVG
- **`cf-line-mark`** - Line series
- **`cf-area-mark`** - Filled area
- **`cf-bar-mark`** - Bar/column chart
- **`cf-dot-mark`** - Scatter/dot plot

### cf-chart Properties

| Property | Type | Default | Description |
|----------|------|---------|-------------|
| `height` | `number` | `200` | Chart height in px. Width fills container. |
| `marks` / `$marks` | `MarkConfig[]` | `[]` | Programmatic marks (rendered below children) |
| `xAxis` | `boolean` | `false` | Show x-axis |
| `yAxis` | `boolean` | `false` | Show y-axis |
| `xType` | `"linear"\|"time"\|"band"` | auto | Scale type (auto-detected from data) |
| `yType` | `"linear"\|"log"` | auto | Y scale type |
| `xDomain` | `[min, max]` | auto | Override x domain |
| `yDomain` | `[min, max]` | auto | Override y domain |
| `crosshair` | `boolean` | `true` | Show crosshair on hover |

### Mark Properties (shared)

| Property | Type | Default | Description |
|----------|------|---------|-------------|
| `data` / `$data` | `number[]\|object[]` | required | Data array |
| `x` | `string` | index | Key for x accessor |
| `y` | `string` | value | Key for y accessor |
| `color` | `string` | `"#6366f1"` | Stroke/fill color |
| `label` | `string` | - | Label for tooltip |

**cf-line-mark** adds: `strokeWidth` (default 2), `curve` (`"linear"`, `"step"`, `"monotone"`, `"natural"`)

**cf-area-mark** adds: `opacity` (default 0.2), `curve`, `y2` (baseline)

**cf-bar-mark** adds: `opacity` (default 1), `barPadding` (0-1, default 0.2)

**cf-dot-mark** adds: `radius` (default 3)

### Events

| Event | Detail | Description |
|-------|--------|-------------|
| `cf-hover` | `{ x, y, dataX, dataY, nearest }` | Mouse over chart |
| `cf-click` | `{ x, y, dataX, dataY, nearest }` | Chart clicked |
| `cf-leave` | `{}` | Mouse left chart |

### Usage

```tsx
// Shown for illustration only.
// Sparkline (inline, no axes)
<cf-chart height={24} style="width: 80px;">
  <cf-line-mark $data={trend} color="green" />
</cf-chart>

// Line chart with axes
<cf-chart height={200} xAxis yAxis>
  <cf-line-mark $data={prices} x="date" y="price" color="blue" label="AAPL" />
</cf-chart>

// Layered area + line
<cf-chart height={200} xAxis yAxis>
  <cf-area-mark $data={prices} x="date" y="price" color="blue" opacity={0.15} />
  <cf-line-mark $data={prices} x="date" y="price" color="blue" />
</cf-chart>

// Bar chart
<cf-chart height={200} xAxis yAxis>
  <cf-bar-mark $data={monthly} x="month" y="revenue" color="green" label="Revenue" />
</cf-chart>

// Multi-series
<cf-chart height={300} xAxis yAxis>
  <cf-line-mark $data={appl} x="date" y="price" color="blue" label="AAPL" />
  <cf-line-mark $data={goog} x="date" y="price" color="red" label="GOOG" />
</cf-chart>

// Simple number array (auto-indexed x)
<cf-chart height={100}>
  <cf-line-mark $data={[1, 3, 2, 5, 4, 7, 6]} color="#22c55e" />
</cf-chart>
```

### Notes

- **Data auto-detection:** Number arrays auto-index. String x-values use band scale. Date/ISO strings use time scale.
- **Responsive width:** Chart fills its container width. Use CSS to control.
- **Crosshair:** Enabled by default. Shows nearest data point on hover.

---

## Identity components

**Render a person with the identity components — never a bare name string or a
raw `<img>`.** A display name alone is forgeable, hard to recognize at a glance,
and inaccessible. These components give consistent treatment, an accessible name,
and (for the current viewer) a verified seal that user-space cannot forge.

| You are showing… | Use | Why |
| --- | --- | --- |
| **any participant** whose live profile cell you hold — the viewer (via `wish`) or anyone who contributed their cell on join | `cf-profile-badge` bound to that cell | trusted; draws name + avatar + a verified seal; verification attests the owner, and the seal, derived from the owner's DID and the profile's space, tells their profiles apart (a record of the person that is not a profile wears the owner's seal alone); cross-space reads resolve for every viewer (CT-1667/1687) |
| a person you hold **only a snapshot** for — a self-contained piece, or an offline remote profile space | `cf-avatar` + their name | untrusted fallback, safe for any value; needs no profile cell |
| a row that **may or may not** carry a profile — one written before the space had profiles, beside rows that do | `cf-profile-badge` with `fallback-name` | one binding for both, so nothing has to test a cell-typed field for presence; the name shows only where no profile resolves |

`cf-profile-badge` is the one preferred way to render an identity; `cf-avatar` is
the explicit fallback for when no live profile cell is available.

`fallback-name` is for the mixed case only, and it is **untrusted**: it renders
where no profile value resolved, never beside the verification seal, and never
over a profile that resolved without a name — such a profile reads as unknown
rather than borrowing the caller's string. A name a caller supplies can never
acquire the treatment a resolved cell earns, which is what makes the seal worth
reading. See
[multi-user-patterns → Presenting Identity](../patterns/multi-user-patterns.md#presenting-identity)
for the end-to-end flow (resolve the viewer, store each joiner's profile cell, mark "me").

### cf-avatar

Untrusted avatar primitive — safe for any code to render, for any person.

```tsx
// Shown for illustration only.
<cf-avatar name="Ada Lovelace" bytes={person.picture} size="sm" /> // image bytes
<cf-avatar name="Ada Lovelace" blob={face.pictureBlob} />           // a blob
<cf-avatar name="Grace Hopper" src="🦊" />                          // emoji glyph
<cf-avatar name="Alan Turing" />                                    // initials "AT"
```

- `blob`: a blob holding a raster image, `{ space, id }`, such as a profile's
  `pictureBlob`, shown as the image its space's host serves (`cf-image`'s
  `blob`). A blob that names a space and an id takes precedence over `bytes`
  and `src`.
- `bytes`: the bytes of a raster image, such as a profile's `picture`.
  Non-empty bytes take precedence over `src`.
- `src`: a `data:` URI image, an emoji/glyph, or `""`. **Only `data:` URIs render
  as an image** — `http(s)`, `blob:`, and path URLs degrade to initials and are
  never fetched (no tracking/exfil beacon).
- `name`: drives the initials fallback and the accessible label — always set it.
- `size`: `xs | sm | md | lg | xl`. `shape`: `circle | square`.

Use `cf-avatar` as the **fallback** when you hold only a snapshot of a person — a
self-contained piece, or a participant whose remote profile space is offline. When
you have the live profile cell (which you do for every participant who joined by
contributing it), prefer `cf-profile-badge`.

### cf-avatar-input

A button that picks an image file, makes it the image's centered square,
scaled to 128 pixels on each side, stores that as a blob in the blob store of
the space it is shown in, as `cf-file-input` stores a file, and fires
`cf-change` with `{ bytes: FabricBytes, blob: { space, id } }`. A profile's
edit form binds it to the profile's `setPicture` stream, which keeps the blob.
A file that is not an image, or one that cannot be stored, fires `cf-error`
with `{ message }` instead.

```tsx
// Shown for illustration only.
<cf-avatar-input oncf-change={profile.setPicture} />
```

### cf-profile-badge

Trusted presentation of **a participant's profile** — the viewer's own, or anyone
whose profile cell you stored on join. Bind a profile **cell** (not strings) via
`$profile`; it renders name + picture (or, without one, the profile's avatar
text) + a verified seal derived from the owner's
identity that user-space cannot mint. It draws the picture or the avatar text
only when the label of the cell holding it names the owner the seal shows,
alone, so a picture a visitor set is not drawn as the owner's face.

```tsx
// Shown for illustration only.
const profileWish = wish({ query: "#profile" }); // resolves the viewer's profile cell
...
<cf-profile-badge $profile={profileWish.result} size="sm" />
```

- `$profile`: a profile **cell** — the viewer's own is
  `wish({ query: "#profile" }).result` (the `.result`, not the wish object); for
  other participants, bind the profile cell they contributed to the shared roster
  on join.
- `size`: `xs | sm | md | lg | xl`.
- The verified seal only appears for a live, runtime-attested cell: a profile,
  or another record of the person whose label attests them, which wears the
  owner's seal alone (it will not show in stories or `--no-run` checks — that
  is expected, not a failure).
- **Every participant** with a stored profile cell can be badged — not just the
  viewer. Cross-space profile reads resolve for any authorized viewer (CT-1667/1687),
  so store each person's `#profile` cell in the shared `PerSpace` roster on join and
  bind `$profile={p.profile}`. See
  [multi-user-patterns → Presenting Identity](../patterns/multi-user-patterns.md#presenting-identity)
  and the live demo `patterns/examples/profile-roster-live-demo/profile-roster-live-demo.tsx`. Only fall back
  to `cf-avatar` when you deliberately hold just a snapshot.
- ⚠️ **Bind it at a STATIC `[UI]` position.** Like every `$`-bidirectional binding
  (`$value`, `$checked`, …), `$profile` must be bound where the JSX is constructed
  once — **never inside a `{computed(() => …)}` subtree**. Inside a computed the
  cell is auto-unwrapped to a plain value and the renderer throws *"Bidirectionally
  bound property $profile is not reactive"*, blanking the whole pattern. Resolve
  `wish({query:"#profile"})` once and place the badge in the static JSX; gate only
  its *siblings* reactively, or use `ifElse(cond, staticA, staticB)` as a child of a
  static wrapper. Repro:
  `patterns/dev/scope-bug-computed-vnode-blank/`; the refusal is tested in
  `runtime/runner/test/h-binding-validation.test.ts`.

---

## cf-owner-view

`cf-owner-view` checks whether the runtime's authenticated principal matches
the single root `represents-principal` attestation on `$originator`, and writes
the answer to the per-user `$result` cell, which holds a `boolean | null`:
`true` when the attestation names the acting principal, `false` when it names
another, and `null` when it is missing, unreadable, or conflicting, when the
acting principal is unknown, or before the component has decided. The component
renders no content of its own.

The component follows `$originator` through a subscription of its own that
carries labels, so a change to the label alone reaches it even when another
handle on the same cell subscribed first for the value alone. It decides when
it binds and again on each update that subscription delivers, from the label
the update carries, or from a read of the label when the update carries none.
An attestation that is not readable when the component binds, as when its
document has not loaded yet, decides the result once an update brings it, and
an update that finds the attestation no longer readable sets the result back
to `null`. The client drops an update whose value is undefined, which it treats
as a conflict that a settled value follows, so such an update decides nothing.
The component writes a decision once for each label it decides from, until the
label or the binding changes. It stops following while disconnected and
follows again once reconnected, as after a move to another parent.

The component does not use the selected `#profile`, which may represent a
different persona. The predicate selects presentation; CFC labels govern reads.

## cf-shelf

`cf-shelf` is where a pattern puts what is private to each viewer. It draws a
tinted surface and, on its top edge, a small chip: a lock and the words "Only
you". Pressing the chip shows one line: "Only you can see this. Each person
here sees their own."

A Shelf makes nothing private. The renderer checks what is put on one: a value
renders inside a Shelf only if its stored label says no one but the viewer can
read it. State a pattern keeps for a Shelf is constructed as `Private<T>`
([Private State](../patterns/multi-user-patterns.md#private-state)):

```tsx
// Shown inside a pattern body.
const draft = new Writable.perUser<Private<string>>("");
const view = (
  <cf-shelf>
    <cf-textarea $value={draft} />
  </cf-shelf>
);
```

What renders inside a Shelf:

- the pattern's own markup: its elements and the text written in its JSX;
- a `Private<T>` cell, as text, as a prop, or bound with `$value`;
- a value a `computed()` makes from a private one, including one that also
  reads shared state;
- a private value reached through a reference held in shared state.

What does not: a value with no label, a value a space's readers can read, and
a value released to a space, each of which belongs outside the Shelf. In its
place the renderer shows "Not shown: this part isn't private.", withholds the
prop or the binding, and reports `render-shelf-audience` to the console once.
While something inside is refused, the Shelf says that a part is not shown.

Branching a Shelf's content on shared state is refused in the same way: the
branch that `ifElse(shared, …)` picks is a value made from shared state. Put
the branch around the Shelf.

One private field in a row everyone shares takes the same look, and the same
check on its own bindings, from the `shelfMark` prop on the field:

```tsx
// Shown inside a pattern body.
const allergies = new Writable.perUser<Private<string>>("");
const field = <cf-input shelfMark $value={allergies} />;
```

The field takes the Shelf's tint and edge and a lock at its trailing end, and
shows the words "Only you" on its top edge while it holds focus.

`density` sets how much room the chip takes: `panel` (the default), `row` for
one row of a list, where the surface is the tint alone and the chip is the
lock alone, and `inline` for one tinted line of text led by the lock and the
words "Only you".

The tint, the edge, and the color of the lock and its words are made from the
theme's primary color. Set `--cf-shelf-accent` on a Shelf, a marked field, or
an ancestor of either to make them from another color.

The look itself proves nothing: a pattern can draw something that resembles a
Shelf. What a real `cf-shelf`, or a field carrying `shelfMark`, adds is that
the renderer has checked everything inside it. The mark is drawn by `cf-`
components; on a plain element such as `div` it is checked and not drawn.

The check is over what the Shelf shows. A pattern that copies an unlabeled
value into its markup as literal content, as a `computed()` that returns JSX
built from a value it read does, shows that copy on a Shelf.
`docs/specs/cfc-render-boundary-composition.md`, "Shelf audience", states the
rule in full.

## cf-share-snapshot

`cf-share-snapshot` reviews a copy of a source cell before releasing that copy
to another user or space. Bind `$source` to the JSON value to review,
`$recipient` to a live profile or space cell, and `$result` to a writable cell
that will receive the released cell link. In pattern JSX, set `audienceKind` to
`user` (the default) or `space`. The native HTML attribute is `audience-kind`.

The authenticated host checks the source against its runtime read ceiling. When
the host has no runtime-wide ceiling, the source must fit the confirming user's
own `User` ceiling, leaving aside prompt-family caveat clauses, which a display
admits without discharging. This permits the default shell to share the user's
private draft, or a message the user holds with its other participants, while
refusing a source labeled only for another user. The copy is readable by the user and the audience; it does not
keep the message's other participants as readers, and it keeps the source's
caveats.

The host displays the exact snapshot and the audience verified by the runtime in
a native modal dialog. Its sentences and styles are fixed host UI, and take no
theme from the page. Each field of the snapshot appears on its own line, its
name exactly as stored and its value as data in a monospace style, so a pattern
cannot pass a field name off as the dialog's own words. Empty values are named
rather than dropped, and the exact JSON sits under "Exact data". The button that
opens the dialog is a themed `cf-button`, and a pattern may set its text with
`buttonText` (attribute `button-text`, default "Review and share"), since
opening the review releases nothing. The user must confirm with a trusted
browser gesture; a scripted click cannot publish. The source stays private, and
future changes are not included in the copy. JSON
values containing links are refused.

Changing a binding, dismissing the dialog, or disconnecting the component
invalidates its preview. The runtime refuses a commit when the source or
verified audience changed after preparation. Once the released link is stored
successfully, the component emits `cf-shared` with no payload. A consuming
handler reads its bound result cell; the event does not carry source values or
identity claims.

## cf-shared-from

`cf-shared-from` marks a standing share: one person's data that their host
keeps shared with everyone in a space. The person who shared it sees "Shared".
Everyone else sees "From" and that person's profile badge, or "From someone
here" where no profile is verified for them.

```tsx
// Shown inside a pattern body.
const share = new Writable.perSpace<{ title: string }>({ title: "" });
const sharer = new Writable.perSpace<{ name: string }>({ name: "" });
const view = (
  <cf-shared-from $source={share} $profile={sharer}>
    <span>{share.key("title")}</span>
  </cf-shared-from>
);
```

The cells in that example are stand-ins: a mark is drawn only when `$source`
is, or lies inside, a standing share sheet. The pattern does not say whose
data it is, and the element reads no owner from a field. The renderer checks
three things that have to agree: the document carries the share writer's lock,
its label says one person authored it, and it sits at the address derived for
that person. It then tells the element whether that person is the viewer.

`$profile` is a hint: the profile to show for that person, as a roster passes
one. The badge is drawn only when the profile's own label says it represents
the same person. Otherwise the mark reads "From someone here", with no name.

When nothing is established, the element draws no mark and shows its content
as any element would: with no `$source`, a source that is not a standing
share, a share stored in another space than the piece being viewed, a share the viewer may
not read, or a display that does not name one viewer.

The mark names a share. It does not check what is inside it: the content
renders under the display's ordinary rules, and a pattern can put anything
there. `density` is `panel` (the default), `row` for one row of a list, or
`inline` for one line of text.

## cf-suggestions

`cf-suggestions` draws, from a ranked list of suggestion cards, only those
anchored at one thing. Bind `$items` to the list, best card first, and `$about`
to the thing whose cards to draw. Set `tags` to draw only cards carrying at
least one of those tags.

Each card is a flat row with a string `id` and these optional fields:

- `card_revision` — a string the host can re-check before acting on a take;
- `title` and `body` — the text drawn;
- `source` — a string naming who suggested it;
- `anchor` — a link to where the card is drawn inline, or null for a card drawn
  on no thing;
- `act_target` — a link to what taking the card acts on, or null;
- `about` — a JSON string of links to what the card is about, most important
  first;
- `tags` — a JSON string of the card's tags.

A card is drawn where its `anchor` names the cell `$about` resolves to: same
space, entity, scope, and path. `$about` is resolved first because a pattern
usually binds a cell that holds a link to the thing, as `item` is inside
`items.map((item) => …)`, and the element follows that link when it moves to
another thing. It draws nothing until `$about` has resolved. A card's `anchor`
is compared as the row holds it, so it names the thing itself, as intake writes
it, not a cell that links to it. A card with no `anchor` field, which has not
been through intake, is anchored at the first link of its `about`, else at its
`act_target`. A card with a null `anchor`, and
a card without a string `id`, is never drawn inline. Cards draw at a fixed size,
which `--cf-suggestions-card-width` and `--cf-suggestions-card-height` set
(at least 10rem by 5rem), spaced by `--cf-suggestions-gap`. While it draws no
card, the element takes no room.

The component performs no act. It emits two events for the host to bind, both
with detail `{ id, card_revision?, card }`. When `$items` is bound to a list,
`card` is the link to the card's row that the list holds; when it is a plain
array, `card` is the row itself:

- `cf-suggestion-take` fires when the person takes a card with its **Take**
  button. Only a trusted click counts, on a card the browser reports shown (at
  least half of it on screen) and, where the browser tracks occlusion,
  unobscured (nothing drawn over it, and no opacity, transform, or filter
  applied to it), for at least half a second as it is drawn now. A card that
  has just appeared, moved, or been rewritten starts that half second over. A
  scripted click takes nothing. The event is one the component dispatches, so
  the handler receives no gesture provenance with it: these rules decide
  whether the event fires at all. The same card can be taken more than once, so
  a host treats a repeated take as a no-op.
- `cf-suggestion-seen` fires the first time a card is shown, once per card for
  the life of the element. A host counting impressions dedupes across elements
  and remounts.

```tsx
// Shown as JSX element children.
<cf-suggestions $items={items} $about={piece} />
```

## cf-custody-seal

`cf-custody-seal` seals the actor's draft into the custody of a room's trusted
declassifier policy, as the [custody seal](../../specs/cfc-custody-seal.md)
specifies. Bind `$draft` to the value to seal, `$terms` to the room's terms
document, `$policy` to the room's custody policy, and `$sources` to the actor's
source policy: a list of the actor's own `Context` and `Resource` atoms in the
actor's home space. Optionally bind `$box` to a writable cell that receives a
link to the instance's box once the value is sealed.

A room pattern needs no DID and no reference it cannot write. Its terms name
each seat by a cell whose stored label attests one member, such as that
member's profile, and the runtime seals the DID the cell attests. `$policy` may
be any cell the pattern declares `PolicyOf` its custody rules: the runtime
reads the policy from that cell's label, where the reference, its module
identity, digest and room subject, is bound. The box `$box` receives is the one
document the room's projector reads; reading it is label-gated like any other
read. `patterns/examples/cfc-exchange-rules/custody-answer-room.tsx` is a room
built this way, which shows its answer through `cf-custody-answer`.

The button opens a native modal dialog. Its first part comes from what the
runtime read and checked, not from anything the pattern renders: the room space;
who can read it now, and so see the answer, including the room space's own key;
the seats; the policy that decides what comes out, shown by the manifest digest
a statement in the runtime's trust configuration names (the host declares it,
and an attach cannot change it), beside the symbol and module the room's
reference names; and which of the actor's sources go in. Each reader, seat and
the room is shown in a bidirectionally isolated element of its own, with the
dialog's annotations (`you`, `no seat`, `Anyone`) as separate elements beside
it. The room's owners can add readers after the seal, and the dialog says so.
Its second part, set apart, is what the room's terms say: the `question` and the
`answers` the terms list, and, for `k` distinct answers, the bound of `log₂ k`
bits on what one of them reveals. Nothing checks that the room's policy releases
only the listed answers, so the dialog states the bound as conditional on it.
When the room's policy does not require the seal's input witness on everything
it releases, a member's own code can learn the actor's stance one answer at a
time, so the dialog shows a warning saying so in place of the bound.
Room-authored text is shown with control, format (direction overrides and
zero-width characters among them) and line-separator characters removed and is
capped in length. The exact sealed values and the terms are under a collapsed
details section.

The actor confirms with one trusted browser gesture on **Seal & consent**; a
scripted click cannot seal. Changing a binding, dismissing the dialog, or
disconnecting the component invalidates the review, and the runtime refuses a
seal when the draft, the terms, the room's policy, the room's readers or the
actor's source policy changed after preparation, up to the moment the entry is
written. The seal writes the link to the box into `$box` in the transaction
that writes the actor's entry, and the component then emits `cf-sealed` with `detail.instance`, the digest of the terms with each seat
resolved to its DID. It names no member, but code holding it can test a guess
at the whole set of seat DIDs against it. The event carries neither the value
nor the key of the actor's entry in the room. The box's entries carry the
room's policy, and a read through the link carries it, so `$box` need declare
none. Known limitation: a `$box` whose entries do declare a label makes the
seal's commit fail (see the `TODO(custody-box-link)` repro in
`patterns/examples/cfc-exchange-rules/custody-answer-room.tsx`). A binding that changes while a commit is in flight
leaves the component without that event even if the seal committed, so a
pattern that must know should read the room rather than rely on it; the
seal still writes the box link to the `$box` bound when the actor reviewed.

## cf-custody-answer

`cf-custody-answer` shows a custody room's answer: the one the seal published
for the room's current instance, never the room's projection itself. A room
binds `$terms` to its terms document, `$policy` to the cell declaring its
custody policy, and `$output` to its projected answer:
`<cf-custody-answer $terms={terms} $policy={policy} $output={choice} />`.

Each time the projected answer or the terms change, the component asks the
host to publish. The seal publishes an instance's answer once, and only when
every rule of the room's policy requires the seal's witness and releases only
to the seal, a rule of the room's policy releases the answer to the seal, and
every seat has sealed; it refuses every later request. The seal writes the
answer into the instance's answer slot, labeled for the room's readers, and the
component shows what that slot holds, read and verified by the host. The shown
answer is the slot of the instance the bound `$terms` digest to, under the
policy the bound `$policy` cell names. The slot is create-only and the seal's
alone to write, so the answer published for an instance never changes. Which
instance the component shows is not held against a room member's own code: the
bindings are pattern data the room space's members can write, so a member's
code can point them at another instance's terms, or at terms whose slot is
empty. A writer claim on the room's cells does not close that in general,
because write authority is keyed by code rather than by piece (normative CFC
§8.15.8); the spec says what it would take. The projection is released to the
seal alone, so no member reads it.

The seal's refusals while an answer is not yet, or is already, published leave
the component quiet, and it asks nothing before the room has terms. Any other
failure, such as a lost worker connection or a slot the seal did not write,
shows as an alert. It fires `cf-published` once the published answer is shown,
with `detail.instance` when this component published it.
`patterns/examples/cfc-exchange-rules/custody-answer-room.tsx` is a room built
this way; the [custody seal spec](../../specs/cfc-custody-seal.md) says what it
does not cover.

## CFC Authorship

`cf-cfc-authorship` can enforce text-integrity policy for its children when
`verifyTextIntegrity` is set. If `requiredTextIntegrity` or `requiredIntegrity`
is provided, the renderer uses that explicit atom list.

When no explicit requirement is provided and `$author`/`author` is a cell whose
value's CFC label carries `represents-principal` at its root or on its top-level
fields (a profile's owner-protected fields carry its owner's), the renderer
infers a required `{ kind: "authored-by", subject }` atom for each principal
those atoms name. One principal is the usual case; for an author naming several,
text must carry `authored-by` for each of them. With no principal and no
explicit requirement, the boundary admits no cell text at all, even inside
another boundary whose requirement the text meets. This means a cell-backed
author can make previously display-only text require matching authorship
integrity. Use an explicit `requiredTextIntegrity` when a component needs a
different policy, and avoid cell-backed `$author` for purely decorative author
names.

The badge reads `loading` until the label on `$value` and the label on
`$author` have both loaded. Meanwhile it shows a neutral marker with no warning
icon, the words "Checking author", and the claimed author's name when the claim
gives one.
After that it reads `verified`, `unverified`, or `unknown`, so `unknown` says
that the loaded labels establish no authorship, never that they have yet to
arrive. The element's `authorshipState` property holds the same word. The
element reads and decides the labels through `observeAuthorship()` from
`@commonfabric/runtime-client`, which a host that draws no Lit component can
call directly.

With `compact` set, the badge is a small mark beside the content instead of a
pill, for a narrow place such as a comment card: a check once `verified`, `!`
for `unverified` and `unknown`, and an empty ring while `loading`. The verdict
and the claimed author's name stay in the mark's tooltip and in text that
assistive technology reads, and the content is admitted or withheld as it is
without `compact`.

The component itself checks its value's `authored-by` against the same
principal, and marks the content verified when they match. Verified means
that a run acting for that principal wrote the content, not that they asked
for it. When either check
matches a principal claim, it reads the atom only as the object the runtime
writes, `{ kind, subject }`, taking the subject exactly as written and ignoring
any other field; a `represents-principal` subject counts only when it is a
well-formed DID, and the `authored-by:<subject>` string form is not read. The
component's own badge verifies only the kinds `authored-by` and
`represents-principal`; an explicit `requiredTextIntegrity` or
`requiredIntegrity` list is matched as given.
