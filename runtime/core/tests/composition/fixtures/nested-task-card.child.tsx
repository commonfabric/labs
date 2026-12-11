import {
  handler,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  childPattern,
  compositeKey,
  type LocalRelation,
} from "@commonfabric/pattern-language/prototype";

interface Progress extends Statement {
  ownerId: string;
  done: boolean;
}

export interface ChildState {
  progress: PerSpace<LocalRelation<Progress, "issuer", "issuer">>;
}

export interface TaskView {
  $key: string;
  board: string;
  placement: string;
  title: string;
}

export const complete = handler<{ id: string }, ChildState>(
  (event, { progress }, { issuer }) => {
    progress.putKey(compositeKey(issuer, event.id), {
      ownerId: event.id,
      done: true,
    });
  },
);

export const clear = handler<{ id: string }, ChildState>(
  (event, { progress }, { issuer }) => {
    progress.putKey(compositeKey(issuer, event.id), {
      ownerId: event.id,
      done: false,
    });
  },
);

export const Card = childPattern(
  [complete, clear],
  "id",
  (
    item: TaskView & { done?: boolean },
    verbs: {
      complete: Verb<Record<string, never>>;
      clear: Verb<Record<string, never>>;
    },
    inputs: { boardTitle: string },
  ) => (
    <article>
      <h3>{item.title}</h3>
      <p>Board: {inputs.boardTitle}</p>
      <p>{item.done ? "Completed" : "Open"}</p>
      <button type="button" onClick={() => verbs.complete({})}>Complete</button>
      <button type="button" onClick={() => verbs.clear({})}>Clear</button>
    </article>
  ),
  { relation: "progress", defaults: { done: false }, perUser: true },
);
