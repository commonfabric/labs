import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compositeKey,
  type Integer,
  type LocalRelation,
  nearest,
  type NearestResult,
  toVector,
} from "@commonfabric/pattern-language/prototype";

interface PointInput {
  id: string;
  x: Integer;
  y: Integer;
}

interface Point extends Statement {
  id: string;
  x: Integer;
  y: Integer;
}

interface State {
  points: PerSpace<LocalRelation<Point, "issuer", "issuer">>;
}

interface Output {
  hits: NearestResult<Point>[];
  write: Verb<PointInput>;
  remove: Verb<{ id: string }>;
}

const write = handler<PointInput, State>((event, { points }, { issuer }) => {
  points.putKey(compositeKey(issuer, event.id), {
    id: event.id,
    x: event.x,
    y: event.y,
  });
});

const remove = handler<{ id: string }, State>(
  (event, { points }, { issuer }) => {
    points.deleteKey(compositeKey(issuer, event.id));
  },
);

export default pattern<State, Output>(({ points }) => ({
  hits: nearest(points, (row) => toVector([row.x, row.y]), toVector([0, 0]), {
    metric: "euclidean",
  }).slice(0, 2),
  write: write({ points }),
  remove: remove({ points }),
}));
