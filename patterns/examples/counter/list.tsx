/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Lists counters that can each be in another space. The list stores only
 * references, so it always shows their current values.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  isSyncing,
  isUnavailable,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

// deno-lint-ignore ban-types -- A step sends an empty event.
type Step = {};

/** What the list uses of a counter, such as `./main.tsx`. */
type CounterRef = InstanceRef<{
  value: number;
  increment: Verb<Step>;
  decrement: Verb<Step>;
}>;

interface Entry {
  label: string;
  counter: CounterRef;
  starred: Default<boolean, false>;
}

type State = { entries: Default<Entry[], []> };

const add = handler<{ label: string; counter: CounterRef }, State>(
  ({ label, counter }, s) => {
    const name = label.trim();
    if (name === "") throw new Error("Give the counter a name.");
    s.entries.push({ label: name, counter });
  },
);

const toggleStar = handler<{ entry: Entry }, State>(({ entry }, s) => {
  if (s.entries.includes(entry)) entry.starred = !entry.starred;
});

/** Shows each counter's value, and steps a counter in its own space. */
export default pattern((s: PatternState<State>) => {
  const toggle = toggleStar(s);
  return {
    name: "Counters",
    entries: s.entries,
    add: add(s),
    toggleStar: toggle,
    [UI]: (
      <main style="display:grid;gap:1rem;padding:1rem">
        <h2>Counters</h2>
        {s.entries.length === 0 && <p>No counters yet.</p>}
        <ul style="display:grid;gap:0.5rem;padding:0">
          {s.entries.map((entry) => (
            <li style="display:flex;gap:0.5rem;align-items:center">
              <button
                type="button"
                aria-label={`${
                  entry.starred ? "Unstar" : "Star"
                } ${entry.label}`}
                aria-pressed={entry.starred}
                data-pending-scope="item"
                data-pending-group="star"
                data-pending-pressed={entry.starred ? "false" : "true"}
                data-pending-text={entry.starred ? "☆" : "★"}
                onClick={() => toggle({ entry })}
              >
                {entry.starred ? "Unstar" : "Star"}
              </button>
              <span
                aria-hidden="true"
                data-pending-scope="item"
                data-pending-output="star"
              >
                {entry.starred ? "★" : "☆"}
              </span>
              {/* A counter can be in a space that this viewer cannot read. */}
              {isSyncing(entry.counter.value)
                ? <span>{entry.label}: loading…</span>
                : isUnavailable(entry.counter.value)
                ? <span>{entry.label}: not available</span>
                : (
                  <>
                    <span
                      data-pending-scope="item"
                      data-pending-output="value"
                    >
                      {`${entry.label}: ${entry.counter.value}`}
                    </span>
                    <button
                      type="button"
                      aria-label={`Decrement ${entry.label}`}
                      data-pending-scope="item"
                      data-pending-group="value"
                      data-pending-text={`${entry.label}: ${
                        entry.counter.value - 1
                      }`}
                      onClick={() => entry.counter.decrement({})}
                    >
                      −
                    </button>
                    <button
                      type="button"
                      aria-label={`Increment ${entry.label}`}
                      data-pending-scope="item"
                      data-pending-group="value"
                      data-pending-text={`${entry.label}: ${
                        entry.counter.value + 1
                      }`}
                      onClick={() => entry.counter.increment({})}
                    >
                      +
                    </button>
                  </>
                )}
            </li>
          ))}
        </ul>
      </main>
    ),
  };
});
