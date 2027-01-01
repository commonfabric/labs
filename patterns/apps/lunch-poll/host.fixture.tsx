// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Exposes the handlers that the poll offers only on the host's controls. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import {
  addOption,
  cast,
  claimHost,
  clear,
  join,
  logOption,
  type Poll,
  removeOption,
  renameOption,
  reset,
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
  // Bind every handler named by the vote fields.
  cast: cast(s),
  clear: clear(s),
  removeOption: removeOption(s),
  reset: reset(s),
  options: s.options,
  visits: s.visits,
  [UI]: <div />,
}));
