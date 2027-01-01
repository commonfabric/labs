/** @jsxImportSource @commonfabric/pattern-language */
/** Pots, and the ends of the shoots in the family drawing, as fixed pictures. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** A clay pot. */
// deno-lint-ignore ban-types -- a picture has no fields
export const ClayPot = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 320 420" width="100%">
      <g stroke-linecap="round" stroke-linejoin="round">
        <path
          d="M100 316H220L206 404Q205 410 198 410H122Q115 410 114 404Z"
          fill="#c26a43"
        />
        <path d="M186 316H220L206 404Q205 410 198 410H180Z" fill="#a85535" />
        <path d="M92 296H228V322H92Z" fill="#d07c53" />
        <path d="M196 296H228V322H190Z" fill="#b8633f" />
        <path
          d="M100 298Q160 288 220 298"
          fill="none"
          stroke="#4a3426"
          stroke-width="7"
        />
      </g>
    </svg>
  ),
}));

/** A jam jar with water and roots. */
// deno-lint-ignore ban-types -- a picture has no fields
export const Jar = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 320 420" width="100%">
      <g stroke-linecap="round" stroke-linejoin="round">
        <path
          d="M104 300V392Q104 410 122 410H198Q216 410 216 392V300Z"
          fill="#e4f0ee"
          stroke="#a9c4c0"
          stroke-width="3"
        />
        <path
          d="M107 336H213V392Q213 407 198 407H122Q107 407 107 392Z"
          fill="#bfdcd9"
        />
        <path
          d="M158 316Q150 352 140 384M160 320Q162 356 168 392M160 330Q176 356 190 376M158 344Q144 360 122 374M163 350Q170 372 182 394"
          fill="none"
          stroke="#f3efe2"
          stroke-width="3"
        />
        <path
          d="M98 292H222V306H98Z"
          fill="#d3e4e1"
          stroke="#a9c4c0"
          stroke-width="3"
        />
        <path d="M118 322V384" fill="none" stroke="#ffffff" stroke-width="5" />
      </g>
    </svg>
  ),
}));

/** An enamel mug. */
// deno-lint-ignore ban-types -- a picture has no fields
export const Mug = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 320 420" width="100%">
      <g stroke-linecap="round" stroke-linejoin="round">
        <path
          d="M214 326Q252 322 250 352Q248 384 210 382"
          fill="none"
          stroke="#c9d5d8"
          stroke-width="13"
        />
        <path
          d="M104 302H216V394Q216 410 200 410H120Q104 410 104 394Z"
          fill="#f4f7f7"
        />
        <path
          d="M190 302H216V394Q216 410 200 410H184Q192 380 190 302Z"
          fill="#dce4e6"
        />
        <path d="M102 302H218" fill="none" stroke="#2d5c8f" stroke-width="7" />
        <path
          d="M124 338H172M124 350H172M124 362H158"
          fill="none"
          stroke="#2d5c8f"
          stroke-width="3"
        />
        <path
          d="M108 306Q160 298 212 306"
          fill="none"
          stroke="#4a3426"
          stroke-width="5"
        />
      </g>
    </svg>
  ),
}));

/** A tea tin. */
// deno-lint-ignore ban-types -- a picture has no fields
export const Tin = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 320 420" width="100%">
      <g stroke-linecap="round" stroke-linejoin="round">
        <path d="M100 300H220V410H100Z" fill="#e6b73a" />
        <path d="M194 300H220V410H194Z" fill="#cd9d28" />
        <path d="M100 322H220V388H100Z" fill="#9c2738" />
        <path d="M194 322H220V388H194Z" fill="#7f1d2d" />
        <path d="M126 372Q160 326 194 372Z" fill="#f8e4b0" />
        <path d="M148 352a12 12 0 1 1 24 0" fill="#e6b73a" />
        <path
          d="M97 300H223M97 410H223"
          fill="none"
          stroke="#f3d27a"
          stroke-width="5"
        />
        <path
          d="M106 304Q160 296 214 304"
          fill="none"
          stroke="#4a3426"
          stroke-width="5"
        />
      </g>
    </svg>
  ),
}));

/** A blue glazed pot. */
// deno-lint-ignore ban-types -- a picture has no fields
export const BluePot = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 320 420" width="100%">
      <g stroke-linecap="round" stroke-linejoin="round">
        <path
          d="M112 300H208Q236 356 200 410H120Q84 356 112 300Z"
          fill="#2d5c8f"
        />
        <path
          d="M186 300H208Q236 356 200 410H176Q212 360 186 300Z"
          fill="#23486f"
        />
        <path d="M106 294H214V308H106Z" fill="#3a6ea5" />
        <path
          d="M104 344Q116 334 128 344T152 344T176 344T200 344T218 344M102 360Q114 350 126 360T150 360T174 360T198 360T220 360"
          fill="none"
          stroke="#bfd6ea"
          stroke-width="3"
        />
        <path
          d="M114 298Q160 290 206 298"
          fill="none"
          stroke="#4a3426"
          stroke-width="5"
        />
      </g>
    </svg>
  ),
}));

/** A shoot about which nothing is shown. */
// deno-lint-ignore ban-types -- a picture has no fields
export const BareTip = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 64 72" width="100%">
      <g stroke-linecap="round" stroke-linejoin="round">
        <path
          d="M32 72V44M32 52L22 40M32 48L42 36"
          fill="none"
          stroke="#7f9a8c"
          stroke-width="3"
        />
      </g>
    </svg>
  ),
}));

/** The end of a dead plant. */
// deno-lint-ignore ban-types -- a picture has no fields
export const DryTip = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 64 72" width="100%">
      <g stroke-linecap="round" stroke-linejoin="round">
        <path
          d="M32 72V40Q32 28 42 24"
          fill="none"
          stroke="#a98a62"
          stroke-width="3"
        />
        <path
          d="M 42.0 24.0 C 32.3 19.9 30.1 38.4 47.7 53.5 C 54.7 41.0 65.6 23.7 54.4 13.2 C 47.5 11.1 43.2 19.6 42.0 24.0 Z"
          fill="#a98a62"
          stroke="#7d6242"
          stroke-width="1"
        />
        <path
          d="M 42.0 24.0 C 41.9 31.6 43.9 41.9 47.4 51.4M 42.2 25.2 Q 47.9 22.6 53.4 18.8 M 42.3 28.2 Q 48.6 27.9 55.6 25.7 M 42.8 34.2 Q 48.0 36.5 52.2 36.5 M 42.2 27.6 Q 39.3 30.4 35.4 32.8 M 42.9 34.8 Q 40.9 38.1 39.2 41.0"
          fill="none"
          stroke="#7d6242"
          stroke-width="0.9"
        />
        <path
          d="M 32.0 46.0 C 40.3 47.0 34.5 60.7 16.3 64.2 C 16.4 52.7 15.8 36.4 27.7 33.5 C 33.4 34.9 32.9 42.5 32.0 46.0 Z"
          fill="#a98a62"
          stroke="#7d6242"
          stroke-width="1"
        />
        <path
          d="M 32.0 46.0 C 29.1 51.3 23.5 57.6 17.3 62.8M 31.4 46.8 Q 28.5 42.7 26.2 37.8 M 30.1 48.8 Q 25.9 46.1 21.9 41.8 M 27.4 52.7 Q 22.9 52.3 19.9 50.6 M 30.4 48.4 Q 31.3 51.6 33.1 54.8 M 27.1 53.1 Q 27.1 56.2 27.1 58.9"
          fill="none"
          stroke="#7d6242"
          stroke-width="0.9"
        />
      </g>
    </svg>
  ),
}));

/** The end of a young plant. */
// deno-lint-ignore ban-types -- a picture has no fields
export const YoungTip = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 64 72" width="100%">
      <g stroke-linecap="round" stroke-linejoin="round">
        <path d="M32 72V30" fill="none" stroke="#9cc07f" stroke-width="3.4" />
        <path
          d="M 32.0 44.0 C 33.0 53.7 15.9 50.7 7.2 30.9 C 20.3 28.0 38.7 23.0 45.1 35.9 C 45.0 42.6 36.3 44.1 32.0 44.0 Z"
          fill="#4f9a78"
          stroke="#7c2140"
          stroke-width="1"
        />
        <path
          d="M 32.0 44.0 C 25.2 42.1 16.5 37.4 9.0 31.7M 31.0 43.5 Q 34.9 39.2 39.8 35.3 M 28.3 42.6 Q 30.3 37.0 34.2 31.4 M 23.1 40.5 Q 22.5 35.2 23.6 31.5 M 28.8 42.8 Q 25.5 44.7 22.3 47.5 M 22.6 40.2 Q 19.1 41.1 16.0 41.8"
          fill="none"
          stroke="#5d9478"
          stroke-width="0.9"
        />
        <path
          d="M25.0 46.6h.01M22.3 42.2h.01M37.8 32.5h.01M32.1 37.7h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="2.8"
        />
        <path
          d="M24.3 32.9h.01M14.9 31.0h.01M24.5 39.6h.01M22.1 38.1h.01M19.3 32.0h.01M40.3 39.7h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="1.68"
        />
        <path
          d="M 32.0 36.0 C 22.1 32.6 32.8 17.3 55.9 17.9 C 52.8 31.9 49.3 52.0 34.0 52.4 C 27.4 49.2 29.9 40.1 32.0 36.0 Z"
          fill="#3d8568"
          stroke="#7c2140"
          stroke-width="1"
        />
        <path
          d="M 32.0 36.0 C 37.0 30.3 45.4 24.0 54.3 19.2M 32.9 35.2 Q 35.4 41.0 37.0 47.5 M 35.0 33.1 Q 39.5 37.5 43.2 43.8 M 39.4 29.0 Q 44.8 30.7 48.0 33.6 M 34.6 33.5 Q 34.3 29.4 33.0 25.0 M 39.9 28.6 Q 40.6 24.8 41.4 21.5"
          fill="none"
          stroke="#5d9478"
          stroke-width="0.9"
        />
        <path
          d="M47.8 34.6h.01M35.9 28.3h.01M43.1 33.0h.01M42.0 45.2h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="3"
        />
        <path
          d="M31.9 29.0h.01M37.5 38.7h.01M33.6 32.3h.01M48.6 25.4h.01M35.9 36.1h.01M33.3 48.3h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="1.8"
        />
      </g>
    </svg>
  ),
}));

/** The end of an older plant. */
// deno-lint-ignore ban-types -- a picture has no fields
export const FullTip = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 64 72" width="100%">
      <g stroke-linecap="round" stroke-linejoin="round">
        <path d="M32 72V30" fill="none" stroke="#9cc07f" stroke-width="3.4" />
        <path
          d="M 32.0 50.0 C 37.1 40.8 18.9 36.6 2.1 52.5 C 13.8 60.8 29.8 73.5 41.5 63.5 C 44.2 56.8 36.3 51.7 32.0 50.0 Z"
          fill="#2f7a60"
          stroke="#7c2140"
          stroke-width="1"
        />
        <path
          d="M 32.0 50.0 C 24.5 49.1 14.0 50.0 4.2 52.5M 30.8 50.0 Q 32.8 56.0 36.0 61.9 M 27.8 49.8 Q 27.4 56.2 28.9 63.3 M 21.8 49.8 Q 19.0 54.7 18.5 58.9 M 28.4 49.8 Q 25.9 46.6 23.9 42.5 M 21.2 49.8 Q 18.1 47.5 15.3 45.5"
          fill="none"
          stroke="#5d9478"
          stroke-width="0.9"
        />
        <path
          d="M23.4 47.3h.01M24.3 59.8h.01M30.9 60.7h.01M15.5 51.4h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="3"
        />
        <path
          d="M33.3 54.3h.01M12.8 47.8h.01M36.8 60.4h.01M18.5 48.2h.01M28.1 64.0h.01M9.6 54.2h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="1.8"
        />
        <path
          d="M 32.0 44.0 C 26.9 34.0 46.4 30.3 63.8 47.8 C 51.0 56.2 33.5 69.1 21.4 58.0 C 18.7 50.8 27.4 45.6 32.0 44.0 Z"
          fill="#3d8568"
          stroke="#7c2140"
          stroke-width="1"
        />
        <path
          d="M 32.0 44.0 C 40.1 43.3 51.2 44.7 61.6 47.7M 33.3 44.1 Q 30.9 50.3 27.3 56.5 M 36.5 44.0 Q 36.7 50.7 34.8 58.3 M 42.9 44.1 Q 45.7 49.5 46.1 54.0 M 35.9 43.9 Q 38.7 40.6 40.9 36.3 M 43.5 44.2 Q 46.9 41.8 49.9 39.8"
          fill="none"
          stroke="#5d9478"
          stroke-width="0.9"
        />
        <path
          d="M42.9 44.3h.01M38.1 56.4h.01M54.3 43.1h.01M30.0 49.3h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="3.2"
        />
        <path
          d="M47.8 46.4h.01M34.7 49.7h.01M41.5 58.0h.01M49.8 42.7h.01M24.9 51.2h.01M50.5 50.5h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="1.92"
        />
        <path
          d="M 32.0 32.0 C 30.0 42.3 13.4 33.8 10.7 10.8 C 25.0 12.0 45.4 12.6 47.9 27.8 C 45.7 34.7 36.3 33.5 32.0 32.0 Z"
          fill="#4f9a78"
          stroke="#7c2140"
          stroke-width="1"
        />
        <path
          d="M 32.0 32.0 C 25.6 27.9 18.2 20.4 12.3 12.2M 31.1 31.2 Q 36.5 27.9 42.7 25.5 M 28.7 29.4 Q 32.4 24.3 38.2 19.8 M 24.0 25.6 Q 25.0 20.0 27.4 16.5 M 29.1 29.8 Q 25.1 30.7 21.0 32.6 M 23.6 25.2 Q 19.7 25.0 16.3 24.7"
          fill="none"
          stroke="#5d9478"
          stroke-width="0.9"
        />
        <path
          d="M41.8 21.1h.01M39.9 28.2h.01M23.2 21.4h.01M28.4 24.9h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="3"
        />
        <path
          d="M40.4 24.4h.01M36.4 18.3h.01M33.0 23.4h.01M29.9 21.0h.01M18.9 13.4h.01M29.2 17.7h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="1.8"
        />
        <path
          d="M 32.0 28.0 C 21.7 26.0 30.2 9.4 53.2 6.7 C 52.0 21.0 51.4 41.4 36.2 43.9 C 29.3 41.7 30.5 32.3 32.0 28.0 Z"
          fill="#4f9a78"
          stroke="#7c2140"
          stroke-width="1"
        />
        <path
          d="M 32.0 28.0 C 36.1 21.6 43.6 14.2 51.8 8.3M 32.8 27.1 Q 36.1 32.5 38.5 38.7 M 34.6 24.7 Q 39.7 28.4 44.2 34.2 M 38.4 20.0 Q 44.0 21.0 47.5 23.4 M 34.2 25.1 Q 33.3 21.1 31.4 17.0 M 38.8 19.6 Q 39.0 15.7 39.3 12.3"
          fill="none"
          stroke="#5d9478"
          stroke-width="0.9"
        />
        <path
          d="M37.1 22.1h.01M39.1 38.4h.01M43.6 24.0h.01M43.8 17.5h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="3"
        />
        <path
          d="M47.4 25.7h.01M42.3 30.3h.01M48.3 22.9h.01M41.2 33.9h.01M37.4 26.2h.01M35.9 15.8h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="1.8"
        />
      </g>
    </svg>
  ),
}));

/** The end of a plant in flower. */
// deno-lint-ignore ban-types -- a picture has no fields
export const BloomTip = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 64 72" width="100%">
      <g stroke-linecap="round" stroke-linejoin="round">
        <path d="M32 72V30" fill="none" stroke="#9cc07f" stroke-width="3.4" />
        <path
          d="M 32.0 50.0 C 37.1 40.8 18.9 36.6 2.1 52.5 C 13.8 60.8 29.8 73.5 41.5 63.5 C 44.2 56.8 36.3 51.7 32.0 50.0 Z"
          fill="#2f7a60"
          stroke="#7c2140"
          stroke-width="1"
        />
        <path
          d="M 32.0 50.0 C 24.5 49.1 14.0 50.0 4.2 52.5M 30.8 50.0 Q 32.8 56.0 36.0 61.9 M 27.8 49.8 Q 27.4 56.2 28.9 63.3 M 21.8 49.8 Q 19.0 54.7 18.5 58.9 M 28.4 49.8 Q 25.9 46.6 23.9 42.5 M 21.2 49.8 Q 18.1 47.5 15.3 45.5"
          fill="none"
          stroke="#5d9478"
          stroke-width="0.9"
        />
        <path
          d="M23.4 47.3h.01M24.3 59.8h.01M30.9 60.7h.01M15.5 51.4h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="3"
        />
        <path
          d="M33.3 54.3h.01M12.8 47.8h.01M36.8 60.4h.01M18.5 48.2h.01M28.1 64.0h.01M9.6 54.2h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="1.8"
        />
        <path
          d="M 32.0 44.0 C 26.9 34.0 46.4 30.3 63.8 47.8 C 51.0 56.2 33.5 69.1 21.4 58.0 C 18.7 50.8 27.4 45.6 32.0 44.0 Z"
          fill="#3d8568"
          stroke="#7c2140"
          stroke-width="1"
        />
        <path
          d="M 32.0 44.0 C 40.1 43.3 51.2 44.7 61.6 47.7M 33.3 44.1 Q 30.9 50.3 27.3 56.5 M 36.5 44.0 Q 36.7 50.7 34.8 58.3 M 42.9 44.1 Q 45.7 49.5 46.1 54.0 M 35.9 43.9 Q 38.7 40.6 40.9 36.3 M 43.5 44.2 Q 46.9 41.8 49.9 39.8"
          fill="none"
          stroke="#5d9478"
          stroke-width="0.9"
        />
        <path
          d="M42.9 44.3h.01M38.1 56.4h.01M54.3 43.1h.01M30.0 49.3h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="3.2"
        />
        <path
          d="M47.8 46.4h.01M34.7 49.7h.01M41.5 58.0h.01M49.8 42.7h.01M24.9 51.2h.01M50.5 50.5h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="1.92"
        />
        <path
          d="M 32.0 32.0 C 30.0 42.3 13.4 33.8 10.7 10.8 C 25.0 12.0 45.4 12.6 47.9 27.8 C 45.7 34.7 36.3 33.5 32.0 32.0 Z"
          fill="#4f9a78"
          stroke="#7c2140"
          stroke-width="1"
        />
        <path
          d="M 32.0 32.0 C 25.6 27.9 18.2 20.4 12.3 12.2M 31.1 31.2 Q 36.5 27.9 42.7 25.5 M 28.7 29.4 Q 32.4 24.3 38.2 19.8 M 24.0 25.6 Q 25.0 20.0 27.4 16.5 M 29.1 29.8 Q 25.1 30.7 21.0 32.6 M 23.6 25.2 Q 19.7 25.0 16.3 24.7"
          fill="none"
          stroke="#5d9478"
          stroke-width="0.9"
        />
        <path
          d="M41.8 21.1h.01M39.9 28.2h.01M23.2 21.4h.01M28.4 24.9h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="3"
        />
        <path
          d="M40.4 24.4h.01M36.4 18.3h.01M33.0 23.4h.01M29.9 21.0h.01M18.9 13.4h.01M29.2 17.7h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="1.8"
        />
        <path
          d="M 32.0 28.0 C 21.7 26.0 30.2 9.4 53.2 6.7 C 52.0 21.0 51.4 41.4 36.2 43.9 C 29.3 41.7 30.5 32.3 32.0 28.0 Z"
          fill="#4f9a78"
          stroke="#7c2140"
          stroke-width="1"
        />
        <path
          d="M 32.0 28.0 C 36.1 21.6 43.6 14.2 51.8 8.3M 32.8 27.1 Q 36.1 32.5 38.5 38.7 M 34.6 24.7 Q 39.7 28.4 44.2 34.2 M 38.4 20.0 Q 44.0 21.0 47.5 23.4 M 34.2 25.1 Q 33.3 21.1 31.4 17.0 M 38.8 19.6 Q 39.0 15.7 39.3 12.3"
          fill="none"
          stroke="#5d9478"
          stroke-width="0.9"
        />
        <path
          d="M37.1 22.1h.01M39.1 38.4h.01M43.6 24.0h.01M43.8 17.5h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="3"
        />
        <path
          d="M47.4 25.7h.01M42.3 30.3h.01M48.3 22.9h.01M41.2 33.9h.01M37.4 26.2h.01M35.9 15.8h.01"
          fill="none"
          stroke="#dfe9e2"
          stroke-width="1.8"
        />
        <path
          d="M33 26Q42 31 42 42M33 26Q25 33 27 44M33 26Q31 38 34 49"
          fill="none"
          stroke="#e27d93"
          stroke-width="2.4"
        />
        <path
          d="M37.7 43.7Q38.1 39.0 42.4 41.8Q46.6 39.0 47.0 43.7Q46.1 48.4 42.4 47.0Q38.6 48.4 37.7 43.7ZM21.6 45.8Q22.0 41.1 26.2 43.9Q30.5 41.1 30.9 45.8Q30.0 50.4 26.2 49.0Q22.5 50.4 21.6 45.8ZM28.8 52.0Q29.4 46.8 34.0 49.9Q38.7 46.8 39.2 52.0Q38.2 57.2 34.0 55.6Q29.9 57.2 28.8 52.0ZM42.9 51.0Q43.2 47.3 46.5 49.5Q49.8 47.3 50.2 51.0Q49.4 54.6 46.5 53.5Q43.6 54.6 42.9 51.0ZM18.4 53.0Q18.8 49.9 21.6 51.8Q24.4 49.9 24.7 53.0Q24.1 56.2 21.6 55.2Q19.1 56.2 18.4 53.0Z"
          fill="#f6c3cc"
          stroke="#e27d93"
          stroke-width="1.2"
        />
        <path
          d="M42.4 43.7h.01M26.2 45.8h.01M34.0 52.0h.01M46.5 51.0h.01M21.6 53.0h.01"
          fill="none"
          stroke="#f0b84a"
          stroke-width="2.81"
        />
      </g>
    </svg>
  ),
}));
