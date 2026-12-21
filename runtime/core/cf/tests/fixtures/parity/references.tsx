import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
import { type Board, citeTopic, file, mention } from "./board.ts";

/** Exposes the board's actual rows for direct verb arguments. */
export const References = pattern((s: PatternState<Board>) => ({
  topics: s.topics,
  mentions: s.mentions,
  revision: s.revision ?? 0,
  file: file(s),
  mention: mention(s),
  cite: citeTopic(s),
  [UI]: <div />,
}));
