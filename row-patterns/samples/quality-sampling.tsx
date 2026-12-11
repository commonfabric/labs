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

type Sample = { first: Integer; second: Integer };
type Input = { extra: boolean };
type Bench = { samples: PerSpace<LocalRelation<Sample, "writer">> };
type View = { samples: (Sample & { $key: string })[] };
type Verbs = { sample: Verb<Input> };

const sample = handler<Input, Bench>((event, { samples }, context) => {
  const first = context.random();
  if (event.extra) {
    const middle = context.random();
    require(middle >= 0);
    const second = context.random();
    samples.putKey("extra", {
      second: Math.floor(second * 65536),
      first: Math.floor(first * 65536),
    });
  } else {
    const second = context.random();
    samples.putKey("current", {
      second: Math.floor(second * 65536),
      first: Math.floor(first * 65536),
    });
  }
});

export default pattern<Bench, View & Verbs & { [UI]: unknown }>(
  ({ samples }) => ({
    samples: samples.toSorted(compareRowKeys).map((row) => ({
      $key: rowKey(row),
      first: row.first,
      second: row.second,
    })),
    sample: sample({ samples }),
    [UI]: template((view: View, verbs: Verbs) => (
      <section>
        <h2>Quality sampling</h2>
        <button type="button" onClick={() => verbs.sample({ extra: false })}>
          Draw two samples
        </button>
        <ol>
          {view.samples.map((row) => (
            <li key={row.$key}>{row.first} and {row.second}</li>
          ))}
        </ol>
      </section>
    )),
  }),
);
