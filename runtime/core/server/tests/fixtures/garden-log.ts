import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type Integer,
  type LocalRelation,
  type LocalRowLink,
  require,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Observation extends Statement {
  note: string;
  parent: LocalRowLink;
  order: Integer;
}

interface Flag extends Statement {
  observationId: string;
  needsWater: boolean;
}

interface State {
  observations: PerSpace<LocalRelation<Observation, "issuer">>;
  flags: PerSpace<LocalRelation<Flag, "issuer">>;
}

interface Note {
  note: string;
}

interface FollowUp extends Note {
  parent: string;
}

interface Mark {
  observationId: string;
  needsWater: boolean;
}

interface View {
  observations: { $key: string; note: string; parent: string }[];
  flags: { observationId: string; needsWater: boolean }[];
  log: Verb<Note>;
  followUp: Verb<FollowUp>;
  mark: Verb<Mark>;
}

const log = handler<Note, Pick<State, "observations">>(
  (event, { observations }) => {
    observations.push({
      note: event.note,
      parent: "",
      order: observations.reduce((highest, row) =>
        Math.max(highest, row.order), observations[0]?.order ?? 0) + 1,
    });
  },
);

const followUp = handler<FollowUp, Pick<State, "observations">>(
  (event, { observations }) => {
    const root = observations.find((row) => rowKey(row) === event.parent);
    require(root !== undefined);
    require(root.parent === "");
    observations.push({
      note: event.note,
      parent: event.parent,
      order: observations.reduce((highest, row) =>
        Math.max(highest, row.order), observations[0]?.order ?? 0) + 1,
    });
  },
);

const mark = handler<Mark, State>(
  (event, { flags, observations }, { issuer }) => {
    require(observations.hasKey(event.observationId));
    flags.putKey(compositeKey(issuer, event.observationId), {
      observationId: event.observationId,
      needsWater: event.needsWater,
    });
  },
);

export default pattern<State, View>(({ observations, flags }) => ({
  observations: observations.toSorted((a, b) =>
    (a.order - b.order) || compareRowKeys(a, b)
  ).map((
    row,
  ) => ({
    $key: rowKey(row),
    note: row.note,
    parent: row.parent,
  })),
  flags: flags.toSorted((a, b) => compareRowKeys(a, b)).map((row) => ({
    observationId: row.observationId,
    needsWater: row.needsWater,
  })),
  log: log({ observations }),
  followUp: followUp({ observations }),
  mark: mark({ flags, observations }),
}));
