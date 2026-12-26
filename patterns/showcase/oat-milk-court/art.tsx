/** @jsxImportSource @commonfabric/pattern-language */
/** The pictures of the court. Every color and line in them is fixed. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** The judge. */
// deno-lint-ignore ban-types -- a picture has no fields
export const Judge = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div
      role="img"
      aria-label="The judge, an oat milk carton in a wig"
      style="width:100%;max-width:148px"
    >
      <svg viewBox="0 0 222 244" width="100%">
        <path d="M40 236 H176 L190 228 H60Z" fill="#c4d3d8" />
        <path
          d="M44 92 H140 V232 H44Z"
          fill="#fffaf0"
          stroke="#1d3557"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M140 92 L172 80 V218 L140 232Z"
          fill="#e9d8b4"
          stroke="#1d3557"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M44 92 L62 48 H146 L140 92Z"
          fill="#f3e8cf"
          stroke="#1d3557"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M140 92 L146 48 L172 80Z"
          fill="#d9c294"
          stroke="#1d3557"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M60 30 H148 V48 H60Z"
          fill="#fffaf0"
          stroke="#1d3557"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M70 39 H138"
          fill="none"
          stroke="#1d3557"
          stroke-width="1.6"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path d="M46 176 H138 V230 H46Z" fill="#2a6f97" />
        <path d="M140 176 L170 164 V217 L140 230Z" fill="#1f5474" />
        <path
          d="M64.9 190.0L73.6 190.0L77.1 194.4L77.1 210.1L73.6 214.5L64.9 214.5L61.4 210.1L61.4 194.4L64.9 190.0M84.1 214.5L92.0 190.0L99.9 214.5M87.3 205.8L96.7 205.8M106.9 190.0L122.6 190.0M114.8 190.0L114.8 214.5"
          fill="none"
          stroke="#fffaf0"
          stroke-width="5.2"
          stroke-linecap="butt"
          stroke-linejoin="round"
        />
        <path
          d="M78 158 L92 164 L106 158 L103 178 L92 172 L81 178Z"
          fill="#ffffff"
          stroke="#1d3557"
          stroke-width="3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M62 122 Q70 114 80 121"
          fill="none"
          stroke="#1d3557"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M104 121 Q114 114 122 122"
          fill="none"
          stroke="#1d3557"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <circle cx="72" cy="130" r="5" fill="#1d3557" />
        <circle cx="113" cy="130" r="5" fill="#1d3557" />
        <circle cx="74" cy="128" r="1.6" fill="#fffaf0" />
        <circle cx="115" cy="128" r="1.6" fill="#fffaf0" />
        <path
          d="M78 149 Q92 142 107 148"
          fill="none"
          stroke="#1d3557"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <circle cx="59" cy="143" r="6" fill="#f0b9a0" />
        <circle cx="126" cy="143" r="6" fill="#f0b9a0" />
        <path
          d="M45 76a13 13 0 1 0 26 0a13 13 0 1 0 -26 0M61 70a13 13 0 1 0 26 0a13 13 0 1 0 -26 0M79 68a13 13 0 1 0 26 0a13 13 0 1 0 -26 0M97 70a13 13 0 1 0 26 0a13 13 0 1 0 -26 0M114 76a13 13 0 1 0 26 0a13 13 0 1 0 -26 0"
          fill="#ffffff"
          stroke="#1d3557"
          stroke-width="3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M28 94a12 12 0 1 0 24 0a12 12 0 1 0 -24 0M134 94a12 12 0 1 0 24 0a12 12 0 1 0 -24 0M28 114a12 12 0 1 0 24 0a12 12 0 1 0 -24 0M134 114a12 12 0 1 0 24 0a12 12 0 1 0 -24 0M28 134a12 12 0 1 0 24 0a12 12 0 1 0 -24 0M134 134a12 12 0 1 0 24 0a12 12 0 1 0 -24 0M28 154a12 12 0 1 0 24 0a12 12 0 1 0 -24 0M134 154a12 12 0 1 0 24 0a12 12 0 1 0 -24 0"
          fill="#ffffff"
          stroke="#1d3557"
          stroke-width="3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M53 77A5 5 0 1 1 60 81M69 71A5 5 0 1 1 76 75M87 69A5 5 0 1 1 94 73M105 71A5 5 0 1 1 112 75M122 77A5 5 0 1 1 129 81M35 95A5 5 0 1 1 42 99M141 95A5 5 0 1 1 148 99M35 115A5 5 0 1 1 42 119M141 115A5 5 0 1 1 148 119M35 135A5 5 0 1 1 42 139M141 135A5 5 0 1 1 148 139M35 155A5 5 0 1 1 42 159M141 155A5 5 0 1 1 148 159"
          fill="none"
          stroke="#9fb3bd"
          stroke-width="2.4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M182 206 L196 128"
          fill="none"
          stroke="#8a5a2b"
          stroke-width="8"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M189 122 Q184 96 200 92 Q216 96 206 124 Q198 134 189 122Z"
          fill="#b9834a"
          stroke="#8a5a2b"
          stroke-width="3.5"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </div>
  ),
}));

/** A vote that is in. */
// deno-lint-ignore ban-types -- a picture has no fields
export const Envelope = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div
      role="img"
      aria-label="A sealed envelope"
      style="width:100%;max-width:120px"
    >
      <svg viewBox="0 0 120 80" width="100%">
        <path
          d="M4 8 H116 V76 H4Z"
          fill="#f1dfb8"
          stroke="#1d3557"
          stroke-width="3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M4 8 L60 48 L116 8"
          fill="#f8ebcd"
          stroke="#1d3557"
          stroke-width="3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M4 76 L46 40M116 76 L74 40"
          fill="none"
          stroke="#c9ad76"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <circle
          cx="60"
          cy="46"
          r="13"
          fill="#b8321f"
          stroke="#8d2415"
          stroke-width="2.5"
        />
        <path
          d="M54 41H66V52H54ZM54 41L57 36H63L66 41"
          fill="none"
          stroke="#f5c9bd"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </div>
  ),
}));

/** A vote that is missing. */
// deno-lint-ignore ban-types -- a picture has no fields
export const Waiting = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div
      role="img"
      aria-label="An empty place"
      style="width:100%;max-width:120px"
    >
      <svg viewBox="0 0 120 80" width="100%">
        <path
          d="M4 8h8M4 76h8M18 8h8M18 76h8M32 8h8M32 76h8M46 8h8M46 76h8M60 8h8M60 76h8M74 8h8M74 76h8M88 8h8M88 76h8M102 8h8M102 76h8M112 8h4M112 76h4M4 8v7M116 8v7M4 21v7M116 21v7M4 34v7M116 34v7M4 47v7M116 47v7M4 60v7M116 60v7M4 73v3M116 73v3M52 44H68M60 36V52"
          fill="none"
          stroke="#8ea6b0"
          stroke-width="2.4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </div>
  ),
}));

/** The lots before the seal is broken. */
// deno-lint-ignore ban-types -- a picture has no fields
export const Lots = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div
      role="img"
      aria-label="A sealed bag of lots"
      style="width:100%;max-width:160px"
    >
      <svg viewBox="0 0 160 126" width="100%">
        <path
          d="M30 40 Q22 96 40 120 H120 Q138 96 130 40Z"
          fill="#2a6f97"
          stroke="#1d3557"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M26 40 Q80 60 134 40 Q80 22 26 40Z"
          fill="#173f5a"
          stroke="#1d3557"
          stroke-width="4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M45 9.0L71 13.0L71 42L45 42Z"
          fill="#f8ebcd"
          stroke="#1d3557"
          stroke-width="3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M69 4.0L95 2.0L95 34L69 34Z"
          fill="#f8ebcd"
          stroke="#1d3557"
          stroke-width="3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M90 15.0L116 9.0L116 43L90 43Z"
          fill="#f8ebcd"
          stroke="#1d3557"
          stroke-width="3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M30 74 Q80 92 132 74"
          fill="none"
          stroke="#b8321f"
          stroke-width="7"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <circle
          cx="80"
          cy="86"
          r="14"
          fill="#b8321f"
          stroke="#8d2415"
          stroke-width="3"
        />
        <path
          d="M74 81H86V92H74ZM74 81L77 76H83L86 81"
          fill="none"
          stroke="#f5c9bd"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </div>
  ),
}));

/** The stamp on a conviction. */
// deno-lint-ignore ban-types -- a picture has no fields
export const GuiltyStamp = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div role="img" aria-label="Guilty" style="width:100%;max-width:250px">
      <svg viewBox="0 0 250 110" width="100%">
        <path
          d="M16.5 35.8L225.7 10.1L233.5 74.2L24.3 99.9Z"
          fill="none"
          stroke="#b8321f"
          stroke-width="5"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M24.3 41.9L219.6 17.9L225.7 68.1L30.4 92.1Z"
          fill="none"
          stroke="#b8321f"
          stroke-width="1.6"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M59.3 50.6L53.1 44.4L39.4 46.1L34.8 53.6L37.8 78.2L44.1 84.3L57.7 82.7L62.4 75.2L61.0 64.2L50.1 65.6M69.4 42.4L73.3 73.8L79.6 80.0L93.2 78.3L97.8 70.8L94.0 39.4M107.6 37.7L112.3 75.9M121.3 36.1L126.0 74.3L145.1 71.9M151.3 32.4L175.9 29.4M163.6 30.9L168.3 69.1M186.8 28.0L201.4 45.6L211.4 25.0M201.4 45.6L203.8 64.7"
          fill="none"
          stroke="#b8321f"
          stroke-width="7.15"
          stroke-linecap="butt"
          stroke-linejoin="round"
        />
        <path
          d="M63 59h.01M94 65h.01M155 12h.01M9 88h.01M68 29h.01M243 52h.01M205 53h.01M158 21h.01M157 91h.01M131 79h.01M166 12h.01M186 64h.01M78 9h.01M212 52h.01M177 92h.01M176 96h.01M100 84h.01"
          fill="none"
          stroke="#fffaf0"
          stroke-width="1.5"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M112 98h.01M215 16h.01M38 27h.01M236 49h.01M155 36h.01M127 44h.01M90 63h.01M145 95h.01M168 97h.01M210 103h.01M166 22h.01M211 101h.01M221 62h.01M176 27h.01M204 62h.01M74 12h.01M209 103h.01"
          fill="none"
          stroke="#fffaf0"
          stroke-width="2.3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M27 84h.01M104 21h.01M76 81h.01M214 10h.01M152 10h.01M177 38h.01M216 102h.01M126 104h.01M80 14h.01M149 9h.01M53 46h.01M151 21h.01M16 91h.01M81 100h.01M219 43h.01M116 57h.01M159 64h.01"
          fill="none"
          stroke="#fffaf0"
          stroke-width="3.4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </div>
  ),
}));

/** The stamp on an acquittal. */
// deno-lint-ignore ban-types -- a picture has no fields
export const NotGuiltyStamp = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div role="img" aria-label="Not guilty" style="width:100%;max-width:330px">
      <svg viewBox="0 0 330 110" width="100%">
        <path
          d="M14.2 38.6L310.6 12.7L315.8 71.4L19.4 97.3Z"
          fill="none"
          stroke="#2c6e49"
          stroke-width="5"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M21.8 45.0L304.3 20.3L308.2 65.0L25.7 89.7Z"
          fill="none"
          stroke="#2c6e49"
          stroke-width="1.6"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M34.2 83.0L31.3 50.2L55.2 81.1L52.4 48.3M66.4 47.1L78.1 46.1L83.3 51.5L85.2 72.6L81.0 78.9L69.3 79.9L64.1 74.4L62.2 53.4L66.4 47.1M92.2 44.9L113.2 43.0M102.7 43.9L105.6 76.7M165.2 44.4L160.1 38.9L148.3 39.9L144.2 46.2L146.0 67.3L151.2 72.7L162.9 71.7L167.1 65.4L166.3 56.1L156.9 56.9M174.1 37.7L176.5 64.6L181.7 70.1L193.4 69.0L197.5 62.8L195.2 35.8M206.9 34.8L209.7 67.6M218.6 33.8L221.4 66.6L237.8 65.1M244.3 31.5L265.4 29.7M254.9 30.6L257.7 63.4M274.8 28.9L286.7 44.3L295.8 27.0M286.7 44.3L288.2 60.7"
          fill="none"
          stroke="#2c6e49"
          stroke-width="6.11"
          stroke-linecap="butt"
          stroke-linejoin="round"
        />
        <path
          d="M78 100h.01M46 75h.01M33 30h.01M324 27h.01M210 51h.01M150 55h.01M67 87h.01M34 29h.01M12 32h.01M136 94h.01M127 17h.01M88 103h.01M26 67h.01M126 71h.01M114 74h.01M164 70h.01M293 63h.01"
          fill="none"
          stroke="#fffaf0"
          stroke-width="1.5"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M51 12h.01M307 54h.01M68 99h.01M190 77h.01M286 34h.01M119 92h.01M49 81h.01M37 74h.01M229 99h.01M274 55h.01M69 21h.01M174 56h.01M29 95h.01M167 75h.01M76 30h.01M10 40h.01M91 47h.01"
          fill="none"
          stroke="#fffaf0"
          stroke-width="2.3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path
          d="M126 88h.01M289 23h.01M132 22h.01M217 102h.01M70 81h.01M101 7h.01M249 39h.01M60 49h.01M80 46h.01M148 47h.01M193 34h.01M36 14h.01M40 57h.01M121 85h.01M167 75h.01M318 12h.01M11 20h.01"
          fill="none"
          stroke="#fffaf0"
          stroke-width="3.4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </div>
  ),
}));
