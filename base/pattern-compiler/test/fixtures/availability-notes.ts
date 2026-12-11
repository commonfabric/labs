import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Note extends Statement {
  text: string;
}
interface State {
  notes: PerSpace<Note[]>;
}
interface Output {
  notes: { id: string; text: string }[];
  post: Verb<{ text: string }>;
  retract: Verb<{ key: string }>;
}
const post = handler<{ text: string }, State>(({ text }, { notes }) => {
  notes.push({ text });
});
const retract = handler<{ key: string }, State>(({ key }, { notes }) => {
  const mine = notes.find((note) => rowKey(note) === key);
  if (mine !== undefined) notes.remove(mine);
});
export default pattern<State, Output>(({ notes }) => ({
  notes: notes.toSorted(compareRowKeys).map((note) => ({
    id: rowKey(note),
    text: note.text,
  })),
  post: post({ notes }),
  retract: retract({ notes }),
}));
