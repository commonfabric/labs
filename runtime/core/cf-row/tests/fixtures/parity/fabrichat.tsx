/** Exercises FabriChat's paging handler on a timeline shared by two viewers. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import { type Chat, earlier } from "./paging.ts";

interface Timeline extends Chat {
  messages: Default<{ text: string }[], []>;
}
const post = handler<{ texts: string[] }, Timeline>(({ texts }, s) => {
  for (const text of texts) s.messages.push({ text });
});

/** Exposes the visible message window and the control for expanding it. */
export const Messages = pattern((s: PatternState<Timeline>) => {
  const more = earlier(s);
  const visible = s.messages.slice(-s.count);
  return {
    post: post(s),
    more,
    visible: visible.map((row) => row.text),
    [UI]: (
      <section>
        {s.messages.length > visible.length && s.count < 100 && (
          <button
            type="button"
            onClick={() => more({ count: s.count })}
          >
            Show earlier messages
          </button>
        )}
      </section>
    ),
  };
});
