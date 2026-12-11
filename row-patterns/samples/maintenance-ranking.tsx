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
  publicItemRoute,
  publicRecordLookup,
  publicSearchLookup,
  require,
  rowKey,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Asset extends Statement {
  label: string;
  serial: Integer;
  serviced: Integer;
  note: string;
}

interface ServiceClock {
  recent: Integer;
}

interface Workshop {
  equipment: PerSpace<LocalRelation<Asset, "issuer">>;
  ledger: PerSpace<LocalRelation<ServiceClock, "writer">>;
}

interface Service {
  key: string;
  label: string;
  serial: Integer;
}

interface Visible {
  cabinet: {
    $key: string;
    title: string;
    serial: Integer;
    serviced: Integer;
    note: string;
  }[];
  service: Verb<Service>;
  remove: Verb<{ key: string }>;
  logInspection: Verb<{ key: string }>;
}

const service = handler<Service, Workshop>(
  (event, { equipment, ledger }, { time }) => {
    equipment.putKey(event.key, {
      label: event.label,
      serial: event.serial,
      serviced: time,
      note: "Equipment maintenance",
    });
    ledger.putKey(event.key, { recent: time });
  },
);

const remove = handler<{ key: string }, Workshop>(
  (event, { equipment, ledger }) => {
    equipment.deleteKey(event.key);
    ledger.deleteKey(event.key);
  },
);

const logInspection = handler<{ key: string }, Workshop>(
  (event, { equipment, ledger }, { time }) => {
    require(equipment.hasKey(event.key));
    const old = ledger.field(event.key, "recent")!;
    ledger.putKey(event.key, { recent: old > time ? old : time });
  },
);

export const activity = publicActivityWindow(
  "cabinet",
  "serial",
  "maintenance",
  "recent",
  "ledger",
);
export const record = publicRecordLookup("cabinet", [
  "title",
  "serial",
  "serviced",
]);
export const findEquipment = publicSearchLookup(
  "cabinet",
  "serial",
  "title",
  "note",
);
export const address = publicItemRoute("key");

export default pattern<Workshop, Visible & { [UI]: unknown }>((
  { equipment, ledger },
) => ({
  cabinet: equipment.toSorted((left, right) =>
    right.serial - left.serial || compareRowKeys(left, right)
  ).slice(0, 2).map((row) => ({
    $key: rowKey(row),
    title: row.label,
    serial: row.serial,
    serviced: row.serviced,
    note: row.note,
  })),
  service: service({ equipment, ledger }),
  remove: remove({ equipment, ledger }),
  logInspection: logInspection({ equipment, ledger }),
  [UI]: template(
    (
      view: Pick<Visible, "cabinet">,
      _verbs: Pick<Visible, "service" | "remove">,
    ) => (
      <section aria-label="Maintenance history">
        <h2>Maintenance history</h2>
        <ol>
          {view.cabinet.map((item) => <li key={item.$key}>{item.title}</li>)}
        </ol>
        <button type="button" data-activity-page="more">Older records</button>
        <button type="button" data-activity-page="fewer">Latest only</button>
      </section>
    ),
  ),
}));
