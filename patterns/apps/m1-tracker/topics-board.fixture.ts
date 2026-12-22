/** Minimal compiled-row fixture modeling Watershed's Topics board. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
} from "@commonfabric/pattern-language";

interface FixtureTopic {
  author: string;
  body: string;
  commentCount: number;
  continuation: string[];
  filedAt: number;
  lastActivityAt: number;
  number: number;
  title: string;
}

interface TopicsFixtureState {
  lastNumber: PerSpace<Default<number, 0>>;
  revision: PerSpace<Default<number, 0>>;
  topics: PerSpace<Default<FixtureTopic[], []>>;
}

type FilingEvent = {
  rows: {
    author: string;
    body: string;
    continuation: string[];
    title: string;
  }[];
};

const file = handler<FilingEvent, TopicsFixtureState>(
  ({ rows }, state, { time }) => {
    state.revision = state.revision + 1;
    let nextNumber = state.lastNumber;
    for (const row of rows) {
      const title = row.title.trim();
      if (title === "") throw new Error("A topic needs a title.");
      nextNumber += 1;
      state.topics.push({
        author: row.author.trim(),
        body: row.body,
        commentCount: 0,
        continuation: row.continuation,
        filedAt: time,
        lastActivityAt: time,
        number: nextNumber,
        title,
      });
    }
    state.lastNumber = nextNumber;
  },
);

const recordComment = handler<
  { number: number },
  Pick<TopicsFixtureState, "revision" | "topics">
>(({ number }, state, { time }) => {
  const row = state.topics.find((t) => t.number === number);
  if (row === undefined) return;
  row.commentCount = row.commentCount + 1;
  row.lastActivityAt = time;
  state.revision = state.revision + 1;
});

export const TopicsBoardFixture = pattern(
  (state: PatternState<TopicsFixtureState>) => {
    // Shared computations before return export singleton arrays matching
    // `TopicsBoardView`'s optional `activity` and `topics` projections.
    const activity = state.topics.map((row) => ({
      activity: row.lastActivityAt,
      author: row.author,
      count: row.commentCount,
      filed: row.filedAt,
      number: row.number,
      title: row.title,
    }));
    const topics = state.topics.map((row) => ({
      author: row.author,
      body: row.body,
      continuation: row.continuation,
      number: row.number,
      title: row.title,
    }));
    return {
      activity,
      file: file(state),
      recordComment: recordComment(state),
      revision: state.revision,
      topics,
    };
  },
);
