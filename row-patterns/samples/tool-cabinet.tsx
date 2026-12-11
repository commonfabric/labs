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
  seedRows,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Tool {
  available: Integer;
  label: string;
}
interface Cabinet {
  tools: PerSpace<LocalRelation<Tool, "writer">>;
}
type Movement =
  | { kind: "borrow"; tool: string; units: Integer }
  | { kind: "return"; tool: string; units: Integer };
interface Move {
  change: Movement;
}
interface Delivery {
  batch: { tools: readonly { tool: string; units: Integer }[] };
}
interface Verbs {
  move: Verb<Move>;
  receive: Verb<Delivery>;
}
interface Visible {
  tools: (Tool & { $key: string })[];
}
export const initial = seedRows({
  tools: {
    drill: { available: 3, label: "Cordless drill" },
    saw: { available: 2, label: "Hand saw" },
  },
});

const move = handler<Move, Cabinet>((event, { tools }) => {
  switch (event.change.kind) {
    case "borrow":
      {
        const available = tools.field(event.change.tool, "available");
        const label = tools.field(event.change.tool, "label");
        require(available !== null);
        require(label !== null);
        require(event.change.units > 0);
        require(available >= event.change.units);
        tools.putKey(event.change.tool, {
          available: available - event.change.units,
          label,
        });
      }
      break;
    case "return":
      {
        const available = tools.field(event.change.tool, "available");
        const label = tools.field(event.change.tool, "label");
        require(available !== null);
        require(label !== null);
        require(event.change.units > 0);
        tools.putKey(event.change.tool, {
          available: available + event.change.units,
          label,
        });
      }
      break;
  }
});
const receive = handler<Delivery, Cabinet>((event, { tools }) => {
  for (const line of event.batch.tools) {
    const available = tools.field(line.tool, "available");
    const label = tools.field(line.tool, "label");
    require(available !== null);
    require(label !== null);
    require(line.units > 0);
    tools.putKey(line.tool, { available: available + line.units, label });
  }
});

export default pattern<Cabinet, Visible & Verbs & { [UI]: unknown }>(
  ({ tools }) => ({
    tools: tools.toSorted(compareRowKeys).map((tool) => ({
      $key: rowKey(tool),
      label: tool.label,
      available: tool.available,
    })),
    move: move({ tools }),
    receive: receive({ tools }),
    [UI]: template((view: Visible, verbs: Verbs) => (
      <section className="panel">
        <h2>Tool cabinet</h2>
        <ol>
          {view.tools.map((tool) => (
            <li key={tool.$key}>
              <h3>{tool.label}</h3>
              <span>{tool.available} available</span>
              <button
                type="button"
                onClick={() =>
                  verbs.move({
                    change: { kind: "borrow", tool: tool.$key, units: 1 },
                  })}
              >
                Borrow
              </button>
              <button
                type="button"
                onClick={() =>
                  verbs.move({
                    change: { kind: "return", tool: tool.$key, units: 1 },
                  })}
              >
                Return
              </button>
            </li>
          ))}
        </ol>
        <button
          type="button"
          onClick={() =>
            verbs.receive({
              batch: {
                tools: [{ tool: "drill", units: 1 }, { tool: "saw", units: 1 }],
              },
            })}
        >
          Receive one of each
        </button>
      </section>
    )),
  }),
);
