import {
  handler,
  type Verb,
  type Writable,
} from "@commonfabric/pattern-language";
import { childPattern } from "@commonfabric/pattern-language/prototype";

export interface Item {
  $key: string;
  title: string;
  done: boolean;
}

interface Binding {
  completion: Writable<boolean>;
}

interface Owner {
  id: string;
}

export const toggle = handler<Owner, Binding>((_event, { completion }) => {
  completion.set(completion.get() === false);
});

export const reset = handler<Owner, Binding>((_event, { completion }) => {
  completion.set(false);
});

export const ItemToggle = childPattern(
  toggle,
  "id",
  (item: Item, verbs: { toggle: Verb<Record<never, never>> }) => (
    <button
      type="button"
      onClick={() => verbs.toggle({})}
    >
      {item.title + (item.done ? " is complete" : " is open")}
    </button>
  ),
);

export const ItemReset = childPattern(
  reset,
  "id",
  (item: Item, verbs: { reset: Verb<Record<never, never>> }) => (
    <button
      type="button"
      disabled={item.done === false}
      onClick={() => verbs.reset({})}
    >
      {"Reset " + item.title}
    </button>
  ),
);
