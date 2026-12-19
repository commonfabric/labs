import {
  fetchText,
  pattern,
  type PatternState,
  type Wish,
} from "@commonfabric/pattern-language";

type Input = {
  patternIndex: Wish<{ url?: string } | undefined, "home", "patternIndex">;
};

/** Reads the viewer's chosen index or the server index if none is chosen. */
export default pattern((s: PatternState<Input>) => {
  const selected = s.patternIndex === undefined ? "" : s.patternIndex.url ?? "";
  const url = selected === "" ? "/api/patterns/index.md" : selected;
  const response = fetchText({ url });
  const body = response.result ?? "";
  const error = response.error ?? "";
  return {
    url,
    pending: response.pending,
    error: error === "" ? undefined : error,
    result: body === "" ? undefined : body,
  };
});
