// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Recomputes locals captured by each index and separator. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

// deno-lint-ignore ban-types -- Clicks carry no data.
type Click = {};

type State = {
  letters: Default<string[], []>;
  selection: Default<string, "">;
  visible: Default<number, 0>;
};

const selectC = handler<Click, State>((_, s) => {
  s.selection = "c";
});

const renameLast = handler<Click, State>((_, s) => {
  s.letters = ["a", "b", "z"];
});

function matches(letter: string | undefined, target: string): boolean {
  return letter === target;
}

export default pattern((s: PatternState<State>) => {
  const items = s.letters;
  const target = s.selection;
  return {
    name: "Plain-array callback locals",
    selectC: selectC(s),
    renameLast: renameLast(s),
    [UI]: (
      <div>
        {[0, 1, 2].map((idx) => {
          const marker = items.at(idx) === target;
          const inlineOptional = idx < items.length && items.at(idx) === target
            ? "match"
            : "miss";
          const inlineIndexed = items.at(idx) === target ? "match" : "miss";
          const wrapped = matches(items.at(idx), target);
          const negated = !(items.at(idx) === target);
          const display = idx < s.visible ? "flex" : "none";
          const label = items.at(idx) || "(none)";
          return (
            <div role="group">
              {idx}
              {" | "}
              <span id={`marker-${idx}`}>{marker ? "here" : "away"}</span>
              {" | "}
              <span id={`inline-optional-${idx}`}>{inlineOptional}</span>
              {" | "}
              <span id={`inline-indexed-${idx}`}>{inlineIndexed}</span>
              {" | "}
              <span id={`wrapped-${idx}`}>{wrapped ? "here" : "away"}</span>
              {" | "}
              <span id={`negated-${idx}`}>{negated ? "off" : "on"}</span>
              {" | "}
              <span id={`display-${idx}`}>{display}</span>
              {" | "}
              <span id={`label-${idx}`}>{label}</span>
            </div>
          );
        })}
        {["-", "+"].map((sep) => {
          const joined = s.letters.join(sep);
          return <span role="note" id={`joined-${sep}`}>{joined}</span>;
        })}
      </div>
    ),
  };
});
