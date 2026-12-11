import {
  handler,
  pattern,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type LocalRelation,
  rowKey,
  template,
} from "@commonfabric/pattern-language/prototype";

interface RouteLabels {
  labels: string;
  firstCode: string;
}
interface Request {
  key: string;
  text: string;
  separator: string;
  limit: number;
}
interface Board {
  rows: PerSpace<LocalRelation<RouteLabels, "writer">>;
}
interface Visible {
  routes: ({ $key: string } & RouteLabels)[];
}
interface Verbs {
  label: Verb<Request>;
}

const label = handler<Request, Board>((event, { rows }) => {
  const parts = event.text.split(event.separator, event.limit);
  const trimmed = parts.map((part) => part.trim());
  rows.putKey(event.key, {
    labels: trimmed.filter((part) => part !== "").join(
      event.separator === "" ? "" : " / ",
    ),
    firstCode: event.key.split("", 2).map((part) => part.trim()).join(),
  });
});

export default pattern<Board, Visible & Verbs & { [UI]: unknown }>(
  ({ rows }) => ({
    routes: rows.toSorted(compareRowKeys).map((route) => ({
      $key: rowKey(route),
      labels: route.labels,
      firstCode: route.firstCode,
    })),
    label: label({ rows }),
    [UI]: template((view: Visible, verbs: Verbs) => (
      <section>
        <h2>UTF-16 labels</h2>
        <button
          type="button"
          onClick={() =>
            verbs.label({
              key: "north",
              text: " Dock A, , Dock B 🛶 ",
              separator: ",",
              limit: 128,
            })}
        >
          Label north route
        </button>
        <button
          type="button"
          onClick={() =>
            verbs.label({
              key: "astral",
              text: " A 🛶 B 𐐷 ",
              separator: "",
              limit: 128,
            })}
        >
          Join code units
        </button>
        <ol>
          {view.routes.map((route) => (
            <li key={route.$key}>
              <h3>{route.$key}</h3>
              <span>{route.labels}</span>
              <span>{route.firstCode}</span>
            </li>
          ))}
        </ol>
      </section>
    )),
  }),
);
