/** Presses each control as a person would and checks what its events did. */

import { button, test } from "@commonfabric/pattern-language/test";

import DisplayControls from "./main.tsx";

/** The chip's own button and its remove button send different events. */
export const chips = test("presses a chip and its remove button", (t) => {
  const ada = t.owner("Ada");
  const controls = DisplayControls({});
  return [
    ada.presses(button("Alice")),
    ada.sees(controls.taps, 1),
    ada.sees(controls.removals, 0),
    ada.presses(button("Remove Alice")),
    ada.sees(controls.removals, 1),
    ada.sees(controls.taps, 1),
    // A chip that is neither interactive nor removable draws no button.
    ada.lacks(button("Bob")),
    ada.lacks(button("Remove Bob")),
  ];
});

/** An expandable item sends its new state and its click; a disabled one nothing. */
export const items =
  test("expands a list item and ignores a disabled one", (t) => {
    const ada = t.owner("Ada");
    const controls = DisplayControls({});
    return [
      ada.presses(button("Settings")),
      ada.sees(controls.expanded, true),
      ada.sees(controls.picks, 1),
      ada.presses(button("Settings")),
      ada.sees(controls.expanded, false),
      ada.sees(controls.picks, 2),
      ada.presses(button("Locked")),
      ada.sees(controls.picks, 2),
    ];
  });

/** A component that keeps its own state flips it on each press. */
export const kept = test("toggles state the view does not bind", (t) => {
  const ada = t.owner("Ada");
  const controls = DisplayControls({});
  return [
    ada.presses(button("Notes")),
    ada.sees(controls.notes, true),
    ada.presses(button("Notes")),
    ada.sees(controls.notes, false),
    ada.presses(button("Extra")),
    ada.sees(controls.extra, true),
    ada.presses(button("Extra")),
    ada.sees(controls.extra, false),
  ];
});

/** The trigger is the collapsible's button, and a press toggles it. */
export const collapsible = test("opens and closes a collapsible", (t) => {
  const ada = t.owner("Ada");
  const controls = DisplayControls({});
  return [
    ada.presses(button("More")),
    ada.sees(controls.open, true),
    ada.presses(button("More")),
    ada.sees(controls.open, false),
    ada.presses(button("Fixed")),
    ada.sees(controls.taps, 1),
    ada.sees(controls.extra, false),
  ];
});

/** A press toggles both the list item and its enclosing collapsible. */
export const moving =
  test("keeps both toggles with their row when a sibling leaves", (t) => {
    const ada = t.owner("Ada");
    const controls = DisplayControls({
      rows: [{ label: "A" }, { label: "B" }, { label: "C" }],
    });
    return [
      ada.presses(button("B")),
      ada.sees(controls.notes, true),
      ada.sees(controls.extra, true),
      ada.presses(button("Remove first")),
      ada.lacks(button("A")),
      ada.presses(button("B")),
      ada.sees(controls.notes, false),
      ada.sees(controls.extra, false),
      ada.presses(button("C")),
      ada.sees(controls.notes, true),
      ada.sees(controls.extra, true),
    ];
  });

/** Literal attributes set the initial state when the component mounts. */
export const initial = test("toggles from literal open and expanded", (t) => {
  const ada = t.owner("Ada");
  const controls = DisplayControls({ notes: true, extra: true });
  return [
    ada.presses(button("Initially open")),
    ada.sees(controls.notes, false),
    ada.sees(controls.extra, false),
    ada.presses(button("Initially open")),
    ada.sees(controls.notes, true),
    ada.sees(controls.extra, true),
  ];
});

/** Conditional children belong to the same slots as unconditional ones. */
export const slots =
  test("resolves detail and trigger slots in active branches", (t) => {
    const ada = t.owner("Ada");
    const controls = DisplayControls({});
    return [
      ada.lacks(button("Show details")),
      ada.presses(button("Settings")),
      ada.presses(button("Conditional")),
      ada.sees(controls.picks, 2),
      ada.presses(button("Show details")),
      ada.sees(controls.extra, true),
      ada.presses(button("Settings")),
      ada.lacks(button("Show details")),
    ];
  });

/** A disabled list item swallows the press before it reaches the collapsible. */
export const disabledTrigger =
  test("skips a disabled list item trigger", (t) => {
    const ada = t.owner("Ada");
    const controls = DisplayControls({});
    return [
      ada.presses(button("Unavailable")),
      ada.sees(controls.extra, false),
    ];
  });

/** Empty names leave no trailing whitespace or named slot. */
export const empty =
  test("names an empty chip removal and an empty slot", (t) => {
    const ada = t.owner("Ada");
    const controls = DisplayControls({});
    return [
      ada.presses(button("Remove")),
      ada.sees(controls.removals, 1),
      ada.presses(button("Default slot")),
      ada.sees(controls.picks, 1),
    ];
  });
