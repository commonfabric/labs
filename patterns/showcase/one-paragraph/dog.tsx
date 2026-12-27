/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A dachshund on a red lead, on its way to the gate of the courtyard. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** `part` is how far the dog has come, from 0 to 100. */
export const Dog = pattern((s: PatternState<{ part: number }>) => ({
  [UI]: (
    <div
      role="presentation"
      style="position:relative;height:74px;border-bottom:2px solid #1b2333"
    >
      <div style="position:absolute;left:0;bottom:0;width:5px;height:50px;border-radius:3px 3px 0 0;background-color:#1b2333" />
      <div
        style={`position:absolute;left:4px;bottom:39px;width:calc((100% - 190px) * ${
          s.part / 100
        } + 70px);height:3px;background-color:#d23a2a;transition:width 900ms ease-out`}
      />
      <div
        style={`position:absolute;left:calc((100% - 190px) * ${
          s.part / 100
        });bottom:-1px;width:118px;height:62px;transition:left 900ms ease-out`}
      >
        <svg viewBox="0 0 118 62" width="118" height="62" fill="#1b2333">
          <path
            d="M14 30 C6 26 3 18 5 9"
            fill="none"
            stroke="#1b2333"
            stroke-width="4"
            stroke-linecap="round"
          />
          <path d="M12 34 C12 26 20 24 30 25 L66 26 C74 25 78 20 82 14 C86 8 94 7 99 11 L114 19 C117 21 116 26 112 26 L99 27 C95 34 92 42 84 45 L26 45 C16 45 12 41 12 34 Z" />
          <path d="M16 40 L15 60 L23 60 L24 57 L22 56 L26 43 Z" />
          <path d="M28 42 L32 60 L40 60 L40 57 L37 56 L38 42 Z" />
          <path d="M66 42 L64 60 L72 60 L73 57 L71 56 L76 42 Z" />
          <path d="M78 42 L82 60 L90 60 L90 57 L87 56 L88 40 Z" />
          <path
            d="M86 12 C79 15 77 26 81 32 C86 33 91 26 92 16 Z"
            fill="#4a5674"
          />
          <circle cx="98" cy="16" r="1.8" fill="#ffffff" />
          <path d="M71 21 L82 33" stroke="#d23a2a" stroke-width="4" />
        </svg>
      </div>
      <div style="position:absolute;right:0;bottom:0;width:46px;height:64px">
        {s.part < 100
          ? (
            <svg
              viewBox="0 0 46 64"
              width="46"
              height="64"
              fill="none"
              stroke="#1b2333"
              stroke-width="3"
            >
              <path d="M44 0 V64 M3 14 V64 M3 22 H44 M3 52 H44 M12 18 V58 M20 18 V58 M28 18 V58 M36 18 V58" />
            </svg>
          )
          : (
            <svg
              viewBox="0 0 46 64"
              width="46"
              height="64"
              fill="none"
              stroke="#1b2333"
              stroke-width="3"
            >
              <path d="M44 0 V64 M3 14 V64" />
            </svg>
          )}
      </div>
    </div>
  ),
}));
