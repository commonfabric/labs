/** Shares each tab's availability while its session is active. */

import {
  handler,
  pattern,
  type PatternState,
  type Presence,
  present,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

/** Status published by the current session. */
type State = { status: Presence<string> };

const available = handler<void, State>((_, state) => {
  state.status = "Available";
});

const busy = handler<void, State>((_, state) => {
  state.status = "Busy";
});

const clear = handler<void, State>((_, state) => {
  state.status = undefined;
});

export default pattern((state: PatternState<State>) => ({
  [TITLE]: "Availability",
  [UI]: (
    <cf-theme>
      <button type="button" onClick={available(state)}>Available</button>
      <button type="button" onClick={busy(state)}>Busy</button>
      <button type="button" onClick={clear(state)}>Clear</button>
      {present(state.status).map((entry) => (
        <p>
          <cf-principal value={entry.principal} />{" "}
          <span role="status" aria-label="Live status">{entry.value}</span>
        </p>
      ))}
    </cf-theme>
  ),
}));
