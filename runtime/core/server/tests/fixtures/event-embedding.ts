import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  type LocalRelation,
  scheduleLoopbackEmbedding,
} from "@commonfabric/pattern-language/prototype";

interface Document {
  id: string;
  text: string;
}

interface State {
  documents: PerSpace<LocalRelation<Document, "writer">>;
}

interface Output {
  hits: { row: Document; distance: number }[] | null;
  write: Verb<Document>;
  remove: Verb<{ id: string }>;
}

const write = handler<Document, State>((event, { documents }) => {
  documents.putKey(event.id, { id: event.id, text: event.text });
  scheduleLoopbackEmbedding(event.text);
});

const remove = handler<{ id: string }, State>((event, { documents }) => {
  documents.deleteKey(event.id);
});

export default pattern<State, Output>(({ documents }) => ({
  hits: null,
  write: write({ documents }),
  remove: remove({ documents }),
}));
