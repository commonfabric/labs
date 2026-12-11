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
  publicItemChildWindow,
  publicItemRoute,
  publicRecordLookup,
  require,
  rowKey,
  seedRows,
  selectedItemPreviewRows,
  selectedItemState,
  selectedItemValue,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Equipment {
  title: string;
}

interface Part extends Statement {
  equipmentKey: string;
  label: string;
  receivedAt: Integer;
  withdrawnAt: Integer;
}

interface Store {
  equipment: PerSpace<LocalRelation<Equipment, "writer">>;
  parts: PerSpace<LocalRelation<Part, "issuer">>;
}

type Receive = { equipmentKey: string; label: string; receivedAt: Integer };
type Withdraw = { key: string };

interface Visible {
  equipment: { $key: string; title: string }[];
}

interface Verbs {
  receive: Verb<Receive>;
  withdraw: Verb<Withdraw>;
}

type View = Visible & Verbs & { [UI]: unknown };

const receive = handler<Receive, Store>((event, { equipment, parts }) => {
  require(equipment.hasKey(event.equipmentKey));
  require(event.label.trim() !== "" && event.receivedAt > 0);
  parts.push({
    equipmentKey: event.equipmentKey,
    label: event.label,
    receivedAt: event.receivedAt,
    withdrawnAt: 0,
  });
});

const withdraw = handler<Withdraw, Pick<Store, "parts">>(
  (event, { parts }, { issuer }) => {
    const part = parts.find((row) => rowKey(row) === event.key);
    require(part !== undefined);
    require(part.issuer === issuer && part.withdrawnAt === 0);
    parts.putKey(event.key, {
      equipmentKey: part.equipmentKey,
      label: part.label,
      receivedAt: part.receivedAt,
      withdrawnAt: 1,
    });
  },
);

export const initial = seedRows({
  equipment: {
    lathe: { title: "Bench lathe" },
    press: { title: "Shop press" },
  },
});

export const itemRoute = publicItemRoute("key");
export const record = publicRecordLookup("equipment", ["title"]);
export const newestParts = publicItemChildWindow(
  "parts",
  "equipmentKey",
  "receivedAt",
  "withdrawnAt",
  "inventory",
  "availableParts",
  ["label", "receivedAt"],
  2,
);

export default pattern<Store, View>(({ equipment, parts }) => ({
  equipment: equipment.toSorted(compareRowKeys).slice(0, 2).map((row) => ({
    $key: rowKey(row),
    title: row.title,
  })),
  receive: receive({ equipment, parts }),
  withdraw: withdraw({ parts }),
  [UI]: template((view: Visible, _verbs: Verbs) => (
    <div>
      {selectedItemState("active")
        ? (
          <section data-item-detail="" aria-label="Equipment">
            <a href="#" data-item-board="">Back to register</a>
            <h2>{selectedItemValue("title", "text")}</h2>
            {selectedItemPreviewRows([{
              projection: "inventory",
              collection: "availableParts",
              key: "id",
              fields: {
                name: ["label", "text"],
                arrived: ["receivedAt", "integer"],
              },
            }], 2).map((part) => (
              <p key={part.$key}>{part.name + " received " + part.arrived}</p>
            ))}
          </section>
        )
        : (
          <section data-item-list="" aria-label="Equipment register">
            {view.equipment.map((row) => (
              <article key={row.$key}>
                <a href="#" data-item-key={row.$key}>{row.title}</a>
              </article>
            ))}
          </section>
        )}
    </div>
  )),
}));
