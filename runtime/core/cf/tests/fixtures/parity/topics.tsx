/** Records the author and filing time returned by the board's audit function. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

import { audit } from "./audit.ts";

type Entries = {
  entries: Default<{ name: string; by: Principal; at: number }[], []>;
};

const file = handler<{ author: string }, Entries>(
  ({ author }, s, { issuer, time }) => {
    const stamp = audit(author, issuer, time);
    s.entries.push({
      name: stamp.by.name,
      by: stamp.by.principal,
      at: stamp.at,
    });
  },
);

/** Projects author names and stamps independently of the board's page size. */
export const Authors = pattern((s: PatternState<Entries>) => {
  const submit = file(s);
  return {
    file: submit,
    authors: s.entries.map((row) => ({
      name: row.name,
      by: row.by,
      at: row.at,
    })),
    [UI]: (
      <button type="button" onClick={() => submit({ author: " Bea " })}>
        File topic
      </button>
    ),
  };
});
