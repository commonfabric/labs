// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Renders object and string styles beside a conditional name field. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

// deno-lint-ignore ban-types -- Clicks carry no data.
type Click = {};

type State = {
  counter: PerSpace<Default<number, 0>>;
  name: PerSpace<Default<string, "">>;
};

const tick = handler<Click, State>((_, s) => {
  s.counter += 1;
});

const rename = handler<{ value: string }, State>(({ value }, s) => {
  if (s.counter % 2 === 0) s.name = value;
});

export default pattern((s: PatternState<State>) => {
  const count = s.counter;
  const even = count % 2 === 0;
  const background: string = even ? "#dbeafe" : "#fde68a";
  const box = {
    padding: "8px",
    backgroundColor: background,
    borderRadius: "4px",
  };
  const css =
    `padding: 8px; background-color: ${background}; border-radius: 4px;`;
  const advance = tick(s);
  return {
    name: "Computed-VNode blank-render repro",
    counter: count,
    tick: advance,
    box,
    css,
    fieldValue: s.name,
    [UI]: (
      <section style="padding:20px;font-family:system-ui;max-width:640px;margin:auto">
        <h2>Reactive composition repro</h2>
        <div role="status">{`Counter: ${count}`}</div>
        <button type="button" onClick={advance}>Tick</button>
        <h3>W1 — style object</h3>
        <div style={box} role="note">W1 content</div>
        <h3>W2 — style string</h3>
        <div style={css} role="note">W2 content</div>
        <h3>W3 — computed blocks</h3>
        <div role="note">
          {`Block A — counter is ${count > 0 ? "positive" : "zero"}`}
        </div>
        <div role="note">{`Block B — counter mod 2 is ${count % 2}`}</div>
        <div role="note">{`Block C — counter squared is ${count * count}`}</div>
        <div role="note">
          {`Block D — counter == 5? ${count === 5 ? "yes" : "no"}`}
        </div>
        <h3>W4 — conditional input</h3>
        {even
          ? (
            <input
              aria-label="Name"
              placeholder="Shown on even ticks"
              value={s.name}
              onChange={rename(s)}
            />
          )
          : <div role="note">Input hidden on odd ticks</div>}
        <div role="status">{`Name: ${s.name}`}</div>
      </section>
    ),
  };
});
