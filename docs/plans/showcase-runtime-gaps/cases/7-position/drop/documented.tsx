/** @jsxImportSource @commonfabric/pattern-language */
import { handler, type Default, pattern, type PatternState, type PerSpace, UI } from "@commonfabric/pattern-language";

interface Thing {
  name: string;
  place: Default<number, 0>;
}

interface State {
  things: PerSpace<Default<Thing[], []>>;
}

const place = handler<{ detail: { sourceCell: Thing } }, State>(({ detail }) => {
  detail.sourceCell.place = 1;
});

export default pattern((s: PatternState<State>) => ({
  n: 1,
  things: s.things,
  [UI]: (
    <div>
      {s.things.map((thing) => (
        <cf-drag-source $cell={thing} type="thing">
          <p>{thing.name}</p>
        </cf-drag-source>
      ))}
      <cf-drop-zone accept="thing" oncf-drop={place(s)}>
        <p>Put it here</p>
      </cf-drop-zone>
    </div>
  ),
}));
