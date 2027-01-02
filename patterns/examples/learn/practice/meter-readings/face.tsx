/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The front of a meter with its drums. Above each drum is the digit of the last
 * time. The drums are gray as long as they show the same as the last time, and
 * white from the first digit that differs.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
import type { Kind } from "./meter.ts";
import { caseStyle, COLUMN, DRUMS, drumStyle, SURPLUS } from "./styles.ts";

interface FaceInput {
  kind: Kind;
  unit: string;

  /** How many of the digits are black. The others are red. */
  whole: number;
  digits: string;

  /** Digits that do not fit on the meter. */
  surplus: string;
  lastDigits: string;
  lastDay: string;
}

export const Face = pattern((p: PatternState<FaceInput>) => ({
  [UI]: (
    <div style={caseStyle(p.kind)}>
      {p.kind === "Gas" && (
        <div style="height:1.25rem;margin-top:-1rem">
          <svg viewBox="0 0 160 20" width="160" height="20" aria-hidden="true">
            <path d="M20 0h22v14h-22zM118 0h22v14h-22z" fill="#8b918c" />
            <path d="M14 14h34v6h-34zM112 14h34v6h-34z" fill="#6d736e" />
          </svg>
        </div>
      )}
      <strong>{p.kind}, {p.unit}</strong>
      <div
        role="img"
        aria-label={`The drums show ${p.digits.slice(0, p.whole)}${
          p.digits.length > p.whole ? ` point ${p.digits.slice(p.whole)}` : ""
        }`}
        style={DRUMS}
      >
        {p.surplus !== "" && <span style={SURPLUS}>{p.surplus.slice(-2)}</span>}
        {[0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map((place) =>
          place < p.digits.length && (
            <span style={COLUMN}>
              <span style="font-size:0.875rem">
                {p.lastDigits.charAt(place)}
              </span>
              <span
                style={drumStyle(
                  place >= p.whole,
                  p.digits.slice(0, place + 1) !==
                    p.lastDigits.slice(0, place + 1),
                )}
              >
                {p.digits.charAt(place)}
              </span>
            </span>
          )
        )}
      </div>
      <span style="font-size:0.875rem">{p.lastDay}</span>
      {p.kind === "Electricity" && (
        <svg viewBox="0 0 160 14" width="160" height="14" aria-hidden="true">
          <ellipse cx="80" cy="7" rx="78" ry="5" fill="#c3c8cc" />
          <path d="M104 5.5h16l2 5h-18z" fill="#c22a22" />
        </svg>
      )}
      {p.kind === "Water" && (
        <svg viewBox="0 0 120 40" width="120" height="40" aria-hidden="true">
          <g fill="none" stroke="#7d8d98">
            <circle cx="20" cy="20" r="17" />
            <circle cx="60" cy="20" r="17" />
            <circle cx="100" cy="20" r="17" />
          </g>
          <g fill="#c22a22">
            <path d="M18 24L20 6l2 18z" transform="rotate(40 20 20)" />
            <path d="M58 24L60 6l2 18z" transform="rotate(150 60 20)" />
            <path d="M98 24L100 6l2 18z" transform="rotate(260 100 20)" />
          </g>
        </svg>
      )}
    </div>
  ),
}));
