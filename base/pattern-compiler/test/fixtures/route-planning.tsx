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

interface Route {
  minutes: Integer;
  bays: Integer;
  capacity: Integer;
}
interface Request {
  key: string;
  minutes: Integer;
  interval: Integer;
  capacity: Integer;
}
interface Depot {
  routes: PerSpace<LocalRelation<Route, "writer">>;
}
interface Visible {
  routes: {
    $key: string;
    hours: Integer;
    bays: Integer;
    ratio: number;
  }[];
}
interface Verbs {
  plan: Verb<Request>;
}

const plan = handler<Request, Depot>((event, { routes }) => {
  require(event.capacity > 0);
  const ratio = event.minutes / event.interval;
  require(Number.isNaN(ratio) === false);
  const rounded = Math.round(ratio * 1.25);
  const bays = Math.min(event.capacity, Math.max(0, rounded));
  routes.putKey(event.key, {
    minutes: event.minutes,
    capacity: event.capacity,
    bays,
  });
});

export default pattern<Depot, Visible & Verbs & { [UI]: unknown }>(
  ({ routes }) => ({
    routes: routes.toSorted(compareRowKeys).map((route) => ({
      $key: rowKey(route),
      hours: Math.min(23, Math.max(0, Math.floor(route.minutes / 60))),
      bays: route.bays,
      ratio: route.bays / route.capacity,
    })),
    plan: plan({ routes }),
    [UI]: template((view: Visible, verbs: Verbs) => (
      <section>
        <h2>Route planning</h2>
        <button
          type="button"
          onClick={() =>
            verbs.plan({
              key: "north",
              minutes: 155,
              interval: 60,
              capacity: 4,
            })}
        >
          Plan north route
        </button>
        <ol>
          {view.routes.map((route) => (
            <li key={route.$key}>
              <h3>{route.$key}</h3>
              <span>{route.hours} hours</span>
              <span>{route.bays} bays</span>
              <span>{route.ratio} utilization</span>
            </li>
          ))}
        </ol>
      </section>
    )),
  }),
);
