/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The exports of a given line, for `network.test.tsx`. A map and the page of a
 * given line in one test are more than the compiler accepts in one program.
 */

import {
  type Default,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

import type { Keeper } from "./people.ts";

interface State {
  laterStops: Default<string, "">;
  laterWords: Default<string, "">;
  keepers: PerSpace<Default<Keeper[], []>>;
}

export default pattern((s: PatternState<State>) => ({
  laterStops: s.laterStops,
  laterWords: s.laterWords,
  keeper: s.keepers.at(0)?.principal,
  keeperName: s.keepers.at(0)?.name ?? "",
  [UI]: <p>{s.laterStops}</p>,
}));
