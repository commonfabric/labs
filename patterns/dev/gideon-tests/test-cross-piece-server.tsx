// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Records the time of each invocation of a shared counter. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

// deno-lint-ignore ban-types -- Clicks carry no data.
type Click = {};

interface Invocation {
  text: string;
}

type State = {
  counter: Default<number, 0>;
  invocationLog: Default<Invocation[], []>;
};

// The event clock counts seconds. Date takes milliseconds.
const incrementCounter = handler<Click, State>((_, s, ctx) => {
  s.counter += 1;
  s.invocationLog.push({
    text: `Invoked at ${new Date(ctx.time * 1000).toISOString()}`,
  });
});

export default pattern((s: PatternState<State>) => ({
  name: "Cross-Piece Test Server",
  counter: s.counter,
  invocationLog: s.invocationLog.map((entry) => entry.text),
  incrementCounter: incrementCounter(s),
  [UI]: (
    <section style="padding:1rem;border:2px solid #4caf50;border-radius:8px">
      <h2>Cross-Piece Test Server</h2>
      <p>Tag: #crossPieceTestServer</p>
      <h3 role="status">{`Counter Value: ${s.counter}`}</h3>
      <p>
        Invoke incrementCounter from another piece to increment the counter.
      </p>
      <h3>Invocation Log</h3>
      {s.invocationLog.length === 0 && <p role="note">No invocations yet</p>}
      <ul role="log">
        {s.invocationLog.map((entry) => (
          <li
            role="listitem"
            aria-label={`Invocation ${s.invocationLog.indexOf(entry) + 1}`}
          >
            {entry.text}
          </li>
        ))}
      </ul>
    </section>
  ),
}));
