// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Checks a single boundary of the FabriChat composition contract. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Message {
  text: string;
  root?: Message;
}

interface Chat {
  messages: Default<Message[], []>;
}

/** Counts replies by root reference across the entire room. */
export const Replies = pattern((s: PatternState<Chat>) => {
  const messages = s.messages;
  const counts = new Map<Message, number>();
  for (const reply of messages) {
    const parent = reply.root;
    if (parent !== undefined) counts.set(parent, (counts.get(parent) ?? 0) + 1);
  }
  return {
    [UI]: (
      <section>
        {messages.filter((m) => m.root === undefined).map((m) => (
          <p>{m.text} {counts.get(m) ?? 0}</p>
        ))}
      </section>
    ),
  };
});
