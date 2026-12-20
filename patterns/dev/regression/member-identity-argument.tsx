// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Compares an event row to a selected row by identity. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Panel {
  name: string;
}

type State = { panels: Default<Panel[], []>; found: Default<string, ""> };

const compare = handler<{ panel: Panel }, State>(({ panel }, s) => {
  const selected = s.panels.at(0);
  s.found = selected === panel ? "same" : "different";
});

export default pattern((s: PatternState<State>) => {
  const check = compare(s);
  return {
    found: s.found,
    [UI]: (
      <section>
        {s.panels.map((panel) => (
          <button
            type="button"
            onClick={() => check({ panel })}
          >
            {`Compare ${panel.name} ${s.panels.indexOf(panel)}`}
          </button>
        ))}
      </section>
    ),
  };
});
