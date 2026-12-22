// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Exposes the handlers that the poll offers only on the host's controls. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import {
  addOption,
  cast,
  claimHost,
  join,
  logOption,
  type Poll,
  renameOption,
  selectOption,
} from "./main.tsx";

/** The handlers' own checks are all that keeps a voter from hosting here. */
export const HostActions = pattern((s: PatternState<Poll>) => ({
  join: join(s),
  claimHost: claimHost(s),
  addOption: addOption(s),
  select: selectOption(s),
  rename: renameOption(s),
  log: logOption(s),
  // The policy on a vote names this writer.
  cast: cast(s),
  options: s.options,
  visits: s.visits,
  [UI]: <div />,
}));
