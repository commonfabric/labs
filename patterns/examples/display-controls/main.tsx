/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Counts what a person does with a chip, a list item and a collapsible. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type Input = {
  rows: Default<{ label: string }[], []>;
  taps: Default<number, 0>;
  removals: Default<number, 0>;
  picks: Default<number, 0>;
  expanded: Default<boolean, false>;
  open: Default<boolean, false>;
  notes: Default<boolean, false>;
  extra: Default<boolean, false>;
};

// deno-lint-ignore ban-types -- A chip's events and a list item's click carry no data.
type Click = {};

const dropFirst = handler<void, Input>((_, s) => {
  const first = s.rows.at(0);
  if (first !== undefined) s.rows.remove(first);
});

const tap = handler<Click, Input>((_, s) => {
  s.taps = s.taps + 1;
});

const remove = handler<Click, Input>((_, s) => {
  s.removals = s.removals + 1;
});

const pick = handler<Click, Input>((_, s) => {
  s.picks = s.picks + 1;
});

const expand = handler<{ expanded: boolean }, Input>((event, s) => {
  s.expanded = event.expanded;
});

const toggle = handler<{ open: boolean }, Input>((event, s) => {
  s.open = event.open;
});

const note = handler<{ expanded: boolean }, Input>((event, s) => {
  s.notes = event.expanded;
});

const more = handler<{ open: boolean }, Input>((event, s) => {
  s.extra = event.open;
});

/**
 * The mapped rows, "Notes" and "Extra" leave their state to the component.
 */
export const DisplayControls = pattern((s: PatternState<Input>) => ({
  taps: s.taps,
  removals: s.removals,
  picks: s.picks,
  expanded: s.expanded,
  open: s.open,
  notes: s.notes,
  extra: s.extra,
  [UI]: (
    <cf-vstack gap="2" style="padding:1rem">
      <button type="button" onClick={dropFirst(s)}>Remove first</button>
      {s.rows.map((row) => (
        <cf-collapsible oncf-toggle={more(s)}>
          <cf-list-item
            slot="trigger"
            label={row.label}
            expandable
            oncf-expand={note(s)}
          >
            <span slot="icon">Icon</span>
            <span slot="action">Action</span>
          </cf-list-item>
          <p>Details</p>
        </cf-collapsible>
      ))}
      <cf-chip
        label="Alice"
        interactive
        removable
        oncf-click={tap(s)}
        oncf-remove={remove(s)}
      />
      <cf-chip label="Bob" />
      <cf-chip removable oncf-remove={remove(s)} />
      <cf-collapsible open oncf-toggle={more(s)}>
        <cf-list-item
          slot="trigger"
          label="Initially open"
          expandable
          expanded
          oncf-expand={note(s)}
        />
      </cf-collapsible>
      <cf-collapsible oncf-toggle={more(s)}>
        <cf-list-item slot="trigger" label="Unavailable" disabled />
      </cf-collapsible>
      <cf-list-item label="Conditional" oncf-click={pick(s)}>
        {s.expanded ? <span slot="detail">Detail</span> : <></>}
      </cf-list-item>
      <cf-collapsible oncf-toggle={more(s)}>
        {s.expanded
          ? (
            <>
              <span>Summary</span>
              <cf-text slot="trigger">Show details</cf-text>
            </>
          )
          : <></>}
      </cf-collapsible>
      <cf-list-item label="Fallback" oncf-click={pick(s)}>
        <span slot="">Default slot</span>
      </cf-list-item>
      <cf-list-item
        label="Settings"
        expandable
        expanded={s.expanded}
        oncf-click={pick(s)}
        oncf-expand={expand(s)}
      >
        <span slot="detail">Detail</span>
      </cf-list-item>
      <cf-list-item label="Notes" expandable oncf-expand={note(s)} />
      <cf-list-item label="Locked" disabled oncf-click={pick(s)} />
      <cf-collapsible open={s.open} oncf-toggle={toggle(s)}>
        <cf-text slot="trigger">More</cf-text>
        <p>Details</p>
      </cf-collapsible>
      <cf-collapsible disabled oncf-toggle={more(s)}>
        <cf-chip slot="trigger" label="Fixed" interactive oncf-click={tap(s)} />
      </cf-collapsible>
      <cf-collapsible oncf-toggle={more(s)}>
        <cf-text slot="trigger">Extra</cf-text>
        <p>Extra details</p>
      </cf-collapsible>
    </cf-vstack>
  ),
}));

export default DisplayControls;
