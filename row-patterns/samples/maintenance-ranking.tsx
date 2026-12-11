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
  rowKey,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Asset extends Statement {
  label: string;
  serial: Integer;
  serviced: Integer;
}

interface Workshop {
  equipment: PerSpace<LocalRelation<Asset, "issuer">>;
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
  }[];
  service: Verb<Service>;
  remove: Verb<{ key: string }>;
}

const service = handler<Service, Workshop>(
  (event, { equipment }, { time }) => {
    equipment.putKey(event.key, {
      label: event.label,
      serial: event.serial,
      serviced: time,
    });
  },
);

const remove = handler<{ key: string }, Workshop>(
  (event, { equipment }) => {
    equipment.deleteKey(event.key);
  },
);

export const activity = publicActivityWindow(
  "cabinet",
  "serial",
  "maintenance",
  "serviced",
);
export const record = publicRecordLookup("cabinet", [
  "title",
  "serial",
  "serviced",
]);
export const address = publicItemRoute("key");

export default pattern<Workshop, Visible & { [UI]: unknown }>((
  { equipment },
) => ({
  cabinet: equipment.toSorted((left, right) =>
    right.serial - left.serial || compareRowKeys(left, right)
  ).slice(0, 2).map((row) => ({
    $key: rowKey(row),
    title: row.label,
    serial: row.serial,
    serviced: row.serviced,
  })),
  service: service({ equipment }),
  remove: remove({ equipment }),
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
