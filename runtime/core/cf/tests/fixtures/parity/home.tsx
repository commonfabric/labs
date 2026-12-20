/** Filters catalog entries with Home's membership, kind and search rules. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import { matches } from "./model.ts";

type Filter = { membership: string; kind: string; query: string };
type Panel = {
  membership: Default<string, "saved">;
  kind: Default<string, "">;
  query: Default<string, "">;
};

const select = handler<Filter, Panel>(({ membership, kind, query }, s) => {
  s.membership = membership;
  s.kind = kind;
  s.query = query;
});

/** Exposes the visibility of rooms in three distinct membership states. */
export const Catalog = pattern((s: PatternState<Panel>) => {
  const show = select(s);
  return {
    show,
    studio: matches(
      "saved",
      "Studio",
      "social-0",
      "South",
      "chat",
      s.membership,
      s.kind,
      s.query,
    ),
    school: matches(
      "saved",
      "Class",
      "social-1",
      "North",
      "loom",
      s.membership,
      s.kind,
      s.query,
    ),
    old: matches(
      "deleted",
      "Old",
      "social-3",
      "South",
      "chat",
      s.membership,
      s.kind,
      s.query,
    ),
    future: matches(
      "offered",
      "Book club",
      "social-4",
      "South",
      "chat",
      s.membership,
      s.kind,
      s.query,
    ),
    [UI]: (
      <section>
        <button
          type="button"
          onClick={() => show({ membership: "deleted", kind: "", query: "" })}
        >
          Deleted
        </button>
        <button
          type="button"
          onClick={() => show({ membership: "other", kind: "", query: "" })}
        >
          Other states
        </button>
      </section>
    ),
  };
});
