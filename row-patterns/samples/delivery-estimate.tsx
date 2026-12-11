import {
  handler,
  pattern,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type Integer,
  type LocalRelation,
  rowKey,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Estimate {
  label: string;
  first: Integer;
  second: Integer;
}

interface Request {
  preferred: string;
  fallback: string;
  priority: boolean;
  minutes: Integer;
  interval: Integer;
}

type State = { estimates: PerSpace<LocalRelation<Estimate, "writer">> };
type View = { estimates: (Estimate & { $key: string })[] };
type Verbs = { estimate: Verb<Request> };

const estimate = handler<Request, State>((event, { estimates }) => {
  let label = event.preferred.trim();
  if (label === "") {
    label = event.fallback.trim();
  }
  let hours = event.minutes / event.interval;
  if (event.priority) {
    hours = hours * 1.25;
    if (hours < 2) hours = hours + 0.25;
  } else {
    hours = hours + 0.25;
  }
  if (Number.isNaN(hours)) hours = 0;
  const first = hours;
  hours = hours + 0.5;
  estimates.putKey("current", {
    label,
    first: Math.floor(first * 100),
    second: Math.floor(hours * 100),
  });
});

export default pattern<State, View & Verbs & { [UI]: unknown }>(
  ({ estimates }) => ({
    estimates: estimates.toSorted(compareRowKeys).map((row) => ({
      $key: rowKey(row),
      label: row.label,
      first: row.first,
      second: row.second,
    })),
    estimate: estimate({ estimates }),
    [UI]: template((view: View, verbs: Verbs) => (
      <section>
        <h2>Delivery estimate</h2>
        <button
          type="button"
          onClick={() =>
            verbs.estimate({
              preferred: " ",
              fallback: " North dock ",
              priority: true,
              minutes: 90,
              interval: 60,
            })}
        >
          Estimate delivery
        </button>
        <ol>
          {view.estimates.map((row) => (
            <li key={row.$key}>
              {row.label}: {row.first} to {row.second} hundredths of an hour
            </li>
          ))}
        </ol>
      </section>
    )),
  }),
);
