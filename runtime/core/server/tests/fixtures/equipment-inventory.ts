import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type LocalRelation,
  requestId,
  require,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Equipment {
  label: string;
  available: boolean;
}

interface State {
  equipment: PerSpace<LocalRelation<Equipment, "writer">>;
}

interface Add {
  label: string;
}

interface Reserve {
  key: string;
  open: boolean;
}

interface Rename {
  key: string;
  label: string;
}

interface View {
  inventory: (Equipment & { $key: string })[];
  add: Verb<Add>;
  reserve: Verb<Reserve>;
  rename: Verb<Rename>;
}

const add = handler<Add, State>((event, { equipment }, { issuer }) => {
  equipment.putKey(compositeKey(issuer, requestId()), {
    label: event.label,
    available: true,
  });
});

const reserve = handler<Reserve, State>((event, { equipment }) => {
  const tool = equipment.find((row) => rowKey(row) === event.key);
  require(tool !== undefined);
  equipment.putKey(event.key, { label: tool.label, available: event.open });
});

const rename = handler<Rename, State>((event, { equipment }) => {
  const tool = equipment.find((row) => rowKey(row) === event.key);
  require(tool !== undefined);
  equipment.putKey(event.key, {
    label: event.label,
    available: tool.available,
  });
});

export default pattern<State, View>(({ equipment }) => ({
  inventory: equipment.toSorted((a, b) => compareRowKeys(a, b)).map((row) => ({
    $key: rowKey(row),
    label: row.label,
    available: row.available,
  })),
  add: add({ equipment }),
  reserve: reserve({ equipment }),
  rename: rename({ equipment }),
}));
