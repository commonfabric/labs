// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Provider-owned views and the contract shared by the attachment picker. */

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

/** Each provider defines the effect of toggling its preview. */
export interface Attachment {
  title: string;
  toggle: Verb<void>;
}

interface Disclosure {
  expanded: PerSession<Default<boolean, false>>;
}

const toggle = handler<void, Disclosure>((_, s) => {
  s.expanded = !s.expanded;
});

interface NoteInput extends Disclosure {
  title: Default<string, "Field notes">;
}

/** Labels a note independently of its Markdown content. */
export const Note = pattern((s: PatternState<NoteInput>) => ({
  title: s.title,
  toggle: toggle(s),
  expanded: s.expanded,
  [UI]: (
    <strong style="display:inline-block;padding:3px 7px;border-radius:7px;font-size:12px;margin-right:5px;color:#215468;background-color:#dbf2f5">
      Note
    </strong>
  ),
}));

interface PollInput extends Disclosure {
  question: Default<string, "Best day?">;
}

/** A poll uses its question as the attachment title. */
export const Poll = pattern((s: PatternState<PollInput>) => ({
  title: s.question,
  toggle: toggle(s),
  expanded: s.expanded,
  [UI]: (
    <strong style="display:inline-block;padding:3px 7px;border-radius:7px;font-size:12px;margin-right:5px;color:#7649a1;background-color:#f0e5ff">
      Poll
    </strong>
  ),
}));

interface LinkInput extends Disclosure {
  title: Default<string, "Reference">;
}

/** Identifies a web reference. */
export const LinkCard = pattern((s: PatternState<LinkInput>) => ({
  title: s.title,
  toggle: toggle(s),
  expanded: s.expanded,
  [UI]: (
    <strong style="display:inline-block;padding:3px 7px;border-radius:7px;font-size:12px;margin-right:5px;color:#244db4;background-color:#e1eaff">
      Link
    </strong>
  ),
}));

/** Renders a provider through its minimum interface. */
export const Adapter = pattern((
  s: PatternState<{ item: InstanceRef<Attachment> }>,
) => ({
  [UI]: (
    <div>
      {s.item}
    </div>
  ),
}));

/** Binds the three independent providers to the same consumer. */
export const Gallery = pattern((s: PatternState<{ title: string }>) => {
  const note = Note({ title: s.title });
  const poll = Poll({ question: "Best day?" });
  const link = LinkCard({ title: "Reference" });
  return {
    [UI]: (
      <div>
        <Adapter item={note} />
        <Adapter item={poll} />
        <Adapter item={link} />
      </div>
    ),
  };
});
