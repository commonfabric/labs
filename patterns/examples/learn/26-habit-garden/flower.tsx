/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A drawing of one flower. It is a pattern with four inputs, no state and no
 * controls, so any page can use it as an element.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

export type Kind = "sunflower" | "tulip" | "cosmos";

/** How often a habit has to be kept until its plant blooms. */
export const BLOOM = 14;

/** How often until a bud shows. */
const BUD = 7;

export type Stage = "seed" | "sprout" | "leaf" | "bud" | "bloom";

export function stageOf(times: number): Stage {
  if (times >= BLOOM) return "bloom";
  if (times >= BUD) return "bud";
  if (times >= 3) return "leaf";
  return times > 0 ? "sprout" : "seed";
}

function petalColor(kind: Kind): string {
  switch (kind) {
    case "sunflower":
      return "#f0ad1f";
    case "tulip":
      return "#d8456b";
    case "cosmos":
      return "#b07cd6";
  }
}

/** Where a leaf sits. The first leaves open first, left and right in turn. */
function leafAt(index: number, times: number, top: number): string {
  const y = 160 - (160 - top) * (0.1 + 0.14 * index);
  const side = index % 2 === 0 ? -1 : 1;
  const size = Math.max(0, Math.min(1, (times - index * 2 + 2) / 4));
  return `translate(60 ${y}) scale(${side * size} ${size}) rotate(-28)`;
}

interface FlowerInput {
  kind: Kind;
  /** How often the habit was kept. */
  times: number;
  thirsty: boolean;

  /** In pixels. */
  width: number;
}

export const Flower = pattern((p: PatternState<FlowerInput>) => {
  const stage = stageOf(p.times);
  const top = 148 - 95 * Math.min(1, p.times / BLOOM);
  const green = p.thirsty ? "#a39a4e" : "#4c9a46";
  const color = petalColor(p.kind);
  // A flower goes on opening after it has begun to bloom.
  const open = 1 + 0.25 * Math.min(1, (p.times - BLOOM) / BLOOM);
  const leaves = [1, 2, 3, 4, 5];
  const petals = [0, 30, 60, 90, 120, 150, 180, 210, 240, 270, 300, 330];
  return {
    [UI]: (
      <svg
        viewBox="0 0 120 160"
        width={p.width}
        height={p.width * 4 / 3}
        aria-hidden="true"
      >
        <g transform={`rotate(${p.thirsty ? 14 : 0} 60 160)`}>
          {stage === "seed" && (
            <ellipse cx="60" cy="157" rx="7" ry="5" fill="#8a5a33" />
          )}
          {stage !== "seed" && (
            <path
              d={`M60 160 Q 66 ${(160 + top) / 2} 60 ${top}`}
              fill="none"
              stroke={green}
              stroke-width="5"
              stroke-linecap="round"
            />
          )}
          {leaves.map((index) => (
            <g transform={leafAt(index, p.times, top)}>
              <ellipse cx="17" cy="0" rx="17" ry="7" fill={green} />
            </g>
          ))}
          {stage === "bud" && (
            <g transform={`translate(60 ${top})`}>
              <ellipse cx="0" cy="-8" rx="8" ry="13" fill={color} />
              <path d="M-10 -8 Q 0 14 10 -8 L 0 0 Z" fill={green} />
            </g>
          )}
          {stage === "bloom" && (
            <g transform={`translate(60 ${top}) scale(${open})`}>
              {p.kind === "tulip"
                ? (
                  <g>
                    <path
                      d="M-17 -24 Q -22 8 0 8 Q 22 8 17 -24 L 8 -12 L 0 -28 L -8 -12 Z"
                      fill={color}
                    />
                  </g>
                )
                : (
                  <g>
                    {petals.map((angle) => (
                      <g transform={`rotate(${angle})`}>
                        <ellipse cx="0" cy="-16" rx="6" ry="11" fill={color} />
                      </g>
                    ))}
                    <circle
                      cx="0"
                      cy="0"
                      r={p.kind === "sunflower" ? 11 : 7}
                      fill={p.kind === "sunflower" ? "#6b4226" : "#f4cf4e"}
                    />
                  </g>
                )}
            </g>
          )}
        </g>
      </svg>
    ),
  };
});
