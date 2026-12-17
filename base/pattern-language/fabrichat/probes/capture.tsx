// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Checks a single boundary of the FabriChat composition contract. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Room {
  key: string;
}

interface Chat {
  rooms: Default<Room[], []>;
  current: string;
}

const select = handler<void, Chat>((_, s) => {
  const room = s.rooms.find((r) => r.key === s.current);
  if (room !== undefined) s.current = room.key;
});

/** A singleton field captured by a predicate can affect reference verification. */
export const Select = pattern((s: PatternState<Chat>) => ({
  select: select(s),
}));
