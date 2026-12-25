// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import { handler } from "@commonfabric/pattern-language";
import { type Change, type Chat } from "./rows.tsx";

/** Replaces the main draft for this session. */
export const input = handler<Change, Pick<Chat, "draft">>(({ detail }, s) => {
  s.draft = detail.value;
});

/** Replaces the text of the message that is being edited. */
export const revise = handler<Change, Pick<Chat, "revision">>(
  ({ detail }, s) => {
    s.revision = detail.value;
  },
);

/** Replaces the reply draft for this session. */
export const keepReply = handler<Change, Pick<Chat, "replyDraft">>(
  ({ detail }, s) => {
    s.replyDraft = detail.value;
  },
);

/** Discards only the main draft. */
export const clear = handler<void, Pick<Chat, "draft">>((_, s) => {
  s.draft = "";
});

