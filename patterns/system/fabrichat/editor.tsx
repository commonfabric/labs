// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A session's two FabriChat drafts and timeline limit. */

import {
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import { choose, clear, detach, earlier, input, keepReply } from "./main.tsx";
import { type Chat, pieceTitle, selection } from "./rows.tsx";

import type { EditorSlot } from "./adapter.tsx";

type Editor =
  & Pick<
    Chat,
    "current" | "cards" | "picked" | "count" | "draft" | "replyDraft"
  >
  & { editor?: EditorSlot };

/** Lets a reader prepare a post and a reply without publishing either. */
export const RoomEditor = pattern((s: PatternState<Editor>) => {
  const more = earlier(s);
  const pick = choose(s);
  const selected = selection(s.picked);
  const cards = s.cards.filter((card) =>
    card.room === s.current && card.kind !== "removed"
  );
  return {
    cards: s.cards,
    picked: selected === undefined ? undefined : pieceTitle(selected),
    choose: pick,
    detach: detach(s),
    count: s.count,
    draft: s.draft,
    replyDraft: s.replyDraft,
    earlier: more,
    input: input(s),
    keepReply: keepReply(s),
    clear: clear(s),
    [UI]: (
      <section>
        {s.count < 100 && (
          <button
            type="button"
            onClick={() => more({ count: s.count })}
          >
            Show earlier messages
          </button>
        )}
        {s.editor ? <s.editor label="Message" /> : (
          <textarea
            aria-label="Message"
            value={s.draft}
            onInput={writeDraft(s)}
          />
        )}
        <button type="button" onClick={clear(s)}>Clear</button>
        <textarea
          aria-label="Thread reply"
          value={s.replyDraft}
          onInput={writeReply(s)}
        />
        {cards.map((card) => (
          <button
            type="button"
            onClick={() => pick({ card })}
          >
            {pieceTitle(card)}
          </button>
        ))}
        {selected !== undefined && (
          <button type="button" onClick={detach(s)}>
            {pieceTitle(selected)} ×
          </button>
        )}
      </section>
    ),
  };
});

/** Native textareas deliver the text in the event's value field. */
type TextChange = { type?: string; value?: string };

const writeDraft = handler<TextChange, Pick<Editor, "draft">>((event, s) => {
  if (event.value !== undefined) s.draft = event.value;
});

const writeReply = handler<TextChange, Pick<Editor, "replyDraft">>(
  (event, s) => {
    if (event.value !== undefined) s.replyDraft = event.value;
  },
);
