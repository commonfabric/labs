/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
/**
 * The laundry-room case for SHOW-8. The board marks the current part of the
 * day in the building's own time zone, and names the next free place that is
 * still ahead. `minute` changes while the page is open and nobody writes.
 */
import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Place {
  from: number;
  label: string;
}

interface State {
  places: Default<
    Place[],
    [
      { from: 7; label: "7-11" },
      { from: 11; label: "11-15" },
      { from: 15; label: "15-19" },
      { from: 19; label: "19-23" },
    ]
  >;
}

export default pattern((s: PatternState<State>, { time }) => {
  const now = time({ minutes: 1 });
  const here = Temporal.Instant.fromEpochMilliseconds(now * 1000)
    .toZonedDateTimeISO("America/New_York");
  const hour = here.hour;
  const minute = here.minute;
  const next = s.places.find((p) => p.from > hour);
  const line = next === undefined ? "nothing left today" : next.label;
  return {
    hour,
    minute,
    line,
    [UI]: (
      <main>
        <p>It is {hour}:{minute} in the building</p>
        <p>{hour < 11 ? "morning" : "later"}</p>
        <p>next: {line}</p>
      </main>
    ),
  };
});
