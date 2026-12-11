import {
  handler,
  pattern,
  type PerSpace,
  type PerUser,
  type Statement,
  UI,
  type Verb,
  type Writable,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type LocalRelation,
  requestId,
  require,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Draft {
  value: string;
  revision: string;
}

interface Note extends Statement {
  text: string;
}

interface State {
  draft: PerUser<Writable<Draft | null>>;
  notes: PerSpace<LocalRelation<Note, "issuer">>;
}

interface Visible {
  draftValue: string | null;
  draftRevision: string | null;
  ready: boolean;
  notes: { $key: string; text: string }[];
}

interface Verbs {
  keepDraft: Verb<{ value: string }>;
  sendDraft: Verb<Draft>;
}

const keepDraft = handler<{ value: string }, Pick<State, "draft">>(
  (event, { draft }) => {
    draft.set({ value: event.value, revision: requestId() });
  },
);

const sendDraft = handler<Draft, State>(
  (event, { draft, notes }, { issuer }) => {
    require(event.value.trim() !== "");
    require(event.value.startsWith("Refuse ") === false);
    require(notes.length < 12);
    const saved = draft.get();
    notes.putKey(compositeKey(issuer, requestId()), { text: event.value });
    if (
      saved !== null && saved.value === event.value &&
      saved.revision === event.revision
    ) {
      draft.set({ value: "", revision: event.revision });
    }
  },
);

export default pattern<State, Visible & Verbs & { [UI]: unknown }>(
  ({ draft, notes }) => ({
    draftValue: draft.get()?.value ?? null,
    draftRevision: draft.get()?.revision ?? null,
    ready: (draft.get()?.revision ?? null) !== null &&
      (draft.get()?.value ?? null) !== "",

    notes: notes.toSorted(compareRowKeys).slice(0, 12).map((note) => ({
      $key: rowKey(note),
      text: note.text,
    })),
    keepDraft: keepDraft({ draft }),
    sendDraft: sendDraft({ draft, notes }),
    [UI]: template((view: Visible, verbs: Verbs) => (
      <section aria-label="Room drafts">
        <h2>Room drafts</h2>
        <form onSubmit={submit(verbs.keepDraft)}>
          <label>
            Draft<textarea
              name="value"
              aria-label="Draft"
              value={view.draftValue ?? ""}
            />
          </label>
          <button type="submit">Keep draft</button>
        </form>
        <p id="current-draft">
          {view.ready ? view.draftValue : "No draft"}
        </p>
        {view.ready &&
          (
            <button
              type="button"
              onClick={() =>
                verbs.sendDraft({
                  value: view.draftValue ?? "",
                  revision: view.draftRevision ?? "",
                })}
            >
              Send saved draft
            </button>
          )}
        <ol>
          {view.notes.map((note) => <li key={note.$key}>{note.text}</li>)}
        </ol>
      </section>
    )),
  }),
);
