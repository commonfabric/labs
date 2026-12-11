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
  require,
  rowKey,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Load {
  code: string;
  units: Integer;
}
interface Request {
  id: string;
  loads: readonly Load[];
  reserve: Integer;
}
interface Decision {
  first: string;
  count: Integer;
  next: Integer;
}
interface Yard {
  decisions: PerSpace<LocalRelation<Decision, "writer">>;
}
interface Visible {
  decisions: (Decision & { $key: string })[];
}
interface Verbs {
  dispatch: Verb<Request>;
}

const dispatch = handler<Request, Yard>((event, { decisions }) => {
  const reserve = event.reserve;
  const quantities = event.loads.map(({ units }) => units - reserve);
  const available = quantities.filter((units) => units > 0);
  const codes = event.loads.map(({ code }) => code.trim());
  const usable = codes.filter((code) => code !== "");
  require(available.length > 0);
  decisions.putKey(event.id, {
    first: usable[0] ?? "unknown",
    count: available.length,
    next: available[1] ?? 0,
  });
});

export default pattern<Yard, Visible & Verbs & { [UI]: unknown }>(
  ({ decisions }) => ({
    decisions: decisions.toSorted(compareRowKeys).map((record) => ({
      $key: rowKey(record),
      first: record.first,
      count: record.count,
      next: record.next,
    })),
    dispatch: dispatch({ decisions }),
    [UI]: template((view: Visible, verbs: Verbs) => (
      <section>
        <h2>Dispatch planner</h2>
        <button
          type="button"
          onClick={() =>
            verbs.dispatch({
              id: "browser",
              loads: [
                { code: "   ", units: 0 },
                { code: " North ", units: 3 },
                { code: "East", units: 5 },
              ],
              reserve: 2,
            })}
        >
          Review loads
        </button>
        <ol>
          {view.decisions.map((record) => (
            <li key={record.$key}>
              <h3>{record.first}</h3>
              <span>{record.count} dispatchable</span>
              <span>{record.next} remaining for the next load</span>
            </li>
          ))}
        </ol>
      </section>
    )),
  }),
);
