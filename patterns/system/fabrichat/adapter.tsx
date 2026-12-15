// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Minimal interfaces used when mounting existing rooms and configured editors. */
import {
  type InstanceRef,
  isRefused,
  isUnavailable,
  myRole,
  pattern,
  type PatternRef,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** A host supplies the label. The configured editor owns its draft binding. */
export type EditorSlot = PatternRef<{ label: string }, { title: string }>;

/** A link reveals only the title and the viewer's own role. */
export interface LiveRoom {
  title: string;
}

/** A refused or missing target has no distinguishable display state. */
export const RoomAdapter = pattern(
  (s: PatternState<{ room: InstanceRef<LiveRoom> }>) => {
    return {
      [UI]: !isRefused(myRole(s.room)) && !isUnavailable(s.room.title)
        ? (
          <section>
            <h2>{s.room.title}</h2>
            {s.room}
          </section>
        )
        : <p>Chat unavailable.</p>,
    };
  },
);
