import {
  handler,
  pattern,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type Integer,
  type LocalRelation,
  publicItemRoute,
  publicRecordLookup,
  require,
  rowKey,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Marker {
  number: Integer;
  label: string;
}

interface Register {
  markers: PerSpace<LocalRelation<Marker, "writer">>;
}

interface Display {
  signs: (Marker & { $key: string })[];
}

type Actions = { post: Verb<Marker> };

const post = handler<Marker, Register>((event, { markers }) => {
  require(event.number > 0);
  markers.putKey(compositeKey(event.number), {
    number: event.number,
    label: event.label,
  });
});

export const publicMarker = publicRecordLookup("signs", ["number", "label"]);
export const markerRoute = publicItemRoute("number");

export default pattern<Register, Display & Actions & { [UI]: unknown }>((
  { markers },
) => ({
  signs: markers.toSorted((a, b) => compareRowKeys(a, b)).slice(0, 12).map((
    row,
  ) => ({
    $key: rowKey(row),
    number: row.number,
    label: row.label,
  })),
  post: post({ markers }),
  [UI]: template((view: Display, _actions: Actions) => (
    <section data-item-list="">
      <h2>Trail markers</h2>
      {view.signs.map((row) => (
        <a key={row.$key} href="#trail-register" data-item-key={row.number}>
          {row.label}
        </a>
      ))}
    </section>
  )),
}));
