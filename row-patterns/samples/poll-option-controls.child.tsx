import {
  handler,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  childPattern,
  type LocalRelation,
} from "@commonfabric/pattern-language/prototype";

export interface Option extends Statement {
  title: string;
  visible: boolean;
}

interface Mark extends Statement {
  liked: boolean;
}

export interface Poll {
  options: PerSpace<LocalRelation<Option, "issuer", "issuer">>;
  marks: PerSpace<LocalRelation<Mark, "issuer", "issuer">>;
}

export interface OptionView {
  $key: string;
  title: string;
}

export interface Target {
  id: string;
}

export const castVote = handler<Target, Pick<Poll, "marks">>(
  (event, { marks }) => {
    marks.putKey(event.id, { liked: true });
  },
);

export const clearMyVote = handler<Target, Pick<Poll, "marks">>(
  (event, { marks }) => {
    marks.putKey(event.id, { liked: false });
  },
);

// The original option card renders parent-bound voting and clear streams.
export const OptionControls = childPattern(
  [castVote, clearMyVote],
  "id",
  (item: OptionView & { liked: boolean }, verbs: {
    castVote: Verb<Record<string, never>>;
    clearMyVote: Verb<Record<string, never>>;
  }) => (
    <article>
      <h3>{item.title}</h3>
      <p>{item.liked ? "Liked" : "No vote"}</p>
      <button
        type="button"
        disabled={item.liked}
        onClick={() => verbs.castVote({})}
      >
        Like
      </button>
      <button
        type="button"
        disabled={!item.liked}
        onClick={() => verbs.clearMyVote({})}
      >
        Clear my vote
      </button>
    </article>
  ),
  { relation: "marks", defaults: { liked: false } },
);
