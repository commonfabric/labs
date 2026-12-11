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
  requestId,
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

interface PersonalCabinet extends Statement {
  token: string;
  caption: string;
}

interface Index {
  admitted: PerSpace<LocalRelation<Cabinet, "owner">>;
  pointer: PerUser<Writable<Link | null>>;
  pins: PerUser<LocalRelation<Pin, "issuer", "issuer">>;
  owned: PerUser<LocalRelation<PersonalCabinet, "issuer", "issuer">>;
}

interface Card {
  $key: string;
  title: string;
}

interface Output {
  supplied: Card[];
  focused: string | null;
  saved: Card[];
  personal: Card[];
  establish: Verb<Cabinet>;
  relabel: Verb<{ cabinet: string; title: string }>;
  retire: Verb<Link>;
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

const establish = handler<Cabinet, Pick<Index, "owned">>(
  (event, { owned }, { issuer }) => {
    const caption = event.title.trim();
    require(caption !== "");
    owned.putKey(compositeKey(issuer, requestId()), {
      token: requestId(),
      caption: caption,
    });
  },
);

const relabel = handler<
  { cabinet: string; title: string },
  Pick<Index, "owned">
>(
  (event, { owned }, { issuer }) => {
    const key = compositeKey(issuer, event.cabinet);
    require(owned.hasKey(key));
    owned.putKey(key, { token: event.cabinet, caption: event.title });
  },
);

const retire = handler<Link, Pick<Index, "owned">>(
  (event, { owned }, { issuer }) => {
    owned.deleteKey(compositeKey(issuer, event.cabinet));
  },
);

export default pattern<Index, Output>(({ admitted, pointer, pins, owned }) => ({
  supplied: admitted.toSorted(compareRowKeys).map((row) => ({
    $key: rowKey(row),
    title: row.title,
  })),
  focused: pointer.get()?.cabinet ?? null,
  saved: pins.map((row) => ({
    $key: row.cabinet,
    title: admitted.field(row.cabinet, "title")!,
  })).toSorted((left, right) => compareText(left.$key, right.$key)),
  personal: owned.toSorted(compareRowKeys).map((row) => ({
    $key: row.token,
    title: row.caption,
  })),
  establish: establish({ owned }),
  relabel: relabel({ owned }),
  retire: retire({ owned }),
  choose: choose({ admitted, pointer }),
  remember: remember({ admitted, pins }),
  [UI]: template((
    view: Pick<Output, "supplied" | "personal">,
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
      <div>
        {view.personal.map((card) => (
          <article key={card.$key}>
            <a href={"#room-notebook?instance=" + card.$key}>{card.title}</a>
          </article>
        ))}
      </div>
    </section>
  )),
}));
