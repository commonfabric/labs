// Type-level checks for controls. Keep each module within the native parser budget.

import {
  type Anchor,
  anchorsOf,
  type BlobRef,
  type Default,
  type FieldAnchors,
  handler,
  type Presence,
  type Text,
  type TextRange,
  type Verb,
} from "@commonfabric/pattern-language";

type Picked = { picked: string; count: number };
const pickLabel = handler<{ label: string }, Picked>((event, state) => {
  state.picked = event.label;
});
// deno-lint-ignore ban-types -- A chip's events carry no data.
const countChip = handler<{}, Picked>((_, state) => {
  state.count = state.count + 1;
});
const needsValue = handler<{ value: string }, Picked>((event, state) => {
  state.picked = event.value;
});
const clear = handler<void, Picked>((_, state) => {
  state.picked = "";
});

/** The display controls take plain values and bind their own events. */
export const displayControls = (state: Picked) => {
  const count = countChip(state);
  return (
    <div>
      <cf-heading level={2} noMargin>Title</cf-heading>
      <cf-text variant="caption" tone="muted" block truncate slot="header">
        Note
      </cf-text>
      <cf-separator orientation="vertical" decorative />
      <cf-progress value={state.count} max={10} />
      <cf-progress indeterminate />
      <cf-tones notes="440" />
      {/* @ts-expect-error Only a listener chooses whether tones are muted. */}
      <cf-tones notes="440" muted />
      <cf-hover-reveal revealed={state.count > 2}>
        Message
        <cf-text slot="actions">React</cf-text>
      </cf-hover-reveal>
      <cf-chip
        label={state.picked}
        color="primary"
        size="sm"
        removable
        interactive
        oncf-click={count}
        oncf-remove={clear(state)}
      />
      <cf-chip label="Bob" oncf-remove={() => count({})} />
      <cf-list-item label="Clear" oncf-click={clear(state)} />
      <cf-list-item
        label="Settings"
        description="Preferences"
        expandable
        oncf-click={() => pickLabel(state)({ label: "Settings" })}
      />
      {/* @ts-expect-error A text tone is one of the declared names. */}
      <cf-text tone="loud" />
      {/* @ts-expect-error The chip's sizes are the component's own. */}
      <cf-chip size="s" />
      {/* @ts-expect-error The chip no longer takes a variant. */}
      <cf-chip variant="primary" />
      {/* @ts-expect-error A heading level is a number. */}
      <cf-heading level="2" />
      {/* @ts-expect-error A progress value is a number. */}
      <cf-progress value="60" />
      {/* @ts-expect-error A progress bar takes no minimum. */}
      <cf-progress min={1} />
      {/* @ts-expect-error The actions are revealed or not. */}
      <cf-hover-reveal revealed="always" />
      {/* @ts-expect-error A list item's click carries no value. */}
      <cf-list-item oncf-click={needsValue(state)} />
      {/* @ts-expect-error The pattern set the label, so the click does not echo it. */}
      <cf-list-item label="Settings" oncf-click={pickLabel(state)} />
      {/* @ts-expect-error A chip's click carries no label. */}
      <cf-chip oncf-click={pickLabel(state)} />
      {/* @ts-expect-error A list item's expansion carries no label. */}
      <cf-list-item oncf-expand={pickLabel(state)} />
    </div>
  );
};

const pressKey = handler<{ code: string; ctrl: boolean }, Picked>((
  event,
  state,
) => {
  state.picked = event.code;
});
const toggleOpen = handler<{ open: boolean }, Picked>((event, state) => {
  state.picked = String(event.open);
});
const trackScroll = handler<
  { scrollTop: number; scrollHeight: number; clientHeight: number },
  Picked
>((event, state) => {
  state.picked =
    `${event.scrollTop}/${event.scrollHeight}/${event.clientHeight}`;
});
const peekScroll = handler<{ scrollTop?: number }, Picked>((event, state) => {
  state.picked = String(event.scrollTop ?? 0);
});
const badScrollField = handler<{ scrollLeft: number }, Picked>(
  (event, state) => {
    state.picked = String(event.scrollLeft);
  },
);
const badScrollType = handler<{ scrollTop: string }, Picked>((event, state) => {
  state.picked = event.scrollTop;
});
const resetScroll = handler<void, Picked>((_, state) => {
  state.picked = "";
});

const clearKey = handler<undefined, Picked>((_, state) => {
  state.picked = "";
});

/** Keyboard and layout controls take plain values and their own events. */
export const layoutControls = (state: Picked) => (
  <div>
    <cf-keybind
      name="next"
      code="BracketRight"
      ctrl
      alt
      preventDefault
      oncf-keybind={pressKey(state)}
    />
    <cf-keybind code="Escape" oncf-keybind={clearKey(state)} />
    <cf-collapsible open oncf-toggle={toggleOpen(state)}>
      <cf-text slot="trigger">More</cf-text>
      Details
    </cf-collapsible>
    <cf-vscroll
      flex
      showScrollbar
      fadeEdges
      snapToBottom
      oncf-scroll={trackScroll(state)}
    >
      Scrollable content
    </cf-vscroll>
    <cf-vscroll oncf-scroll={peekScroll(state)} />
    <cf-vscroll oncf-scroll={resetScroll(state)} />
    <cf-vscroll oncf-scroll={clearKey(state)} />
    <cf-resizable-panel-group direction="horizontal" stackBelow={768}>
      <cf-resizable-panel defaultSize={28} minSize={20} maxSize={45}>
        A
      </cf-resizable-panel>
      <cf-resizable-handle withHandle />
      <cf-resizable-panel defaultSize={72} minSize={40} hideWhenStacked>
        B
      </cf-resizable-panel>
    </cf-resizable-panel-group>
    {/* @ts-expect-error A shortcut matches by code. JSX reserves key. */}
    <cf-keybind key="k" />
    {/* @ts-expect-error A keybind's event carries no open state. */}
    <cf-keybind code="KeyR" oncf-keybind={toggleOpen(state)} />
    {/* @ts-expect-error A collapsible's toggle carries no key code. */}
    <cf-collapsible oncf-toggle={pressKey(state)} />
    {/* @ts-expect-error A vertical scroller reports no horizontal offset. */}
    <cf-vscroll oncf-scroll={badScrollField(state)} />
    {/* @ts-expect-error A vertical scroller reports numeric scroll offsets. */}
    <cf-vscroll oncf-scroll={badScrollType(state)} />
    {/* @ts-expect-error snapToBottom is a boolean flag. */}
    <cf-vscroll snapToBottom={1} />
    {/* @ts-expect-error A panel's size is a number. */}
    <cf-resizable-panel defaultSize="28" />
  </div>
);

const selectMarker = handler<{ index: number }, Picked>((event, state) => {
  state.picked = String(event.index);
});

/** A map reports only the selected index, never the marker's data. */
export const mapControls = (state: Picked) => (
  <div>
    <cf-map
      markers={[{ position: { lat: 1, lng: 2 }, title: "Park" }]}
      center={{ lat: 1, lng: 2 }}
      zoom={10}
      selection={0}
      oncf-marker-click={selectMarker(state)}
    />
    {/* @ts-expect-error A marker selection carries no key code. */}
    <cf-map oncf-marker-click={pressKey(state)} />
    {/* @ts-expect-error Coordinates are numbers. */}
    <cf-map center={{ lat: "1", lng: 2 }} />
  </div>
);

type SharedNote = {
  body: Default<Text, "">;
  cursor?: Anchor;
  selection?: TextRange;
};

/** Selections keep the version observed by the editor. */
export const selectText = handler<
  { start: number; end: number; version: number },
  SharedNote
>((event, note) => {
  const offsets: FieldAnchors = anchorsOf(note.body);
  note.cursor = note.body.anchor(offsets.get("start") ?? 0);
  note.selection = note.body.range(event.start, event.end, event.version);
  note.body.applyChanges([{
    from: 0,
    to: note.body.length,
    insert: note.body.trim(),
  }]);
  // @ts-expect-error A computed string has no field identity.
  anchorsOf(note.body.trim());
  // @ts-expect-error The index belongs to the runtime.
  offsets.set("start", 0);
});

/** A shared editor takes the stored field and a list of positioned highlights. */
export const sharedEditor = (body: Text, range: TextRange) => (
  <cf-code-editor $value={body} highlights={[{ range, active: true }]} />
);

// @ts-expect-error An ordinary string has no version.
export const unboundEditor = <cf-code-editor $value="plain" />;

/** Native inputs supply the field that the person edited. */
export const inputControls = (
  state: Picked,
  check: Verb<{ checked: boolean }>,
  kind: Verb<{ type: string }>,
  price: Verb<{ value: number }>,
  presence: Presence<string>,
  checked: Presence<{ checked: boolean }>,
  value: Presence<{ value: string }>,
  inputType: Presence<{ type: string }>,
) => (
  <div>
    <input onInput={needsValue(state)} />
    <input type="number" onInput={needsValue(state)} />
    <input type="checkbox" onInput={check} />
    <input type="radio" onInput={check} />
    <input type="rAdIo" onInput={check} />
    <input type={state.picked} onInput={kind} />
    <input type="text" onInput={clear(state)} />
    <input onInput={() => clear(state)()} />
    <input onInput={presence} />
    <input type="number" onInput={value} />
    <input type="ChEcKbOx" onInput={checked} />
    <input type={state.picked} onInput={inputType} />
    {/* @ts-expect-error A number input still supplies a string. */}
    <input type="number" onInput={price} />
    {/* @ts-expect-error A checkbox supplies checked. */}
    <input type="checkbox" onInput={needsValue(state)} />
    {/* @ts-expect-error A radio button cannot publish a text value. */}
    <input type="RADIO" onInput={presence} />
    {/* @ts-expect-error A dynamic type has no fixed value for presence. */}
    <input type={state.picked} onInput={presence} />
    {/* @ts-expect-error Only checkable inputs publish a check mark. */}
    <input type="number" onInput={checked} />
    {/* @ts-expect-error A compiled binding has no access to the DOM event. */}
    <input onInput={(_event: Event) => clear(state)()} />
    {/* @ts-expect-error Text inputs supply value. */}
    <input onInput={check} />
    {/* @ts-expect-error A dynamic type can switch to a radio button. */}
    <input type={state.picked} onInput={needsValue(state)} />
    {/* @ts-expect-error A dynamic type can switch to a text input. */}
    <input type={state.picked} onInput={check} />
    {/* @ts-expect-error Inputs supply no label. */}
    <input onInput={pickLabel(state)} />
  </div>
);

/** An arrow combines what the event sends with a value of the view. */
export const eventArrows = (
  s: { round: number; label: string },
  note: Verb<{ round: number; text: string }>,
  tick: Verb<{ round: number; on: boolean }>,
  attach: Verb<{ round: number; files: { file: BlobRef; name: string }[] }>,
  pin: Verb<{ x?: number; y?: number }>,
  put: Verb<{ x: number }>,
  move: Verb<{ card: { title: string }; x?: number }>,
) => (
  <div onPointerMove={(e) => pin({ x: e.fractionX, y: e.fractionY })}>
    {/* @ts-expect-error The place in the window tells the element's size. */}
    <p onPointerMove={(e) => put({ x: e.x })} />
    <button
      type="button"
      onClick={(e) => pin({ x: e.fractionX, y: e.fractionY })}
    />
    <cf-drop-zone
      oncf-drop={(e) => move({ card: e.detail.sourceCell, x: e.fractionX })}
    />
    <cf-drop-zone
      // @ts-expect-error A drop outside of the layout has no place.
      oncf-drop={(e) => put({ x: e.fractionX })}
    />
    <p onPointerDown={({ fractionX }) => pin({ x: fractionX, y: 0 })} />
    <button
      type="button"
      // @ts-expect-error A press with the keyboard has no place.
      onClick={(e) => put({ x: e.fractionX })}
    />
    <input onChange={(e) => note({ round: s.round, text: e.value })} />
    <input
      type="date"
      onInput={(e) => note({ round: s.round, text: e.value })}
    />
    <input
      type="checkbox"
      onChange={(e) => tick({ round: s.round, on: e.checked })}
    />
    <textarea onInput={(e) => note({ round: s.round, text: e.value })} />
    <select onChange={(e) => note({ round: s.round, text: e.value })} />
    <cf-input oncf-submit={(e) => note({ round: s.round, text: e.value })} />
    <cf-message-input
      oncf-send={({ message }) => note({ round: s.round, text: message })}
    />
    <cf-checkbox
      oncf-change={(e) => tick({ round: s.round, on: e.checked })}
    />
    <cf-file oncf-files={(e) => attach({ round: s.round, files: e.files })} />
    <cf-message-input
      // @ts-expect-error The event sends its message directly.
      oncf-send={(e) => note({ round: s.round, text: e.detail.message })}
    />
    <input
      type="checkbox"
      // @ts-expect-error A checkbox supplies checked.
      onChange={(e) => note({ round: s.round, text: e.value })}
    />
  </div>
);
