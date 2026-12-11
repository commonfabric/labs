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

export interface Task extends Statement {
  title: string;
  position: Integer;
  done: boolean;
}

export interface Board {
  items: PerSpace<LocalRelation<Task, "issuer", "issuer">>;
}

export interface ItemView {
  $key: string;
  title: string;
  done: boolean;
}

export interface ButtonArgs {
  id: string;
  done: boolean;
}

export const setDone = handler<ButtonArgs, Board>((event, { items }) => {
  items.putKey(event.id, {
    title: items.field(event.id, "title")!,
    position: items.field(event.id, "position")!,
    done: event.done,
  });
});

export const Item = childPattern(
  setDone,
  "id",
  (item: ItemView, verbs: { setDone: Verb<{ done: boolean }> }) => (
    <article className="panel">
      <h3>{item.title}</h3>
      <p>{item.done ? "Completed" : "Open"}</p>
      <button type="button" onClick={() => verbs.setDone({ done: !item.done })}>
        {item.done ? "Reopen" : "Complete"}
      </button>
    </article>
  ),
);
