/**
 * What everyone can see at the ovens: a thermometer on a string that says 210
 * where the display says 230, and the peel for the loaves.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** The thermometer and the peel for the loaves. */
// deno-lint-ignore ban-types -- The drawing takes no input.
export const OvenTools = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 2200 1000" width="100%" height="100%">
      <path
        d="M1002 330Q1026 410 1000 470Q976 540 986 612"
        fill="none"
        stroke="#fff6df"
        stroke-width="5"
        stroke-linecap="round"
      />
      <circle cx="986" cy="616" r="8" fill="#d9a441" />
      <circle cx="986" cy="672" r="54" fill="#d9a441" />
      <circle cx="986" cy="672" r="46" fill="#fffaf0" />
      <path
        d="M954 690A36 36 0 1 1 1018 690"
        fill="none"
        stroke="#2b2623"
        stroke-width="4"
      />
      <path
        d="M1009 646A36 36 0 0 1 1018 690"
        fill="none"
        stroke="#c4472f"
        stroke-width="8"
      />
      <path
        d="M986 674L996 640"
        stroke="#c4472f"
        stroke-width="6"
        stroke-linecap="round"
      />
      <circle cx="986" cy="674" r="6" fill="#2b2623" />
      <path
        d="M964 688H976V696H964V706H976M986 688V706M996 688H1008V706H996V688"
        fill="none"
        stroke="#2b2623"
        stroke-width="4"
        stroke-linecap="round"
        stroke-linejoin="round"
      />

      <path d="M711 470H721V880H711Z" fill="#c39a6b" />
      <path d="M694 306Q716 280 738 306V478H694Z" fill="#dcb985" />
      <path
        d="M694 306Q716 280 738 306V478H694Z M711 478V880M721 478V880"
        fill="none"
        stroke="#7a5230"
        stroke-width="4"
      />
      <path
        d="M706 316V466M724 330V452"
        stroke="#c39a6b"
        stroke-width="4"
        stroke-linecap="round"
      />
    </svg>
  ),
}));
