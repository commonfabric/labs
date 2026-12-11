import {
  handler,
  pattern,
  type PerSpace,
  type PerUser,
  type Statement,
  UI,
  type Verb,
  type Writable,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compareText,
  compositeKey,
  type LocalRelation,
  require,
  rowKey,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Link {
  cabinet: string;
}

interface Cabinet {
  title: string;
}

interface Pin extends Statement {
  cabinet: string;
}

interface Index {
  admitted: PerSpace<LocalRelation<Cabinet, "owner">>;
  pointer: PerUser<Writable<Link | null>>;
  pins: PerUser<LocalRelation<Pin, "issuer", "issuer">>;
}

interface Card {
  $key: string;
  title: string;
}

interface Output {
  supplied: Card[];
  focused: string | null;
  saved: Card[];
  choose: Verb<Link>;
  remember: Verb<Link>;
  [UI]: unknown;
}

const choose = handler<Link, Pick<Index, "admitted" | "pointer">>(
  (event, { admitted, pointer }) => {
    require(admitted.hasKey(event.cabinet));
    pointer.set({ cabinet: event.cabinet });
  },
);

const remember = handler<Link, Pick<Index, "admitted" | "pins">>(
  (event, { admitted, pins }, { issuer }) => {
    require(admitted.hasKey(event.cabinet));
    pins.putKey(compositeKey(issuer, event.cabinet), {
      cabinet: event.cabinet,
    });
  },
);

export default pattern<Index, Output>(({ admitted, pointer, pins }) => ({
  supplied: admitted.toSorted(compareRowKeys).map((row) => ({
    $key: rowKey(row),
    title: row.title,
  })),
  focused: pointer.get()?.cabinet ?? null,
  saved: pins.map((row) => ({
    $key: row.cabinet,
    title: admitted.field(row.cabinet, "title")!,
  })).toSorted((left, right) => compareText(left.$key, right.$key)),
  choose: choose({ admitted, pointer }),
  remember: remember({ admitted, pins }),
  [UI]: template((
    view: Pick<Output, "supplied">,
    verbs: Pick<Output, "choose" | "remember">,
  ) => (
    <section aria-label="Cabinet directory">
      <h2>Cabinet directory</h2>
      <div>
        {view.supplied.map((card) => (
          <article key={card.$key}>
            <a href={"#room-notebook?instance=" + card.$key}>{card.title}</a>
            <button
              type="button"
              onClick={() => verbs.choose({ cabinet: card.$key })}
            >
              Choose {card.title}
            </button>
            <button
              type="button"
              onClick={() => verbs.remember({ cabinet: card.$key })}
            >
              Remember {card.title}
            </button>
          </article>
        ))}
      </div>
    </section>
  )),
}));
