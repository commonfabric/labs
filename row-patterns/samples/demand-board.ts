import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type LocalRelation,
} from "@commonfabric/pattern-language/prototype";

interface Card {
  title: string;
}

interface KeyedCard extends Card {
  id: string;
}

interface Board {
  cards: PerSpace<LocalRelation<Card, "writer">>;
  annotations: PerSpace<LocalRelation<Card, "writer">>;
}

interface Output {
  cards: Card[];
  count: number;
  file: Verb<KeyedCard>;
  annotate: Verb<KeyedCard>;
}

const file = handler<KeyedCard, Pick<Board, "cards">>((event, { cards }) => {
  cards.putKey(event.id, { title: event.title });
});

const annotate = handler<KeyedCard, Pick<Board, "annotations">>((
  event,
  { annotations },
) => {
  annotations.putKey(event.id, { title: event.title });
});

export default pattern<Board, Output>(({ cards, annotations }) => ({
  cards: cards.toSorted(compareRowKeys).map((card) => ({ title: card.title })),
  count: cards.length,
  file: file({ cards }),
  annotate: annotate({ annotations }),
}));
