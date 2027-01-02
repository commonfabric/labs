/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The drawings of the trip page. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

export type Kind = "eat" | "see" | "do";

/** A town on a hill above the sea. The boat is out while an agent looks. */
export const Coast = pattern((s: PatternState<{ sailing: boolean }>) => ({
  [UI]: (
    <svg viewBox="0 0 640 180" width="100%" aria-hidden="true">
      <rect x="0" y="0" width="640" height="180" rx="12" fill="#f8d9a8" />
      <circle cx="505" cy="62" r="34" fill="#e8744a" />
      <path
        d="M0 128 Q90 58 190 74 Q290 88 380 142 H0 Z"
        fill="#8fa76b"
      />
      <path
        d="M0 140 H640 V168 Q640 180 628 180 H12 Q0 180 0 168 Z"
        fill="#3f8a9c"
      />
      <path
        d="M420 156 H500 M530 166 H590 M380 168 H430"
        stroke="#bfe0e4"
        strokeWidth="3"
        stroke-linecap="round"
      />
      <path
        d="M60 140 V98 H100 V140 Z M140 140 V88 H176 V140 Z M222 140 V102 H262 V140 Z"
        fill="#fff6e6"
      />
      <path
        d="M100 140 V110 H140 V140 Z M176 140 V100 H222 V140 Z M262 140 V114 H300 V140 Z"
        fill="#f3c6b0"
      />
      <path
        d="M54 100 L80 78 L106 100 Z M134 90 L158 68 L182 90 Z M216 104 L242 82 L268 104 Z"
        fill="#c4532d"
      />
      <g transform={s.sailing ? "translate(0 0)" : "translate(-110 8)"}>
        <path
          d="M440 140 L470 92 V140 Z M476 140 V84 L516 140 Z"
          fill="#fff6e6"
        />
        <path d="M430 142 H526 L514 154 H444 Z" fill="#7b3b22" />
      </g>
    </svg>
  ),
}));

/** A plate, an eye or a path, for the three kinds of ideas. */
export const KindIcon = pattern((s: PatternState<{ kind: Kind }>) => ({
  [UI]: (
    <svg
      viewBox="0 0 40 40"
      width="40"
      height="40"
      role="img"
      aria-label={s.kind === "eat"
        ? "To eat"
        : s.kind === "see"
        ? "To see"
        : "To do"}
    >
      <circle cx="20" cy="20" r="20" fill="#c4532d" />
      {s.kind === "eat" && (
        <path
          d="M14 9 V17 M11 9 V15 Q11 18 14 18 Q17 18 17 15 V9 M14 18 V31 M26 31 V9 Q21 12 22 21 H26"
          fill="none"
          stroke="#ffffff"
          strokeWidth="2.5"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      )}
      {s.kind === "see" && (
        <g fill="none" stroke="#ffffff" strokeWidth="2.5">
          <path d="M8 20 Q20 8 32 20 Q20 32 8 20 Z" stroke-linejoin="round" />
          <circle cx="20" cy="20" r="4" fill="#ffffff" />
        </g>
      )}
      {s.kind === "do" && (
        <path
          d="M12 30 Q12 23 20 22 Q28 21 28 14 M28 14 L23 16 M28 14 L31 18 M12 30 H13"
          fill="none"
          stroke="#ffffff"
          strokeWidth="2.5"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      )}
    </svg>
  ),
}));
