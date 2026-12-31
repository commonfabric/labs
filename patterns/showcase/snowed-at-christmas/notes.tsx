/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A memory as text, and what the station says about it. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { agrees } from "./judge.ts";
import type { Kind, Memory } from "./schemas.ts";
import { AVATAR, MUTED, QUOTE, verdict } from "./styles.ts";

/** What people wrote about one question, and what the viewer may know. */
interface MemoriesInput {
  memories: Memory[];
  /** The question, and the winter and week if it is about one week. */
  kind: Kind;
  start: number;
  week: number;
  /** Whether the viewer may see what the station measured. */
  seen: boolean;
  /** The reading of that week, or zeros while it is hidden. */
  temperature: number;
  depth: number;
  /** The answer that fits the other questions, or -1 while it is hidden. */
  fitting: number;
}

/** The memories below the question that the form asks. */
export const Memories = pattern((s: PatternState<MemoriesInput>) => ({
  [UI]: (
    <div>
      {s.memories.filter((memory) =>
        memory.kind === s.kind &&
        (s.kind !== "week" ||
          (memory.start === s.start && memory.week === s.week))
      ).map((memory) => {
        const good = s.kind === "week"
          ? agrees(memory, s.temperature, s.depth)
          : memory.guess === s.fitting;
        return (
          <article style="margin:14px 0 0;padding:14px 0 0;border-top:1px solid #dbe4ec">
            <p style={QUOTE}>“{memory.text}”</p>
            <p style={MUTED}>
              <cf-avatar name={memory.name} alt="" size="xs" style={AVATAR} />
              {" "}
              {memory.source}
            </p>
            {s.seen && (
              <p style={verdict(good)}>
                {good ? "✓ Confirmed" : "✗ The station disagrees"}
              </p>
            )}
          </article>
        );
      })}
    </div>
  ),
}));

/** A memory on the board, with the reading when the viewer may see it. */
export const Note = pattern((
  s: PatternState<
    {
      name: string;
      text: string;
      source: string;
      good: boolean;
      reading: string;
    }
  >,
) => ({
  [UI]: (
    <div style="flex:1 1 auto">
      <p style={QUOTE}>“{s.text}”</p>
      <p style={MUTED}>
        <cf-avatar name={s.name} alt="" size="xs" style={AVATAR} /> {s.source}
      </p>
      {s.reading !== "" && (
        <p style={verdict(s.good)}>
          {s.good ? "✓ Confirmed" : "✗ The station disagrees"}: {s.reading}
        </p>
      )}
    </div>
  ),
}));

/** The one or two people who say that the station was wrong. */
export const Doubters = pattern((
  s: PatternState<{ names: string; several: boolean }>,
) => ({
  [UI]: (
    <p style={MUTED}>
      {s.names} {s.several ? "say" : "says"}{" "}
      that the station was wrong. With three people the reading no longer
      counts.
    </p>
  ),
}));
