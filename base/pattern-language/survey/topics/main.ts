/** Topics board card paging and the activity-order expression. */

// Exercise the same public import an external pattern uses.
// deno-lint-ignore cf-package/no-self-import
import {
  type Default,
  handler,
  pattern,
  type PerUser,
  type Writable,
} from "@commonfabric/pattern-language";

const cardPage = 50;

interface Activity {
  lastActivityAt?: number;
  createdAt: number;
}

export function activityOrderOf(topic: Activity): number {
  const last = topic.lastActivityAt ?? 0;
  return last > 0 ? last : topic.createdAt;
}

const showMoreCards = handler<void, { shown: Writable<number> }>(
  (_, { shown }) => {
    shown.set((shown.get() ?? cardPage) + cardPage);
  },
);

const showFewerCards = handler<void, { shown: Writable<number> }>(
  (_, { shown }) => {
    shown.set(cardPage);
  },
);

interface CardPagingInput {
  shown: PerUser<Writable<Default<number, 50>>>;
  topicCount: number | undefined;
}

interface CardPagingOutput {
  showMore(): void;
  showFewer(): void;
  hasMoreCards: boolean;
  hasExtraPages: boolean;
}

export default pattern<CardPagingInput, CardPagingOutput>(
  ({ shown, topicCount }) => ({
    showMore: showMoreCards({ shown }),
    showFewer: showFewerCards({ shown }),
    hasMoreCards: (topicCount ?? 0) > shown.get(),
    hasExtraPages: shown.get() > cardPage,
  }),
);
