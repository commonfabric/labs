/** A parent that keeps one project reference across checklist edits. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
} from "@commonfabric/pattern-language";

import {
  addItem,
  type ProjectItem,
  type ProjectListInput,
  toggleItem,
  toggleRow,
} from "./main.tsx";

interface Selection {
  item: ProjectItem;
}

type State = ProjectListInput & {
  selection: PerSession<Default<Selection[], []>>;
};

const selectFirst = handler<void, State>((_, s) => {
  for (const first of s.items.slice(0, 1)) {
    for (const old of s.selection.slice()) s.selection.remove(old);
    s.selection.push({ item: first });
  }
});

const removeSelected = handler<void, State>((_, s) => {
  for (const ref of s.selection.slice()) {
    if (s.items.includes(ref.item)) s.items.remove(ref.item);
    s.selection.remove(ref);
  }
});

/** Exercises the list's exported toggle with a separate holder of the row. */
export default pattern((s: PatternState<State>) => {
  const ref = s.selection.at(0);
  return {
    seed: addItem(s),
    titles: s.items.map((item) => item.title),
    completed: s.items.map((item) => item.done),
    selectFirst: selectFirst(s),
    heldTitle: ref === undefined ? undefined : ref.item.title,
    heldDone: ref === undefined ? undefined : ref.item.done,
    matches: ref !== undefined && ref.item === s.items.at(0),
    toggle: toggleItem(s),
    items: s.items,
    toggleRow: toggleRow(s),
    removeSelected: removeSelected(s),
  };
});
