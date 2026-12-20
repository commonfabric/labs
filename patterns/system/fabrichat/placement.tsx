// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Room links supplied by a personal directory, observed with the viewer's authority. */
import {
  isRefused,
  isUnavailable,
  type Members,
  myRole,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";
import type { LiveRoom } from "./adapter.tsx";

/** Refusal, deletion and a missing link share the same placement. */
export const Placements = pattern((
  s: PatternState<{ rooms: Members<LiveRoom> }>,
) => ({
  titles: s.rooms.map((room) =>
    isRefused(myRole(room)) || isUnavailable(room.title)
      ? "Chat unavailable."
      : room.title
  ),
  [UI]: (
    <section>
      {s.rooms.map((room) =>
        isRefused(myRole(room)) || isUnavailable(room.title)
          ? <p>Chat unavailable.</p>
          : (
            <details>
              <summary>{room.title} · {myRole(room)}</summary>
              {room}
            </details>
          )
      )}
    </section>
  ),
}));
