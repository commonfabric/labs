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
  return {
    [UI]: (
      <section>
        {messages.filter((m) => m.root === undefined).map((m) => (
          <p>
            {m.text} {messages.filter((reply) => reply.root === m).length}
          </p>
        ))}
      </section>
    ),
  };
});
