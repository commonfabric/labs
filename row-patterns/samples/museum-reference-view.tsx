import { pattern, type PerSpace, UI } from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compareText,
  type Integer,
  type LocalRelation,
  publicItemRoute,
  publicRecordLookup,
  publicReferenceLookup,
  publicSearchLookup,
  rowKey,
  seedRows,
  selectedItemReferences,
  selectedItemReferenceState,
  selectedItemState,
  selectedItemValue,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Exhibit {
  shelf: Integer;
  caption: string;
  label: string;
}

interface Placement {
  currentExhibit: string;
  relatedExhibit: string;
}

interface State {
  exhibits: PerSpace<LocalRelation<Exhibit, "writer">>;
  placements: PerSpace<LocalRelation<Placement, "writer">>;
}

interface View {
  exhibits: (Exhibit & { $key: string })[];
  placements: Placement[];
  [UI]: unknown;
}

export const initial = seedRows({
  exhibits: {
    a: { shelf: 1, label: "Stone carving", caption: "Detail A" },
    b: { shelf: 2, label: "Bronze casting", caption: "Detail B" },
    c: { shelf: 3, label: "Painted vessel", caption: "Detail C" },
    d: { shelf: 4, label: "Unrelated textile", caption: "Detail D" },
  },
  placements: {
    ac: { currentExhibit: "a", relatedExhibit: "c" },
    cb: { currentExhibit: "c", relatedExhibit: "b" },
  },
});

export const labels = publicReferenceLookup(
  "exhibits",
  "placements",
  "currentExhibit",
  "relatedExhibit",
  "labels",
  ["shelf", "label"],
);
export const item = publicItemRoute("key");
export const details = publicRecordLookup("exhibits", [
  "label",
  "caption",
  "shelf",
]);
export const search = publicSearchLookup(
  "exhibits",
  "shelf",
  "label",
  "caption",
);

export default pattern<State, View>(({ exhibits, placements }) => ({
  exhibits: exhibits.toSorted(compareRowKeys).slice(0, 2).map((row) => ({
    $key: rowKey(row),
    shelf: row.shelf,
    label: row.label,
    caption: row.caption,
  })),
  placements: placements.toSorted((a, b) =>
    compareText(a.currentExhibit, b.currentExhibit) || compareRowKeys(a, b)
  ).map((row) => ({
    currentExhibit: row.currentExhibit,
    relatedExhibit: row.relatedExhibit,
  })),
  [UI]: template((
    view: Pick<View, "exhibits">,
    _verbs: Record<never, never>,
  ) => (
    <div>
      {selectedItemState("active")
        ? (
          <section data-item-detail="" aria-label="Exhibit">
            <h2>{selectedItemValue("label", "text")}</h2>
            {selectedItemReferenceState("linked") && (
              <section aria-label="Related exhibits">
                {selectedItemReferences("linked").map((row) => (
                  <a key={row.$key} href="#" data-item-key={row.itemKey}>
                    {row.title}
                  </a>
                ))}
              </section>
            )}
            {selectedItemReferenceState("choices") && (
              <ol aria-label="Available placements">
                {selectedItemReferences("choices").map((row) => (
                  <li key={row.$key}>{row.title}</li>
                ))}
              </ol>
            )}
          </section>
        )
        : (
          <section data-item-list="" aria-label="Exhibits">
            {view.exhibits.map((row) => (
              <article key={row.$key}>
                <a href="#" data-item-key={row.$key}>{row.label}</a>
              </article>
            ))}
          </section>
        )}
    </div>
  )),
}));
