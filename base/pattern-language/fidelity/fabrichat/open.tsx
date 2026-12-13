// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Three independently authored pieces presented through one attachment slot. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type PerSession,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

interface Card {
  title: string;
  open: Verb<{ expanded: boolean }>;
}

interface Disclosure {
  expanded: PerSession<Default<boolean, false>>;
}

const show = handler<{ expanded: boolean }, Disclosure>(({ expanded }, s) => {
  s.expanded = expanded;
});

interface NoteInput extends Disclosure {
  title: string;
  text: string;
}

interface PollInput extends Disclosure {
  question: string;
  votes: number;
}

/** Exposes the stored heading and keeps the note's own view. */
export const Note = pattern((s: PatternState<NoteInput>) => ({
  title: s.title,
  open: show(s),
  [UI]: <article>{s.expanded ? s.text : s.title}</article>,
}));

/** Uses the poll question as its exported heading. */
export const Poll = pattern((s: PatternState<PollInput>) => ({
  title: s.question,
  open: show(s),
  [UI]: (
    <article>{s.question}{s.expanded && <span>{s.votes} votes</span>}</article>
  ),
}));

interface LinkInput extends Disclosure {
  title: string;
  url: string;
}

/** Reveals the provider's destination through the same disclosure verb. */
export const LinkCard = pattern((s: PatternState<LinkInput>) => ({
  title: s.title,
  open: show(s),
  [UI]: (
    <article>
      {s.title}
      {s.expanded && <a href={s.url}>{s.url}</a>}
    </article>
  ),
}));

interface Envelope {
  card: InstanceRef<Card>;
}

const reveal = handler<void, Envelope>((_, s) => {
  s.card.open({ expanded: true });
});

/** Dispatches without knowing the provider's input or its implementation. */
export const Adapter = pattern((s: PatternState<Envelope>) => ({
  [UI]: (
    <article>
      <button type="button" onClick={reveal(s)}>{s.card.title}</button>
      {s.card}
    </article>
  ),
}));

/** Supplies the same consumer with three different instances. */
export const Conversation = pattern((s: PatternState<{ title: string }>) => {
  const note = Note({ title: s.title, text: "North entrance" });
  const poll = Poll({ question: "Which entrance?", votes: 4 });
  const link = LinkCard({ title: "Map", url: "https://example.org/" });
  return {
    [UI]: (
      <section>
        <Adapter card={note} />
        <Adapter card={poll} />
        <Adapter card={link} />
      </section>
    ),
  };
});

export default Conversation;
