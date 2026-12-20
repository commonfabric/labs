/** Reads the example resource from the installed HTTP destination. */

import {
  type Default,
  fetchJson,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

/** The selected resource, with an empty path for no selection. */
type Request = {
  /** Path relative to the HTTP destination. */
  url: Default<string, "/api/example">;
};

const select = handler<{ url: string }, Request>((event, s) => {
  s.url = event.url;
});

/** Returns only a response that matches the current path and schema. */
export default pattern((s: PatternState<Request>) => {
  const fetched = fetchJson<{ answer: number; label: string }>({ url: s.url });
  return {
    url: s.url,
    select: select(s),
    result: fetched.result,
    pending: fetched.pending,
    error: fetched.error,
  };
});
