/** @jsxImportSource @commonfabric/pattern-language */

/**
 * Lines 1 to 5 of the score, four bars each, as fixed pictures. A narrow
 * page breaks a line after two bars and then shows the clefs again.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { BREAK, CELL, CLEF, LINE, WORDS } from "./look.ts";

// deno-lint-ignore ban-types -- a picture has no fields
export const Line1 = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div style={LINE}>
      <div style={CLEF}>
        <svg viewBox="0 0 46 404" width="100%">
          <g fill="none" stroke-linecap="round" stroke-linejoin="round">
            <path
              d="M1 26V358M0 26h46M0 34h46M0 42h46M0 50h46M0 58h46M0 94h46M0 102h46M0 110h46M0 118h46M0 126h46M0 162h46M0 170h46M0 178h46M0 186h46M0 194h46M0 256h46M0 264h46M0 272h46M0 280h46M0 288h46M0 326h46M0 334h46M0 342h46M0 350h46M0 358h46"
              stroke="#8d857a"
              stroke-width="0.9"
            />
            <path
              d="M36 28v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 96v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 164v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 258v18c5-3 8-8 5-10c-2-1-4 0-5 2M16 307a2.2 2.2 0 1 0 .1 0ZM16 311.4a2.7 2.7 0 1 0 .1 0ZM36 336v18c5-3 8-8 5-10c-2-1-4 0-5 2"
              stroke="#2b2723"
              stroke-width="1.3"
            />
            <path
              d="M12 65c-4 5 2 8 5 6c4-2 3-6 2-11L15 27c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 133c-4 5 2 8 5 6c4-2 3-6 2-11L15 95c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 201c-4 5 2 8 5 6c4-2 3-6 2-11L15 163c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 295c-4 5 2 8 5 6c4-2 3-6 2-11L15 257c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M9 334c1-10 14-10 14 1c0 9-6 15-14 19M28 330h.1M28 338h.1"
              stroke="#2b2723"
              stroke-width="2.4"
            />
            <path d="M9 334h.1" stroke="#2b2723" stroke-width="6" />
          </g>
        </svg>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M66.4 276V249M64 284Q141 292 220 284M57.6 342V369M64 350Q141 358 220 350"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M107.7 36h10M107.7 104h10M107.7 172h10"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M58 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM73 276h.1M58 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM73 340h.1M10 29c4-5 11-2 7 3c-1 2-3 2-4 2c8 0 8 9 0 8c-2 0-4-1-4-3M17 43l-8 10h12M18 49v9M10 97c4-5 11-2 7 3c-1 2-3 2-4 2c8 0 8 9 0 8c-2 0-4-1-4-3M17 111l-8 10h12M18 117v9M10 165c4-5 11-2 7 3c-1 2-3 2-4 2c8 0 8 9 0 8c-2 0-4-1-4-3M17 179l-8 10h12M18 185v9M10 259c4-5 11-2 7 3c-1 2-3 2-4 2c8 0 8 9 0 8c-2 0-4-1-4-3M17 273l-8 10h12M18 279v9M10 329c4-5 11-2 7 3c-1 2-3 2-4 2c8 0 8 9 0 8c-2 0-4-1-4-3M17 343l-8 10h12M18 349v9"
                stroke="#2b2723"
                stroke-width="2.4"
              />
            </g>
          </svg>
          <span style="position:absolute;left:25.9%;top:92.6%">Mm</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M153.7 46V19M153.7 122V91M185.1 118V91M151.3 130Q165 136 178.7 126M153.7 198V167M185.1 194V167M151.3 206Q165 212 178.7 202M28.4 276V249M0 284Q12 288.8 22 284M153.7 276V249M19.6 342V369M0 350Q12 354.8 22 350M144.9 342V369"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 91H185.7M153.1 167H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M22 31l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M84.7 31l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M22 99l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M84.7 99l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M22 167l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M84.7 167l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 46.9l3.2-1.8M147.7 122.9l3.2-1.8M179.1 118.9l3.2-1.8M147.7 198.9l3.2-1.8M179.1 194.9l3.2-1.8M147.7 276.9l3.2-1.8M147.7 342.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:65.6%;top:54%">The</span>
          <span style="position:absolute;left:65.6%;top:92.6%">The</span>
        </div>
      </div>
      <div style={BREAK}>
        <svg viewBox="0 0 46 404" width="100%">
          <g fill="none" stroke-linecap="round" stroke-linejoin="round">
            <path
              d="M1 26V358M0 26h46M0 34h46M0 42h46M0 50h46M0 58h46M0 94h46M0 102h46M0 110h46M0 118h46M0 126h46M0 162h46M0 170h46M0 178h46M0 186h46M0 194h46M0 256h46M0 264h46M0 272h46M0 280h46M0 288h46M0 326h46M0 334h46M0 342h46M0 350h46M0 358h46"
              stroke="#8d857a"
              stroke-width="0.9"
            />
            <path
              d="M36 28v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 96v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 164v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 258v18c5-3 8-8 5-10c-2-1-4 0-5 2M16 307a2.2 2.2 0 1 0 .1 0ZM16 311.4a2.7 2.7 0 1 0 .1 0ZM36 336v18c5-3 8-8 5-10c-2-1-4 0-5 2"
              stroke="#2b2723"
              stroke-width="1.3"
            />
            <path
              d="M12 65c-4 5 2 8 5 6c4-2 3-6 2-11L15 27c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 133c-4 5 2 8 5 6c4-2 3-6 2-11L15 95c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 201c-4 5 2 8 5 6c4-2 3-6 2-11L15 163c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 295c-4 5 2 8 5 6c4-2 3-6 2-11L15 257c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M9 334c1-10 14-10 14 1c0 9-6 15-14 19M28 330h.1M28 338h.1"
              stroke="#2b2723"
              stroke-width="2.4"
            />
            <path d="M9 334h.1" stroke="#2b2723" stroke-width="6" />
          </g>
        </svg>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 34V61M134.3 30v17M138.3 29v17M131.3 36.5l10-3M131.3 42.5l10-3M144.9 38V65M28.4 114V87M153.7 114V87M28.4 190V163M153.7 194V167M28.4 276V249M153.7 276V249M19.6 342V369M144.9 338V365"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 115.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 191.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 38.9l3.2-1.8M147.7 114.9l3.2-1.8M147.7 194.9l3.2-1.8M147.7 276.9l3.2-1.8M147.7 338.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">last</span>
          <span style="position:absolute;left:65.6%;top:54%">tram</span>
          <span style="position:absolute;left:8.6%;top:92.6%">last</span>
          <span style="position:absolute;left:65.6%;top:92.6%">tram</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 34V61M144.9 38V65M28.4 114V87M153.7 118V91M28.4 198V171M153.7 194V167M28.4 276V249M26 284Q71 290 116 280M113.6 272V299M113.6 299c1-7 9-8 6-17M144.9 268V295M19.6 334V361M144.9 338V365"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 115.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 276h.1M20 335.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 38.9l3.2-1.8M147.7 118.9l3.2-1.8M147.7 194.9l3.2-1.8M22.4 276.9l3.2-1.8M116.4 272.9l3.2-1.8M147.7 268.9l3.2-1.8M147.7 338.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">leaves</span>
          <span style="position:absolute;left:65.6%;top:54%">at</span>
          <span style="position:absolute;left:8.6%;top:92.6%">leaves</span>
          <span style="position:absolute;left:65.6%;top:92.6%">at</span>
        </div>
      </div>
    </div>
  ),
}));

// deno-lint-ignore ban-types -- a picture has no fields
export const Line2 = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div style={LINE}>
      <div style={CLEF}>
        <svg viewBox="0 0 46 404" width="100%">
          <g fill="none" stroke-linecap="round" stroke-linejoin="round">
            <path
              d="M1 26V358M0 26h46M0 34h46M0 42h46M0 50h46M0 58h46M0 94h46M0 102h46M0 110h46M0 118h46M0 126h46M0 162h46M0 170h46M0 178h46M0 186h46M0 194h46M0 256h46M0 264h46M0 272h46M0 280h46M0 288h46M0 326h46M0 334h46M0 342h46M0 350h46M0 358h46"
              stroke="#8d857a"
              stroke-width="0.9"
            />
            <path
              d="M36 28v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 96v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 164v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 258v18c5-3 8-8 5-10c-2-1-4 0-5 2M16 307a2.2 2.2 0 1 0 .1 0ZM16 311.4a2.7 2.7 0 1 0 .1 0ZM36 336v18c5-3 8-8 5-10c-2-1-4 0-5 2"
              stroke="#2b2723"
              stroke-width="1.3"
            />
            <path
              d="M12 65c-4 5 2 8 5 6c4-2 3-6 2-11L15 27c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 133c-4 5 2 8 5 6c4-2 3-6 2-11L15 95c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 201c-4 5 2 8 5 6c4-2 3-6 2-11L15 163c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 295c-4 5 2 8 5 6c4-2 3-6 2-11L15 257c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M9 334c1-10 14-10 14 1c0 9-6 15-14 19M28 330h.1M28 338h.1"
              stroke="#2b2723"
              stroke-width="2.4"
            />
            <path d="M9 334h.1" stroke="#2b2723" stroke-width="6" />
          </g>
        </svg>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 42V69M144.9 42V69M28.4 122V95M153.7 118V91M185.1 122V91M151.3 126Q165 136 178.7 130M28.4 190V163M26 198Q71 208 116 202M122.4 194V167M122.4 167c1 7 9 8 6 17M153.7 198V171M19.6 264V291M144.9 264V291M19.6 342V369M153.7 358V331"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 91H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 43.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 123.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 190h.1M20 265.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 42.9l3.2-1.8M147.7 118.9l3.2-1.8M179.1 122.9l3.2-1.8M22.4 190.9l3.2-1.8M116.4 194.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 264.9l3.2-1.8M147.7 358.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">half</span>
          <span style="position:absolute;left:65.6%;top:54%">past</span>
          <span style="position:absolute;left:8.6%;top:92.6%">half</span>
          <span style="position:absolute;left:65.6%;top:92.6%">past</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 46V19M153.7 46V19M28.4 126V99M153.7 122V95M9 194v17M13 193v17M6 200.5l10-3M6 206.5l10-3M28.4 202V175M153.7 198V171M28.4 276V249M153.7 276V249M28.4 354V327M144.9 342V369"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 47.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 127.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 203.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 355.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 46.9l3.2-1.8M147.7 122.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 276.9l3.2-1.8M147.7 342.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">ten,</span>
          <span style="position:absolute;left:65.6%;top:54%">with</span>
          <span style="position:absolute;left:8.6%;top:92.6%">ten,</span>
          <span style="position:absolute;left:65.6%;top:92.6%">with</span>
        </div>
      </div>
      <div style={BREAK}>
        <svg viewBox="0 0 46 404" width="100%">
          <g fill="none" stroke-linecap="round" stroke-linejoin="round">
            <path
              d="M1 26V358M0 26h46M0 34h46M0 42h46M0 50h46M0 58h46M0 94h46M0 102h46M0 110h46M0 118h46M0 126h46M0 162h46M0 170h46M0 178h46M0 186h46M0 194h46M0 256h46M0 264h46M0 272h46M0 280h46M0 288h46M0 326h46M0 334h46M0 342h46M0 350h46M0 358h46"
              stroke="#8d857a"
              stroke-width="0.9"
            />
            <path
              d="M36 28v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 96v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 164v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 258v18c5-3 8-8 5-10c-2-1-4 0-5 2M16 307a2.2 2.2 0 1 0 .1 0ZM16 311.4a2.7 2.7 0 1 0 .1 0ZM36 336v18c5-3 8-8 5-10c-2-1-4 0-5 2"
              stroke="#2b2723"
              stroke-width="1.3"
            />
            <path
              d="M12 65c-4 5 2 8 5 6c4-2 3-6 2-11L15 27c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 133c-4 5 2 8 5 6c4-2 3-6 2-11L15 95c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 201c-4 5 2 8 5 6c4-2 3-6 2-11L15 163c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 295c-4 5 2 8 5 6c4-2 3-6 2-11L15 257c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M9 334c1-10 14-10 14 1c0 9-6 15-14 19M28 330h.1M28 338h.1"
              stroke="#2b2723"
              stroke-width="2.4"
            />
            <path d="M9 334h.1" stroke="#2b2723" stroke-width="6" />
          </g>
        </svg>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M141.3 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 42V69M144.9 38V65M28.4 118V91M26 126Q71 136 116 130M122.4 122V95M122.4 95c1 7 9 8 6 17M153.7 126V99M28.4 198V171M153.7 202V175M28.4 280V253M153.7 280V253M28.4 358V331M153.7 346V319"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 43.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 116h.1M20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 281.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 359.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 38.9l3.2-1.8M22.4 118.9l3.2-1.8M116.4 122.9l3.2-1.8M147.7 126.9l3.2-1.8M147.7 202.9l3.2-1.8M147.7 280.9l3.2-1.8M147.7 346.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">sev-</span>
          <span style="position:absolute;left:65.6%;top:54%">en</span>
          <span style="position:absolute;left:8.6%;top:92.6%">sev-</span>
          <span style="position:absolute;left:65.6%;top:92.6%">en</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M141.3 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 46V19M153.7 54V27M28.4 122V95M26 130Q71 140 116 134M122.4 126V99M122.4 99c1 7 9 8 6 17M153.7 130V103M28.4 202V175M153.7 206V178M28.4 276V249M144.9 272V299M19.6 334V361M153.7 350V323"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 47.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 122h.1M20 203.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 335.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 54.9l3.2-1.8M22.4 122.9l3.2-1.8M116.4 126.9l3.2-1.8M147.7 130.9l3.2-1.8M147.7 206.9l3.2-1.8M147.7 272.9l3.2-1.8M147.7 350.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">peo-</span>
          <span style="position:absolute;left:65.6%;top:54%">ple,</span>
          <span style="position:absolute;left:8.6%;top:92.6%">peo-</span>
          <span style="position:absolute;left:65.6%;top:92.6%">ple,</span>
        </div>
      </div>
    </div>
  ),
}));

// deno-lint-ignore ban-types -- a picture has no fields
export const Line3 = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div style={LINE}>
      <div style={CLEF}>
        <svg viewBox="0 0 46 404" width="100%">
          <g fill="none" stroke-linecap="round" stroke-linejoin="round">
            <path
              d="M1 26V358M0 26h46M0 34h46M0 42h46M0 50h46M0 58h46M0 94h46M0 102h46M0 110h46M0 118h46M0 126h46M0 162h46M0 170h46M0 178h46M0 186h46M0 194h46M0 256h46M0 264h46M0 272h46M0 280h46M0 288h46M0 326h46M0 334h46M0 342h46M0 350h46M0 358h46"
              stroke="#8d857a"
              stroke-width="0.9"
            />
            <path
              d="M36 28v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 96v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 164v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 258v18c5-3 8-8 5-10c-2-1-4 0-5 2M16 307a2.2 2.2 0 1 0 .1 0ZM16 311.4a2.7 2.7 0 1 0 .1 0ZM36 336v18c5-3 8-8 5-10c-2-1-4 0-5 2"
              stroke="#2b2723"
              stroke-width="1.3"
            />
            <path
              d="M12 65c-4 5 2 8 5 6c4-2 3-6 2-11L15 27c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 133c-4 5 2 8 5 6c4-2 3-6 2-11L15 95c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 201c-4 5 2 8 5 6c4-2 3-6 2-11L15 163c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 295c-4 5 2 8 5 6c4-2 3-6 2-11L15 257c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M9 334c1-10 14-10 14 1c0 9-6 15-14 19M28 330h.1M28 338h.1"
              stroke="#2b2723"
              stroke-width="2.4"
            />
            <path d="M9 334h.1" stroke="#2b2723" stroke-width="6" />
          </g>
        </svg>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M141.3 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 50V23M153.7 50V23M28.4 130V103M153.7 126V99M28.4 206V178M153.7 202V175M19.6 272V299M26 280Q71 290 116 284M122.4 276V249M122.4 249c1 7 9 8 6 17M153.7 280V253M28.4 358V331M153.7 346V319"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 51.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 131.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 207.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 270h.1M20 359.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 50.9l3.2-1.8M147.7 126.9l3.2-1.8M147.7 202.9l3.2-1.8M22.4 272.9l3.2-1.8M116.4 276.9l3.2-1.8M147.7 280.9l3.2-1.8M147.7 346.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">lamps</span>
          <span style="position:absolute;left:65.6%;top:54%">and</span>
          <span style="position:absolute;left:8.6%;top:92.6%">lamps</span>
          <span style="position:absolute;left:65.6%;top:92.6%">and</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M141.3 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 54V27M26 62Q71 68 116 58M122.4 50V23M122.4 23c1 7 9 8 6 17M153.7 46V19M28.4 122V95M153.7 122V95M28.4 202V175M153.7 202V175M28.4 276V249M153.7 276V249M185.1 280V249M151.3 284Q165 294 178.7 288M28.4 362V335M144.9 334V361"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 249H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M35 54h.1M20 123.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 203.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 363.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M22.4 54.9l3.2-1.8M116.4 50.9l3.2-1.8M147.7 46.9l3.2-1.8M147.7 122.9l3.2-1.8M147.7 202.9l3.2-1.8M147.7 276.9l3.2-1.8M179.1 280.9l3.2-1.8M147.7 334.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">rain.</span>
          <span style="position:absolute;left:65.6%;top:54%">It</span>
          <span style="position:absolute;left:8.6%;top:92.6%">rain.</span>
          <span style="position:absolute;left:65.6%;top:92.6%">It</span>
        </div>
      </div>
      <div style={BREAK}>
        <svg viewBox="0 0 46 404" width="100%">
          <g fill="none" stroke-linecap="round" stroke-linejoin="round">
            <path
              d="M1 26V358M0 26h46M0 34h46M0 42h46M0 50h46M0 58h46M0 94h46M0 102h46M0 110h46M0 118h46M0 126h46M0 162h46M0 170h46M0 178h46M0 186h46M0 194h46M0 256h46M0 264h46M0 272h46M0 280h46M0 288h46M0 326h46M0 334h46M0 342h46M0 350h46M0 358h46"
              stroke="#8d857a"
              stroke-width="0.9"
            />
            <path
              d="M36 28v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 96v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 164v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 258v18c5-3 8-8 5-10c-2-1-4 0-5 2M16 307a2.2 2.2 0 1 0 .1 0ZM16 311.4a2.7 2.7 0 1 0 .1 0ZM36 336v18c5-3 8-8 5-10c-2-1-4 0-5 2"
              stroke="#2b2723"
              stroke-width="1.3"
            />
            <path
              d="M12 65c-4 5 2 8 5 6c4-2 3-6 2-11L15 27c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 133c-4 5 2 8 5 6c4-2 3-6 2-11L15 95c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 201c-4 5 2 8 5 6c4-2 3-6 2-11L15 163c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 295c-4 5 2 8 5 6c4-2 3-6 2-11L15 257c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M9 334c1-10 14-10 14 1c0 9-6 15-14 19M28 330h.1M28 338h.1"
              stroke="#2b2723"
              stroke-width="2.4"
            />
            <path d="M9 334h.1" stroke="#2b2723" stroke-width="6" />
          </g>
        </svg>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M141.3 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 34V61M144.9 38V65M28.4 122V95M153.7 122V95M28.4 206V178M153.7 202V175M28.4 284V257M26 292Q71 298 116 288M122.4 280V253M122.4 253c1 7 9 8 6 17M153.7 276V249M28.4 350V323M153.7 354V327"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 123.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 207.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 284h.1M20 351.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 38.9l3.2-1.8M147.7 122.9l3.2-1.8M147.7 202.9l3.2-1.8M22.4 284.9l3.2-1.8M116.4 280.9l3.2-1.8M147.7 276.9l3.2-1.8M147.7 354.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">hums</span>
          <span style="position:absolute;left:65.6%;top:54%">a</span>
          <span style="position:absolute;left:8.6%;top:92.6%">hums</span>
          <span style="position:absolute;left:65.6%;top:92.6%">a</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 42V69M153.7 46V19M28.4 118V91M153.7 122V95M28.4 198V171M153.7 198V171M28.4 280V253M153.7 276V249M28.4 350V323M144.9 334V361"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 43.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 119.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 281.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 351.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 46.9l3.2-1.8M147.7 122.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 276.9l3.2-1.8M147.7 334.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">note,</span>
          <span style="position:absolute;left:65.6%;top:54%">and</span>
          <span style="position:absolute;left:8.6%;top:92.6%">note,</span>
          <span style="position:absolute;left:65.6%;top:92.6%">and</span>
        </div>
      </div>
    </div>
  ),
}));

// deno-lint-ignore ban-types -- a picture has no fields
export const Line4 = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div style={LINE}>
      <div style={CLEF}>
        <svg viewBox="0 0 46 404" width="100%">
          <g fill="none" stroke-linecap="round" stroke-linejoin="round">
            <path
              d="M1 26V358M0 26h46M0 34h46M0 42h46M0 50h46M0 58h46M0 94h46M0 102h46M0 110h46M0 118h46M0 126h46M0 162h46M0 170h46M0 178h46M0 186h46M0 194h46M0 256h46M0 264h46M0 272h46M0 280h46M0 288h46M0 326h46M0 334h46M0 342h46M0 350h46M0 358h46"
              stroke="#8d857a"
              stroke-width="0.9"
            />
            <path
              d="M36 28v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 96v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 164v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 258v18c5-3 8-8 5-10c-2-1-4 0-5 2M16 307a2.2 2.2 0 1 0 .1 0ZM16 311.4a2.7 2.7 0 1 0 .1 0ZM36 336v18c5-3 8-8 5-10c-2-1-4 0-5 2"
              stroke="#2b2723"
              stroke-width="1.3"
            />
            <path
              d="M12 65c-4 5 2 8 5 6c4-2 3-6 2-11L15 27c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 133c-4 5 2 8 5 6c4-2 3-6 2-11L15 95c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 201c-4 5 2 8 5 6c4-2 3-6 2-11L15 163c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 295c-4 5 2 8 5 6c4-2 3-6 2-11L15 257c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M9 334c1-10 14-10 14 1c0 9-6 15-14 19M28 330h.1M28 338h.1"
              stroke="#2b2723"
              stroke-width="2.4"
            />
            <path d="M9 334h.1" stroke="#2b2723" stroke-width="6" />
          </g>
        </svg>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 50V23M144.9 42V69M28.4 118V91M153.7 118V91M28.4 198V171M153.7 198V171M19.6 272V299M144.9 272V299M176.3 268V299M151.3 280Q165 286 178.7 276M19.6 338V365M144.9 330V357"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M144.3 299H176.9"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 51.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 119.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 273.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 339.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 42.9l3.2-1.8M147.7 118.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 272.9l3.2-1.8M179.1 268.9l3.2-1.8M147.7 330.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">there</span>
          <span style="position:absolute;left:65.6%;top:54%">and</span>
          <span style="position:absolute;left:8.6%;top:92.6%">there</span>
          <span style="position:absolute;left:65.6%;top:92.6%">and</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 46V19M153.7 46V19M28.4 114V87M153.7 114V87M28.4 194V167M153.7 194V167M9 260v17M13 259v17M6 266.5l10-3M6 272.5l10-3M19.6 268V295M144.9 268V295M28.4 354V327M153.7 354V327"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 47.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 115.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 195.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 269.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 355.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 46.9l3.2-1.8M147.7 114.9l3.2-1.8M147.7 194.9l3.2-1.8M147.7 268.9l3.2-1.8M147.7 354.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">then</span>
          <span style="position:absolute;left:65.6%;top:54%">the</span>
          <span style="position:absolute;left:8.6%;top:92.6%">then</span>
          <span style="position:absolute;left:65.6%;top:92.6%">the</span>
        </div>
      </div>
      <div style={BREAK}>
        <svg viewBox="0 0 46 404" width="100%">
          <g fill="none" stroke-linecap="round" stroke-linejoin="round">
            <path
              d="M1 26V358M0 26h46M0 34h46M0 42h46M0 50h46M0 58h46M0 94h46M0 102h46M0 110h46M0 118h46M0 126h46M0 162h46M0 170h46M0 178h46M0 186h46M0 194h46M0 256h46M0 264h46M0 272h46M0 280h46M0 288h46M0 326h46M0 334h46M0 342h46M0 350h46M0 358h46"
              stroke="#8d857a"
              stroke-width="0.9"
            />
            <path
              d="M36 28v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 96v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 164v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 258v18c5-3 8-8 5-10c-2-1-4 0-5 2M16 307a2.2 2.2 0 1 0 .1 0ZM16 311.4a2.7 2.7 0 1 0 .1 0ZM36 336v18c5-3 8-8 5-10c-2-1-4 0-5 2"
              stroke="#2b2723"
              stroke-width="1.3"
            />
            <path
              d="M12 65c-4 5 2 8 5 6c4-2 3-6 2-11L15 27c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 133c-4 5 2 8 5 6c4-2 3-6 2-11L15 95c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 201c-4 5 2 8 5 6c4-2 3-6 2-11L15 163c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 295c-4 5 2 8 5 6c4-2 3-6 2-11L15 257c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M9 334c1-10 14-10 14 1c0 9-6 15-14 19M28 330h.1M28 338h.1"
              stroke="#2b2723"
              stroke-width="2.4"
            />
            <path d="M9 334h.1" stroke="#2b2723" stroke-width="6" />
          </g>
        </svg>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 34V61M144.9 26V53M28.4 114V87M153.7 110V83M185.1 114V83M151.3 118Q165 128 178.7 122M28.4 190V163M26 198Q71 208 116 202M122.4 194V167M122.4 167c1 7 9 8 6 17M153.7 198V171M19.6 264V291M144.9 264V291M19.6 342V369M153.7 350V323"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 83H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 115.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 190h.1M20 265.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 26.9l3.2-1.8M147.7 110.9l3.2-1.8M179.1 114.9l3.2-1.8M22.4 190.9l3.2-1.8M116.4 194.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 264.9l3.2-1.8M147.7 350.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">wi-</span>
          <span style="position:absolute;left:65.6%;top:54%">res</span>
          <span style="position:absolute;left:8.6%;top:92.6%">wi-</span>
          <span style="position:absolute;left:65.6%;top:92.6%">res</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 30V57M134.3 30v17M138.3 29v17M131.3 36.5l10-3M131.3 42.5l10-3M144.9 38V65M28.4 118V91M153.7 114V87M28.4 194V167M153.7 194V167M19.6 268V295M26 260Q71 250 116 256M113.6 264V291M113.6 291c1-7 9-8 6-17M144.9 260V287M28.4 346V319M153.7 354V327"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 31.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 119.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 195.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 268h.1M20 347.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 38.9l3.2-1.8M147.7 114.9l3.2-1.8M147.7 194.9l3.2-1.8M22.4 268.9l3.2-1.8M116.4 264.9l3.2-1.8M147.7 260.9l3.2-1.8M147.7 354.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">sing</span>
          <span style="position:absolute;left:65.6%;top:54%">it</span>
          <span style="position:absolute;left:8.6%;top:92.6%">sing</span>
          <span style="position:absolute;left:65.6%;top:92.6%">it</span>
        </div>
      </div>
    </div>
  ),
}));

// deno-lint-ignore ban-types -- a picture has no fields
export const Line5 = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div style={LINE}>
      <div style={CLEF}>
        <svg viewBox="0 0 46 404" width="100%">
          <g fill="none" stroke-linecap="round" stroke-linejoin="round">
            <path
              d="M1 26V358M0 26h46M0 34h46M0 42h46M0 50h46M0 58h46M0 94h46M0 102h46M0 110h46M0 118h46M0 126h46M0 162h46M0 170h46M0 178h46M0 186h46M0 194h46M0 256h46M0 264h46M0 272h46M0 280h46M0 288h46M0 326h46M0 334h46M0 342h46M0 350h46M0 358h46"
              stroke="#8d857a"
              stroke-width="0.9"
            />
            <path
              d="M36 28v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 96v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 164v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 258v18c5-3 8-8 5-10c-2-1-4 0-5 2M16 307a2.2 2.2 0 1 0 .1 0ZM16 311.4a2.7 2.7 0 1 0 .1 0ZM36 336v18c5-3 8-8 5-10c-2-1-4 0-5 2"
              stroke="#2b2723"
              stroke-width="1.3"
            />
            <path
              d="M12 65c-4 5 2 8 5 6c4-2 3-6 2-11L15 27c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 133c-4 5 2 8 5 6c4-2 3-6 2-11L15 95c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 201c-4 5 2 8 5 6c4-2 3-6 2-11L15 163c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 295c-4 5 2 8 5 6c4-2 3-6 2-11L15 257c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M9 334c1-10 14-10 14 1c0 9-6 15-14 19M28 330h.1M28 338h.1"
              stroke="#2b2723"
              stroke-width="2.4"
            />
            <path d="M9 334h.1" stroke="#2b2723" stroke-width="6" />
          </g>
        </svg>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 34V61M134.3 30v17M138.3 29v17M131.3 36.5l10-3M131.3 42.5l10-3M144.9 38V65M28.4 114V87M153.7 114V87M28.4 190V163M153.7 194V167M19.6 264V291M153.7 276V249M19.6 334V361M153.7 354V327"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 115.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 191.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 265.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 335.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 38.9l3.2-1.8M147.7 114.9l3.2-1.8M147.7 194.9l3.2-1.8M147.7 276.9l3.2-1.8M147.7 354.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">back</span>
          <span style="position:absolute;left:65.6%;top:54%">a-</span>
          <span style="position:absolute;left:8.6%;top:92.6%">back</span>
          <span style="position:absolute;left:65.6%;top:92.6%">a-</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 34V61M28.4 114V87M28.4 190V163M153.7 190V163M28.4 276V249M153.7 276V249M19.6 342V369M26 350Q71 356 116 346M113.6 338V365M113.6 365c1-7 9-8 6-17M144.9 334V361"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM147.3 31l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M20 115.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM147.3 99l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M20 191.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 340h.1"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 190.9l3.2-1.8M147.7 276.9l3.2-1.8M22.4 342.9l3.2-1.8M116.4 338.9l3.2-1.8M147.7 334.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">gain.</span>
          <span style="position:absolute;left:65.6%;top:54%">A</span>
          <span style="position:absolute;left:8.6%;top:92.6%">gain.</span>
          <span style="position:absolute;left:65.6%;top:92.6%">A</span>
        </div>
      </div>
      <div style={BREAK}>
        <svg viewBox="0 0 46 404" width="100%">
          <g fill="none" stroke-linecap="round" stroke-linejoin="round">
            <path
              d="M1 26V358M0 26h46M0 34h46M0 42h46M0 50h46M0 58h46M0 94h46M0 102h46M0 110h46M0 118h46M0 126h46M0 162h46M0 170h46M0 178h46M0 186h46M0 194h46M0 256h46M0 264h46M0 272h46M0 280h46M0 288h46M0 326h46M0 334h46M0 342h46M0 350h46M0 358h46"
              stroke="#8d857a"
              stroke-width="0.9"
            />
            <path
              d="M36 28v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 96v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 164v18c5-3 8-8 5-10c-2-1-4 0-5 2M36 258v18c5-3 8-8 5-10c-2-1-4 0-5 2M16 307a2.2 2.2 0 1 0 .1 0ZM16 311.4a2.7 2.7 0 1 0 .1 0ZM36 336v18c5-3 8-8 5-10c-2-1-4 0-5 2"
              stroke="#2b2723"
              stroke-width="1.3"
            />
            <path
              d="M12 65c-4 5 2 8 5 6c4-2 3-6 2-11L15 27c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 133c-4 5 2 8 5 6c4-2 3-6 2-11L15 95c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 201c-4 5 2 8 5 6c4-2 3-6 2-11L15 163c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M12 295c-4 5 2 8 5 6c4-2 3-6 2-11L15 257c-1-8 1-13 4-17c4 7 2 13-3 19c-6 7-11 10-11 18c0 8 7 12 12 10c7-3 6-13-1-13c-6 0-7 8-2 9M9 334c1-10 14-10 14 1c0 9-6 15-14 19M28 330h.1M28 338h.1"
              stroke="#2b2723"
              stroke-width="2.4"
            />
            <path d="M9 334h.1" stroke="#2b2723" stroke-width="6" />
          </g>
        </svg>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 190V163M153.7 186V159M28.4 276V249M26 284Q71 290 116 280M113.6 272V299M113.6 299c1-7 9-8 6-17M144.9 268V299M176.3 272V299M151.3 260Q165 254 178.7 264M19.6 334V361M144.9 338V365"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M81.7 36h10M81.7 104h10M144.3 299H176.9"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 191.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 276h.1M20 335.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 186.9l3.2-1.8M22.4 276.9l3.2-1.8M116.4 272.9l3.2-1.8M147.7 268.9l3.2-1.8M179.1 272.9l3.2-1.8M147.7 338.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">boy</span>
          <span style="position:absolute;left:65.6%;top:54%">is</span>
          <span style="position:absolute;left:8.6%;top:92.6%">boy</span>
          <span style="position:absolute;left:65.6%;top:92.6%">is</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 190V163M153.7 194V167M28.4 276V249M153.7 276V249M19.6 342V369M153.7 346V319"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M81.7 36h10M81.7 104h10"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 191.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 194.9l3.2-1.8M147.7 276.9l3.2-1.8M147.7 346.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">sleep-</span>
          <span style="position:absolute;left:65.6%;top:54%">ing,</span>
          <span style="position:absolute;left:8.6%;top:92.6%">sleep-</span>
          <span style="position:absolute;left:65.6%;top:92.6%">ing,</span>
        </div>
      </div>
    </div>
  ),
}));
