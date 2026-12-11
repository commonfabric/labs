import {
  handler,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  childPattern,
  type Integer,
  type LocalRelation,
} from "@commonfabric/pattern-language/prototype";

export interface Item extends Statement {
  title: string;
  position: Integer;
  visible: boolean;
}

export interface Progress extends Statement {
  done: boolean;
}

export interface Board {
  items: PerSpace<LocalRelation<Item, "issuer", "issuer">>;
  progress: PerSpace<LocalRelation<Progress, "issuer", "issuer">>;
}

export interface ItemView {
  $key: string;
  title: string;
}

export interface ButtonArgs {
  id: string;
  done: boolean;
}

export const setDone = handler<ButtonArgs, Pick<Board, "progress">>(
  (event, { progress }) => {
    progress.putKey(event.id, { done: event.done });
  },
);

export const Card = childPattern(
  setDone,
  "id",
  (
    item: ItemView & { done: boolean },
    verbs: { setDone: Verb<{ done: boolean }> },
  ) => (
    <article>
      <h3>{item.title}</h3>
      <p>{item.done ? "Completed" : "Open"}</p>
      <button type="button" onClick={() => verbs.setDone({ done: !item.done })}>
        {item.done ? "Reopen" : "Complete"}
      </button>
      <cf-checkbox
        checked={item.done}
        oncf-change={() => verbs.setDone({ done: !item.done })}
      >
        {"Completed " + item.title}
      </cf-checkbox>
    </article>
  ),
  { relation: "progress", defaults: { done: false } },
);
