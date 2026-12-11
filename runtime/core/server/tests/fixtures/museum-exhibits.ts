import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compareText,
  type LocalRelation,
  publicReferenceLookup,
  rowKey,
  seedRows,
} from "@commonfabric/pattern-language/prototype";

interface Exhibit {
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

type Update = { id: string; caption: string; label: string };

interface View {
  exhibits: (Exhibit & { $key: string })[];
  placements: Placement[];
  update: Verb<Update>;
}

export const initial = seedRows({
  exhibits: {
    a: { label: "Stone carving", caption: "Large context A" },
    b: { label: "Bronze casting", caption: "Large context B" },
    c: { label: "Painted vessel", caption: "Large context C" },
    d: { label: "Unrelated textile", caption: "Large context D" },
  },
  placements: {
    ab: { currentExhibit: "a", relatedExhibit: "b" },
    ac: { currentExhibit: "a", relatedExhibit: "c" },
    cd: { currentExhibit: "c", relatedExhibit: "d" },
    missing: { currentExhibit: "a", relatedExhibit: "missing" },
  },
});

export const linkedLabels = publicReferenceLookup(
  "exhibits",
  "placements",
  "currentExhibit",
  "relatedExhibit",
  "labels",
  ["label"],
);

const update = handler<Update, Pick<State, "exhibits">>(
  (event, { exhibits }) => {
    exhibits.putKey(event.id, { label: event.label, caption: event.caption });
  },
);

export default pattern<State, View>(({ exhibits, placements }) => ({
  exhibits: exhibits.toSorted(compareRowKeys).slice(0, 1).map((row) => ({
    $key: rowKey(row),
    label: row.label,
    caption: row.caption,
  })),
  placements: placements.toSorted((a, b) =>
    compareText(a.currentExhibit, b.currentExhibit) || compareRowKeys(a, b)
  ).map((row) => ({
    currentExhibit: row.currentExhibit,
    relatedExhibit: row.relatedExhibit,
  })),
  update: update({ exhibits }),
}));
