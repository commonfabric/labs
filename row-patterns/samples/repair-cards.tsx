import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type Integer,
  type LocalRelation,
  publicActivityWindow,
  publicItemArchive,
  publicItemRoute,
  publicRecordLookup,
  require,
  rowKey,
  selectedItemState,
  selectedItemValue,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Card extends Statement {
  label: string;
  priority: Integer;
}

interface Inspection {
  opened: Integer;
  latest: Integer;
  entries: Integer;
  revision: Integer;
}

interface Cabinet {
  inspections: PerSpace<LocalRelation<Inspection, "writer">>;
  cards: PerSpace<LocalRelation<Card, "issuer">>;
}

interface Rename {
  key: string;
  label: string;
}

interface Screen {
  repairs: { $key: string; label: string; priority: Integer }[];
  rename: Verb<Rename>;
  [UI]: unknown;
}

const rename = handler<Rename, Cabinet>(
  (event, { cards, inspections }, { time }) => {
    require(event.label.trim() !== "");
    const opened = inspections.hasKey(event.key)
      ? inspections.field(event.key, "opened")!
      : time;
    cards.putKey(event.key, { label: event.label.trim(), priority: 1 });
    inspections.putKey(event.key, {
      opened,
      latest: time,
      entries: 0,
      revision: 0,
    });
  },
);

export const rank = publicActivityWindow(
  "repairs",
  "priority",
  "schedule",
  "latest",
  "inspections",
  ["opened", "entries", "revision"],
);
export const route = publicItemRoute("key");
export const record = publicRecordLookup("repairs", ["label"], {
  ownership: "issuer",
  activity: "history",
});
export const captured = publicItemArchive("capture", ["remark"]);

export default pattern<Cabinet, Screen>(({ cards, inspections }) => ({
  repairs: cards.toSorted((a, b) => compareRowKeys(a, b)).slice(0, 20)
    .map((card) => ({
      $key: rowKey(card),
      label: card.label,
      priority: card.priority,
    })),
  rename: rename({ cards, inspections }),
  [UI]: template((
    view: Pick<Screen, "repairs">,
    verbs: Pick<Screen, "rename">,
  ) => (
    <section aria-label="Repair cards">
      {selectedItemState("active")
        ? (
          <section data-item-detail="" aria-label="Selected repair card">
            <h2>{selectedItemValue("label", "text")}</h2>
            <p>{selectedItemValue("authorship", "text", "$item")}</p>
            <p>{selectedItemValue("createdAt", "dateTime", "history")}</p>
            {selectedItemValue("canEdit", "boolean", "$item") && (
              <form
                onSubmit={submit(verbs.rename, {
                  key: selectedItemState("key"),
                })}
              >
                <label>
                  Repair name<input type="text" name="label" required />
                </label>
                <button type="submit">Rename repair</button>
              </form>
            )}
          </section>
        )
        : (
          <section data-item-list="" aria-label="Repair list">
            {view.repairs.map((card) => (
              <a key={card.$key} href="#" data-item-key={card.$key}>
                {card.label}
              </a>
            ))}
          </section>
        )}
    </section>
  )),
}));
