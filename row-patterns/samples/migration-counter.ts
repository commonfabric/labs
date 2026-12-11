import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import type {
  Integer,
  LocalRelation,
} from "@commonfabric/pattern-language/prototype";

interface Counter {
  value: Integer;
}

interface State {
  counters: PerSpace<LocalRelation<Counter, "writer">>;
}

interface SetValue {
  id: string;
  value: Integer;
}

interface Projection {
  focus: Integer | null;
  set: Verb<SetValue>;
  clear: Verb<{ id: string }>;
}

const set = handler<SetValue, State>((event, { counters }) => {
  counters.putKey(event.id, { value: event.value });
});

const clear = handler<{ id: string }, State>((event, { counters }) => {
  counters.deleteKey(event.id);
});

export default pattern<State, Projection>(({ counters }) => ({
  focus: counters.field("seed000000", "value"),
  set: set({ counters }),
  clear: clear({ counters }),
}));
