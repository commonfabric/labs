// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A linked, closed-world control for native compilation. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  type AuthoredByCurrentUser,
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  UI,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";
import { type Entry, Preview, ThreadEditor } from "./portable-rows.tsx";

interface Reply {
  root: Entry;
  author: Principal;
  text: AuthoredByCurrentUser<WriteAuthorizedBy<string, typeof send>>;
}

interface Timeline {
  entries: Default<Entry[], []>;
  replies: Default<Reply[], []>;
}

type Send = { root: Entry; text: string };

const send: (state: Timeline) => Verb<Send> = handler<Send, Timeline>(
  ({ root, text }, s, { issuer }) => {
    const target = s.entries.find((row) => row === root);
    if (target !== undefined) {
      s.replies.push({ root: target, author: issuer, text });
    }
  },
);

/** Links a reply to a heterogeneous piece after rechecking membership. */
export const TimelineView = pattern((s: PatternState<Timeline>) => ({
  send: send(s),
  [UI]: (
    <section>
      {s.entries.map((item) => (
        <div>
          <Preview item={item} />
          <ThreadEditor root={item} />
        </div>
      ))}
      {s.replies.map((reply) => <p>{reply.root.title} {reply.text}</p>)}
    </section>
  ),
}));
