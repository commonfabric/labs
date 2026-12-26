// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Provider-owned views and the contract shared by the attachment picker. */

import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

/** Each provider defines the effect of pinning its preview. */
export interface Attachment {
  title: string;
  toggle: Verb<void>;
}

interface Pin {
  pinned: Default<boolean, false>;
  /** A pin and its counter change in the same provider action. */
  pinChanges: Default<number, 0>;
}

const toggle = handler<void, Pin>((_, s) => {
  s.pinned = !s.pinned;
  s.pinChanges = s.pinChanges + 1;
});

interface NoteInput extends Pin {
  title: Default<string, "Field notes">;
}

/** Labels a note independently of its Markdown content. */
export const Note = pattern((s: PatternState<NoteInput>) => ({
  title: s.title,
  pinChanges: s.pinChanges,
  toggle: toggle(s),
  [UI]: (
    <span>
      <strong
        title={s.title}
        style="display:inline-block;padding:3px 7px;border-radius:7px;font-size:12px;margin-right:5px;color:#215468;background-color:#dbf2f5"
      >
        {s.pinned ? "Note · Pinned" : "Note"}
      </strong>
      <small>Pin changes · {s.pinChanges}</small>
    </span>
  ),
}));

interface PollInput extends Pin {
  question: Default<string, "Best day?">;
}

/** A poll uses its question as the attachment title. */
export const Poll = pattern((s: PatternState<PollInput>) => ({
  title: s.question,
  toggle: toggle(s),
  [UI]: (
    <strong
      title={s.question}
      style="display:inline-block;padding:3px 7px;border-radius:7px;font-size:12px;margin-right:5px;color:#7649a1;background-color:#f0e5ff"
    >
      {s.pinned ? "Poll · Pinned" : "Poll"}
    </strong>
  ),
}));

interface LinkInput extends Pin {
  title: Default<string, "Reference">;
}

/** Identifies a web reference. */
export const LinkCard = pattern((s: PatternState<LinkInput>) => ({
  title: s.title,
  toggle: toggle(s),
  [UI]: (
    <strong
      title={s.title}
      style="display:inline-block;padding:3px 7px;border-radius:7px;font-size:12px;margin-right:5px;color:#244db4;background-color:#e1eaff"
    >
      {s.pinned ? "Link · Pinned" : "Link"}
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
