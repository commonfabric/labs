/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Small ink drawings for the questions, chosen from the words in them. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

export type Drawing =
  | "accordion"
  | "letter"
  | "needle"
  | "bee"
  | "van"
  | "key"
  | "mountain"
  | "hands";

/** Whether a clue is the start of one of the words. */
function about(clues: readonly string[], words: string): boolean {
  return clues.some((clue) => words.includes(` ${clue}`));
}

/** The drawing for a question with these clues. */
export function drawingFor(clues: readonly string[]): Drawing {
  if (about(clues, " van truck trailer car lift carry sofa")) return "van";
  if (about(clues, " mountain snow arctic north hike climb island boat")) {
    return "mountain";
  }
  if (
    about(clues, " accordion music piano guitar violin band song choir drum")
  ) {
    return "accordion";
  }
  if (about(clues, " letter handwriting translate language grammar book")) {
    return "letter";
  }
  if (about(clues, " sew dress alter needle thread tailor knit cloth suit")) {
    return "needle";
  }
  if (about(clues, " bee hive honey swarm garden plant mushroom")) return "bee";
  if (about(clues, " key room flat rent apartment house")) return "key";
  return "hands";
}

/** Draws in the color of the text around it, as large as its place. */
export const Sketch = pattern((s: PatternState<{ drawing: Drawing }>) => ({
  [UI]: (
    <div>
      {s.drawing === "accordion" && (
        <svg
          viewBox="0 0 120 120"
          width="100%"
          height="100%"
          fill="none"
          stroke="currentColor"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M10 34 L32 24 L32 100 L10 90 Z" />
          <path d="M110 34 L88 24 L88 100 L110 90 Z" />
          <path d="M32 24 L42 36 L51 26 L60 38 L69 26 L78 36 L88 24" />
          <path d="M32 100 L42 88 L51 98 L60 86 L69 98 L78 88 L88 100" />
          <path d="M42 36 V88 M51 26 V98 M60 38 V86 M69 26 V98 M78 36 V88" />
          <path d="M18 46 V78 M100 46 H104 M100 57 H104 M100 68 H104 M100 79 H104" />
          <path d="M20 12 q4 -8 10 -2 M92 10 q6 -6 10 2" />
        </svg>
      )}
      {s.drawing === "letter" && (
        <svg
          viewBox="0 0 120 120"
          width="100%"
          height="100%"
          fill="none"
          stroke="currentColor"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M12 40 L60 12 L108 40 V104 H12 Z" />
          <path d="M12 40 L60 74 L108 40" />
          <path d="M26 48 V26 H94 V48" />
          <path d="M38 38 q5 -8 9 0 t9 0 t9 0 t9 0 M42 50 q5 -7 9 0 t9 0 t9 0" />
        </svg>
      )}
      {s.drawing === "needle" && (
        <svg
          viewBox="0 0 120 120"
          width="100%"
          height="100%"
          fill="none"
          stroke="currentColor"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M22 100 L92 24" />
          <path d="M86 18 q10 -8 14 2 q2 6 -8 12" />
          <path d="M94 20 q26 14 6 36 q-26 24 -4 40 q12 8 16 -6" />
          <path d="M12 60 L26 50 M18 74 L36 60 M10 44 L20 38" />
        </svg>
      )}
      {s.drawing === "bee" && (
        <svg
          viewBox="0 0 120 120"
          width="100%"
          height="100%"
          fill="none"
          stroke="currentColor"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M34 74 q0 -22 30 -22 q30 0 34 22 q-4 22 -34 22 q-30 0 -30 -22 Z" />
          <path d="M54 53 V95 M70 53 V95 M84 58 V90" />
          <path d="M60 52 q-22 -36 -34 -20 q-6 14 34 20 Z" />
          <path d="M68 52 q10 -40 28 -28 q10 14 -28 28 Z" />
          <path d="M36 66 q-14 -4 -16 -14 M34 74 q-14 2 -20 -4" />
          <circle cx="44" cy="70" r="2" />
          <path d="M8 108 q12 -12 24 -2 t26 2" />
        </svg>
      )}
      {s.drawing === "van" && (
        <svg
          viewBox="0 0 120 120"
          width="100%"
          height="100%"
          fill="none"
          stroke="currentColor"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M8 88 V34 H72 V88 M72 50 H94 L112 70 V88 H102 M80 88 H44 M22 88 H8" />
          <circle cx="33" cy="90" r="11" />
          <circle cx="91" cy="90" r="11" />
          <path d="M80 58 H91 L101 70 H80 Z" />
          <path d="M22 34 V20 H50 V34 M50 26 H62 V34" />
        </svg>
      )}
      {s.drawing === "key" && (
        <svg
          viewBox="0 0 120 120"
          width="100%"
          height="100%"
          fill="none"
          stroke="currentColor"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <circle cx="36" cy="44" r="24" />
          <circle cx="29" cy="37" r="6" />
          <path d="M54 60 L104 106 M88 92 L98 80 M76 80 L85 70" />
        </svg>
      )}
      {s.drawing === "mountain" && (
        <svg
          viewBox="0 0 120 120"
          width="100%"
          height="100%"
          fill="none"
          stroke="currentColor"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M6 100 L46 34 L66 66 L78 48 L114 100 Z" />
          <path d="M32 58 L42 64 L48 54 L58 62 M70 60 L78 66 L86 60" />
          <circle cx="92" cy="24" r="9" />
          <path d="M46 34 V16 L58 21 L46 26" />
        </svg>
      )}
      {s.drawing === "hands" && (
        <svg
          viewBox="0 0 120 120"
          width="100%"
          height="100%"
          fill="none"
          stroke="currentColor"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <circle cx="34" cy="30" r="14" />
          <circle cx="86" cy="30" r="14" />
          <path d="M10 104 V78 q2 -22 24 -22 q14 0 20 12 L60 80 L66 68 q6 -12 20 -12 q22 0 24 22 V104" />
          <path d="M50 92 q10 10 20 0" />
        </svg>
      )}
    </div>
  ),
}));

/** The same on a small card. A page can hold each component in one place. */
export const SmallSketch = pattern((
  s: PatternState<{ drawing: Drawing }>,
) => ({
  [UI]: (
    <span style="display:block;width:44px;height:44px">
      <Sketch drawing={s.drawing} />
    </span>
  ),
}));
