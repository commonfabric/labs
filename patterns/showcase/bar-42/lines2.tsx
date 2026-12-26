/** @jsxImportSource @commonfabric/pattern-language */

/**
 * Lines 6 to 10 of the score, four bars each, as fixed pictures. A narrow
 * page breaks a line after two bars and then shows the clefs again.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { BREAK, CELL, CLEF, LINE, WORDS } from "./look.ts";

// deno-lint-ignore ban-types -- a picture has no fields
export const Line6 = pattern((_: PatternState<{}>) => ({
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
                d="M28.4 198V171M26 206Q71 212 116 202M122.4 194V167M122.4 167c1 7 9 8 6 17M153.7 190V163M19.6 272V299M144.9 268V295M28.4 350V323M153.7 354V327"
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
                d="M35 198h.1M20 273.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 351.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M22.4 198.9l3.2-1.8M116.4 194.9l3.2-1.8M147.7 190.9l3.2-1.8M147.7 268.9l3.2-1.8M147.7 354.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">coat</span>
          <span style="position:absolute;left:65.6%;top:54%">and</span>
          <span style="position:absolute;left:8.6%;top:92.6%">coat</span>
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
                d="M144.9 38V65M153.7 118V91M28.4 194V167M153.7 194V167M185.1 198V167M151.3 202Q165 212 178.7 206M19.6 268V295M144.9 268V299M176.3 272V299M151.3 260Q165 254 178.7 264M28.4 346V319M153.7 346V319"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 167H185.7M144.3 299H176.9"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M22 31l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M84.7 31l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M22 99l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M84.7 99l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M20 195.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 269.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 347.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 38.9l3.2-1.8M147.7 118.9l3.2-1.8M147.7 194.9l3.2-1.8M179.1 198.9l3.2-1.8M147.7 268.9l3.2-1.8M179.1 272.9l3.2-1.8M147.7 346.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">all,</span>
          <span style="position:absolute;left:65.6%;top:54%">a</span>
          <span style="position:absolute;left:8.6%;top:92.6%">all,</span>
          <span style="position:absolute;left:65.6%;top:92.6%">a</span>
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
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 38V65M134.3 30v17M138.3 29v17M131.3 36.5l10-3M131.3 42.5l10-3M144.9 38V65M28.4 114V87M153.7 114V87M28.4 202V175M26 210Q71 216 116 206M122.4 198V171M122.4 171c1 7 9 8 6 17M153.7 194V167M28.4 276V249M153.7 276V249M19.6 334V361M144.9 338V365"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 39.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 115.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 200h.1M20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 335.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 38.9l3.2-1.8M147.7 114.9l3.2-1.8M22.4 202.9l3.2-1.8M116.4 198.9l3.2-1.8M147.7 194.9l3.2-1.8M147.7 276.9l3.2-1.8M147.7 338.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">wo-</span>
          <span style="position:absolute;left:65.6%;top:54%">man</span>
          <span style="position:absolute;left:8.6%;top:92.6%">wo-</span>
          <span style="position:absolute;left:65.6%;top:92.6%">man</span>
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
                d="M19.6 34V61M144.9 34V61M28.4 114V87M153.7 118V91M28.4 190V163M26 198Q71 208 116 202M122.4 194V167M122.4 167c1 7 9 8 6 17M153.7 198V167M185.1 194V167M151.3 206Q165 212 178.7 202M28.4 276V249M144.9 272V299M19.6 342V369M153.7 358V331"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 167H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 115.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 190h.1M20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 34.9l3.2-1.8M147.7 118.9l3.2-1.8M22.4 190.9l3.2-1.8M116.4 194.9l3.2-1.8M147.7 198.9l3.2-1.8M179.1 194.9l3.2-1.8M147.7 272.9l3.2-1.8M147.7 358.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">holds</span>
          <span style="position:absolute;left:65.6%;top:54%">a</span>
          <span style="position:absolute;left:8.6%;top:92.6%">holds</span>
          <span style="position:absolute;left:65.6%;top:92.6%">a</span>
        </div>
      </div>
    </div>
  ),
}));

// deno-lint-ignore ban-types -- a picture has no fields
export const Line7 = pattern((_: PatternState<{}>) => ({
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
                d="M19.6 38V65M144.9 42V69M28.4 114V87M153.7 118V91M28.4 190V163M153.7 194V167M185.1 198V167M151.3 202Q165 212 178.7 206M19.6 268V295M144.9 268V299M176.3 272V299M151.3 260Q165 254 178.7 264M28.4 346V319M153.7 346V319"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 167H185.7M144.3 299H176.9"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 39.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 115.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 191.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 269.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 347.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 42.9l3.2-1.8M147.7 118.9l3.2-1.8M147.7 194.9l3.2-1.8M179.1 198.9l3.2-1.8M147.7 268.9l3.2-1.8M179.1 272.9l3.2-1.8M147.7 346.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">sun-</span>
          <span style="position:absolute;left:65.6%;top:54%">flow-</span>
          <span style="position:absolute;left:8.6%;top:92.6%">sun-</span>
          <span style="position:absolute;left:65.6%;top:92.6%">flow-</span>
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
                d="M28.4 46V19M153.7 46V19M28.4 122V95M153.7 122V95M28.4 202V175M153.7 198V171M28.4 276V249M153.7 276V249M28.4 362V335M144.9 342V369"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 47.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 123.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 203.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 363.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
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
          <span style="position:absolute;left:8.6%;top:54%">er.</span>
          <span style="position:absolute;left:65.6%;top:54%">The</span>
          <span style="position:absolute;left:8.6%;top:92.6%">er.</span>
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
                d="M28.4 50V23M144.9 42V69M28.4 118V91M26 126Q55.3 132 84.7 122M91.1 114V87M122.4 118V87M88.7 122Q102.3 132 116 126M153.7 122V95M28.4 198V171M153.7 198V171M19.6 272V299M153.7 272V245M185.1 276V245M151.3 280Q165 290 178.7 284M28.4 350V323M144.9 342V369"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M90.5 87H123M153.1 245H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 51.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 273.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 351.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 42.9l3.2-1.8M22.4 118.9l3.2-1.8M85.1 114.9l3.2-1.8M116.4 118.9l3.2-1.8M147.7 122.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 272.9l3.2-1.8M179.1 276.9l3.2-1.8M147.7 342.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">riv-</span>
          <span style="position:absolute;left:65.6%;top:54%">er</span>
          <span style="position:absolute;left:8.6%;top:92.6%">riv-</span>
          <span style="position:absolute;left:65.6%;top:92.6%">er</span>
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
                d="M19.6 38V65M153.7 46V19M28.4 126V99M26 134Q55.3 140 84.7 130M91.1 122V95M122.4 126V95M88.7 130Q102.3 140 116 134M153.7 126V99M28.4 202V175M153.7 202V175M28.4 280V253M153.7 276V249M185.1 280V249M151.3 284Q165 294 178.7 288M19.6 338V365M153.7 354V327"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M90.5 95H123M153.1 249H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 39.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 203.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 281.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 339.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 46.9l3.2-1.8M22.4 126.9l3.2-1.8M85.1 122.9l3.2-1.8M116.4 126.9l3.2-1.8M147.7 126.9l3.2-1.8M147.7 202.9l3.2-1.8M147.7 276.9l3.2-1.8M179.1 280.9l3.2-1.8M147.7 354.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">slides</span>
          <span style="position:absolute;left:65.6%;top:54%">a-</span>
          <span style="position:absolute;left:8.6%;top:92.6%">slides</span>
          <span style="position:absolute;left:65.6%;top:92.6%">a-</span>
        </div>
      </div>
    </div>
  ),
}));

// deno-lint-ignore ban-types -- a picture has no fields
export const Line8 = pattern((_: PatternState<{}>) => ({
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
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M141.3 202h16M172.7 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M19.6 34V61M144.9 42V69M28.4 130V103M26 138Q55.3 144 84.7 134M91.1 126V99M122.4 130V99M88.7 134Q102.3 144 116 138M153.7 130V103M28.4 206V178M153.7 206V175M185.1 202V175M151.3 214Q165 220 178.7 210M28.4 284V257M153.7 280V253M185.1 284V253M151.3 288Q165 298 178.7 292M28.4 350V323M144.9 342V369"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M90.5 99H123M153.1 175H185.7M153.1 253H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 207.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 285.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 351.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 42.9l3.2-1.8M22.4 130.9l3.2-1.8M85.1 126.9l3.2-1.8M116.4 130.9l3.2-1.8M147.7 130.9l3.2-1.8M147.7 206.9l3.2-1.8M179.1 202.9l3.2-1.8M147.7 280.9l3.2-1.8M179.1 284.9l3.2-1.8M147.7 342.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">long</span>
          <span style="position:absolute;left:65.6%;top:54%">the</span>
          <span style="position:absolute;left:8.6%;top:92.6%">long</span>
          <span style="position:absolute;left:65.6%;top:92.6%">the</span>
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
                d="M28.4 46V19M153.7 46V19M28.4 126V99M26 134Q55.3 140 84.7 130M91.1 122V95M122.4 126V95M88.7 130Q102.3 140 116 134M153.7 126V99M9 194v17M13 193v17M6 200.5l10-3M6 206.5l10-3M28.4 202V175M26 210Q71 216 116 206M122.4 198V171M122.4 171c1 7 9 8 6 17M153.7 194V167M28.4 288V261M153.7 276V249M185.1 280V249M151.3 284Q165 294 178.7 288M28.4 354V327M26 362Q71 366 116 354M122.4 346V319M122.4 319c1 7 9 8 6 17M134.3 338v17M138.3 337v17M131.3 344.5l10-3M131.3 350.5l10-3M153.7 346V319"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M90.5 95H123M153.1 249H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 47.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 200h.1M20 289.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 354h.1"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 46.9l3.2-1.8M22.4 126.9l3.2-1.8M85.1 122.9l3.2-1.8M116.4 126.9l3.2-1.8M147.7 126.9l3.2-1.8M22.4 202.9l3.2-1.8M116.4 198.9l3.2-1.8M147.7 194.9l3.2-1.8M147.7 276.9l3.2-1.8M179.1 280.9l3.2-1.8M22.4 354.9l3.2-1.8M116.4 346.9l3.2-1.8M147.7 346.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">wall</span>
          <span style="position:absolute;left:65.6%;top:54%">and</span>
          <span style="position:absolute;left:8.6%;top:92.6%">wall</span>
          <span style="position:absolute;left:65.6%;top:92.6%">and</span>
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
                d="M19.6 42V69M153.7 50V23M28.4 122V95M26 130Q71 140 116 134M122.4 126V99M122.4 99c1 7 9 8 6 17M153.7 130V103M28.4 198V171M153.7 198V171M28.4 284V257M144.9 272V299M19.6 342V369M153.7 350V323"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 43.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 122h.1M20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 285.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 50.9l3.2-1.8M22.4 122.9l3.2-1.8M116.4 126.9l3.2-1.8M147.7 130.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 272.9l3.2-1.8M147.7 350.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">takes</span>
          <span style="position:absolute;left:65.6%;top:54%">no</span>
          <span style="position:absolute;left:8.6%;top:92.6%">takes</span>
          <span style="position:absolute;left:65.6%;top:92.6%">no</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M16 210h16M141.3 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 54V27M153.7 50V23M28.4 130V103M153.7 130V103M28.4 210V178M153.7 206V178M28.4 284V257M153.7 288V261M28.4 354V327M153.7 358V331"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 55.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 131.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 211.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 285.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 355.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 50.9l3.2-1.8M147.7 130.9l3.2-1.8M147.7 206.9l3.2-1.8M147.7 288.9l3.2-1.8M147.7 358.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">no-</span>
          <span style="position:absolute;left:65.6%;top:54%">tice</span>
          <span style="position:absolute;left:8.6%;top:92.6%">no-</span>
          <span style="position:absolute;left:65.6%;top:92.6%">tice</span>
        </div>
      </div>
    </div>
  ),
}));

// deno-lint-ignore ban-types -- a picture has no fields
export const Line9 = pattern((_: PatternState<{}>) => ({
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
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M16 134h16M141.3 134h16M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M16 210h16M141.3 202h16M141.3 210h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 58V31M153.7 58V31M9 126v17M13 125v17M6 132.5l10-3M6 138.5l10-3M28.4 134V107M153.7 134V107M28.4 210V178M153.7 210V178M28.4 288V261M153.7 288V261M28.4 354V327M153.7 354V327"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 59.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 135.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 211.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 289.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 355.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 58.9l3.2-1.8M147.7 134.9l3.2-1.8M147.7 210.9l3.2-1.8M147.7 288.9l3.2-1.8M147.7 354.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">of</span>
          <span style="position:absolute;left:65.6%;top:54%">the</span>
          <span style="position:absolute;left:8.6%;top:92.6%">of</span>
          <span style="position:absolute;left:65.6%;top:92.6%">the</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M16 210h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 62V35M28.4 130V103M28.4 210V178M28.4 284V257M19.6 342V369"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 63.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM147.3 31l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M20 131.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM147.3 99l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M20 211.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM147.3 167l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M20 285.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM147.3 261l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7M20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM147.3 331l5 7c-4 3-4 5 1 9c-6-2-8 3-2 7"
                stroke="#2b2723"
                stroke-width="2.4"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">hour.</span>
          <span style="position:absolute;left:8.6%;top:92.6%">hour.</span>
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
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M16 210h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 46V19M26 54Q122 62 220 54M28.4 130V103M26 138Q122 146 220 138M28.4 210V178M26 218Q122 226 220 218M28.4 284V257M26 292Q122 300 220 292M19.6 342V369M26 350Q122 358 220 350"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 47.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 46h.1M20 131.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 130h.1M20 211.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 208h.1M20 285.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 284h.1M20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 340h.1"
                stroke="#2b2723"
                stroke-width="2.4"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">oo</span>
          <span style="position:absolute;left:8.6%;top:92.6%">oo</span>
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
                d="M19.6 42V69M26 50Q122 58 220 50M0 50Q12 54.8 22 50M28.4 122V95M26 130Q122 138 220 130M0 130Q12 134.8 22 130M28.4 198V171M0 206Q12 210.8 22 206M28.4 284V257M26 292Q122 300 220 292M0 292Q12 296.8 22 292M28.4 350V323M26 358Q122 366 220 358M0 358Q12 362.8 22 358"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 43.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 40h.1M20 123.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 122h.1M20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 198h.1M20 285.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 284h.1M20 351.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 348h.1"
                stroke="#2b2723"
                stroke-width="2.4"
              />
            </g>
          </svg>
        </div>
      </div>
    </div>
  ),
}));

// deno-lint-ignore ban-types -- a picture has no fields
export const Line10 = pattern((_: PatternState<{}>) => ({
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
                d="M19.6 38V65M26 30Q122 22 220 30M0 30Q12 25.2 22 30M28.4 122V95M26 130Q122 138 220 130M0 130Q12 134.8 22 130M28.4 284V257M26 292Q122 300 220 292M0 292Q12 296.8 22 292M28.4 354V327M26 362Q122 370 220 362M0 362Q12 366.8 22 362"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M81.7 172h10"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 39.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 38h.1M20 123.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 122h.1M20 285.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 284h.1M20 355.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 354h.1"
                stroke="#2b2723"
                stroke-width="2.4"
              />
            </g>
          </svg>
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
                d="M19.6 38V65M26 30Q122 22 220 30M0 30Q12 25.2 22 30M28.4 126V99M26 134Q122 142 220 134M0 134Q12 138.8 22 134M28.4 280V253M26 288Q122 296 220 288M0 288Q12 292.8 22 288M28.4 346V319M26 354Q122 362 220 354M0 354Q12 358.8 22 354"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M81.7 172h10"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 39.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 38h.1M20 127.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 124h.1M20 281.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 278h.1M20 347.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 346h.1"
                stroke="#2b2723"
                stroke-width="2.4"
              />
            </g>
          </svg>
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
                d="M19.6 42V69M26 50Q122 58 220 50M0 50Q12 54.8 22 50M28.4 118V91M26 126Q122 134 220 126M0 126Q12 130.8 22 126M19.6 272V299M26 280Q122 288 220 280M0 280Q12 284.8 22 280M19.6 342V369M26 350Q122 358 220 350M0 350Q12 354.8 22 350"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M81.7 172h10"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 43.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 40h.1M20 119.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 116h.1M20 273.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 270h.1M20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 340h.1"
                stroke="#2b2723"
                stroke-width="2.4"
              />
            </g>
          </svg>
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
                d="M19.6 34V61M26 26Q122 18 220 26M0 26Q12 21.2 22 26M19.6 110V137M26 118Q122 126 220 118M0 118Q12 122.8 22 118M19.6 256V283M26 248Q122 240 220 248M0 248Q12 243.2 22 248M19.6 342V369M26 350Q122 358 220 350M0 350Q12 354.8 22 350"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M81.7 172h10"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 32h.1M20 111.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 108h.1M20 257.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 254h.1M20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 340h.1"
                stroke="#2b2723"
                stroke-width="2.4"
              />
            </g>
          </svg>
        </div>
      </div>
    </div>
  ),
}));
