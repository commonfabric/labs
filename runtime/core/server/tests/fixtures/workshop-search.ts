import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type Integer,
  type LocalRelation,
  publicItemArchive,
  publicItemRoute,
  publicRecordLookup,
  publicSearchLookup,
  require,
  rowKey,
  seedRows,
} from "@commonfabric/pattern-language/prototype";

interface Entry {
  position: Integer;
  headline: string;
  notes: string;
}

interface Ledger {
  entries: PerSpace<LocalRelation<Entry, "writer">>;
}

interface Edit extends Entry {
  key: string;
}

interface Visible {
  entries: {
    $key: string;
    sequence: Integer;
    title: string;
    content: string;
  }[];
  put: Verb<Edit>;
  erase: Verb<{ key: string }>;
}

const put = handler<Edit, Ledger>((event, { entries }) => {
  require(event.position > 0);
  entries.putKey(event.key, {
    position: event.position,
    headline: event.headline,
    notes: event.notes,
  });
});

const erase = handler<{ key: string }, Ledger>((event, { entries }) => {
  entries.deleteKey(event.key);
});

export const workshopRecord = publicRecordLookup("entries", [
  "title",
  "content",
]);
export const workshopItem = publicItemRoute("key");
export const sourceArchive = publicItemArchive(
  "provenance",
  ["edition", "notes"],
  "entries",
  ["edition"],
);

export const workshopSearch = publicSearchLookup(
  "entries",
  "sequence",
  "title",
  "content",
);

export default pattern<Ledger, Visible>(
  ({ entries }) => ({
    entries: entries.toSorted((a, b) =>
      b.position - a.position || compareRowKeys(a, b)
    ).slice(0, 1).map((entry) => ({
      $key: rowKey(entry),
      sequence: entry.position,
      title: entry.headline,
      content: entry.notes,
    })),
    put: put({ entries }),
    erase: erase({ entries }),
  }),
);

export const initial = seedRows({
  entries: {
    "W-0013": { position: 1, headline: "Seeded caliper", notes: "Sample" },
  },
});
