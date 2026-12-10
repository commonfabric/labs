import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compareText,
  compositeKey,
  type Integer,
  type LocalRelation,
  require,
  rowKey,
  seedRows,
} from "@commonfabric/pattern-language/prototype";

interface NumberSlot {
  number: Integer;
}

interface Topic extends Statement {
  number: Integer;
  title: string;
  body: string;
}

interface Reference extends Statement {
  sourceId: string;
  targetId: string;
}

interface Board {
  numbers: PerSpace<LocalRelation<NumberSlot, "writer">>;
  topics: PerSpace<LocalRelation<Topic, "issuer">>;
  references: PerSpace<LocalRelation<Reference, "issuer">>;
}

interface FileTopic {
  title: string;
  body: string;
}

interface AddReference {
  sourceId: string;
  targetId: string;
}

interface Output {
  topics: { $key: string; number: Integer; title: string; body: string }[];
  references: { sourceId: string; targetId: string }[];
  file: Verb<FileTopic>;
  addReference: Verb<AddReference>;
}

export const initial = seedRows({ numbers: { last: { number: 0 } } });

const fileTopic = handler<FileTopic, Pick<Board, "numbers" | "topics">>(
  (event, { numbers, topics }) => {
    const title = event.title.trim();
    require(title !== "");
    const number = numbers.field("last", "number")! + 1;
    topics.putKey(compositeKey(number), {
      number: number,
      title: title,
      body: event.body,
    });
    numbers.putKey("last", { number: number });
  },
);

const linkTopic = handler<AddReference, Pick<Board, "topics" | "references">>(
  (event, { topics, references }, { issuer }) => {
    require(topics.field(event.sourceId, "issuer") === issuer);
    require(topics.hasKey(event.targetId));
    require(event.sourceId !== event.targetId);
    const key = compositeKey(event.sourceId, event.targetId);
    references.putKey(key, {
      sourceId: event.sourceId,
      targetId: event.targetId,
    }, references.hasKey(key) === false);
  },
);

export default pattern<Board, Output>(({ numbers, topics, references }) => ({
  topics: topics.toSorted((a, b) =>
    (b.number - a.number) || compareRowKeys(a, b)
  ).slice(0, 50)
    .map((row) => ({
      $key: rowKey(row),
      number: row.number,
      title: row.title,
      body: row.body,
    })),
  references: references.toSorted((a, b) =>
    compareText(a.sourceId, b.sourceId) ||
    compareText(a.targetId, b.targetId) ||
    compareRowKeys(a, b)
  ).map((row) => ({ sourceId: row.sourceId, targetId: row.targetId })),
  file: fileTopic({ numbers, topics }),
  addReference: linkTopic({ topics, references }),
}));
