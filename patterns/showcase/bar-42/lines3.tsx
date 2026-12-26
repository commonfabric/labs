/** @jsxImportSource @commonfabric/pattern-language */

/**
 * Lines 11 to 14 of the score, four bars each, as fixed pictures. A narrow
 * page breaks a line after two bars and then shows the clefs again.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { BREAK, CELL, CLEF, LINE, WORDS } from "./look.ts";

// deno-lint-ignore ban-types -- a picture has no fields
export const Line11 = pattern((_: PatternState<{}>) => ({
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
                d="M19.6 34V61M26 26Q86.7 18 147.3 26M0 26Q12 21.2 22 26M144.9 34V61M151.3 26Q184.7 18 220 26M19.6 110V137M26 118Q86.7 126 147.3 118M0 118Q12 122.8 22 118M144.9 110V137M151.3 118Q184.7 126 220 118M19.6 256V283M26 248Q86.7 242 147.3 252M0 248Q12 243.2 22 248M144.9 260V287M151.3 252Q184.7 244 220 252M28.4 350V323M26 358Q86.7 370 147.3 366M0 358Q12 362.8 22 358M153.7 358V331M151.3 366Q184.7 374 220 366"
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
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 111.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 257.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 351.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 34.9l3.2-1.8M147.7 110.9l3.2-1.8M147.7 260.9l3.2-1.8M147.7 358.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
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
                d="M19.6 34V61M0 26Q12 21.2 22 26M144.9 30V57M19.6 110V137M26 118Q71 124 116 114M0 118Q12 122.8 22 118M113.6 106V133M113.6 133c1-7 9-8 6-17M134.3 98v17M138.3 97v17M131.3 104.5l10-3M131.3 110.5l10-3M144.9 106V133M28.4 194V167M153.7 194V167M19.6 256V283M26 248Q71 244 116 256M0 248Q12 243.2 22 248M113.6 264V291M113.6 291c1-7 9-8 6-17M134.3 260v17M138.3 259v17M131.3 266.5l10-3M131.3 272.5l10-3M144.9 268V299M176.3 272V299M151.3 260Q165 254 178.7 264M28.4 350V323M0 358Q12 362.8 22 358M153.7 354V327"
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
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 108h.1M20 195.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 254h.1M20 351.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 30.9l3.2-1.8M22.4 110.9l3.2-1.8M116.4 106.9l3.2-1.8M147.7 106.9l3.2-1.8M147.7 194.9l3.2-1.8M22.4 256.9l3.2-1.8M116.4 264.9l3.2-1.8M147.7 268.9l3.2-1.8M179.1 272.9l3.2-1.8M147.7 354.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">Stay,</span>
          <span style="position:absolute;left:65.6%;top:54%">so</span>
          <span style="position:absolute;left:65.6%;top:92.6%">so</span>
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
                d="M19.6 26V53M144.9 34V61M19.6 102V129M26 94Q71 88 116 98M113.6 106V133M113.6 133c1-7 9-8 6-17M144.9 110V137M28.4 198V171M26 206Q71 212 116 202M122.4 194V167M122.4 167c1 7 9 8 6 17M153.7 190V163M28.4 276V249M26 284Q71 294 116 288M122.4 280V253M122.4 253c1 7 9 8 6 17M153.7 284V257M19.6 342V369M144.9 342V369"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 27.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 100h.1M35 198h.1M35 276h.1M20 343.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 34.9l3.2-1.8M22.4 102.9l3.2-1.8M116.4 106.9l3.2-1.8M147.7 110.9l3.2-1.8M22.4 198.9l3.2-1.8M116.4 194.9l3.2-1.8M147.7 190.9l3.2-1.8M22.4 276.9l3.2-1.8M116.4 280.9l3.2-1.8M147.7 284.9l3.2-1.8M147.7 342.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">stay</span>
          <span style="position:absolute;left:65.6%;top:54%">a-</span>
          <span style="position:absolute;left:8.6%;top:92.6%">stay</span>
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
                d="M19.6 38V65M144.9 38V65M28.4 114V87M153.7 118V91M28.4 190V163M153.7 194V167M28.4 284V257M153.7 280V253M28.4 354V327M144.9 338V365"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 39.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 115.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 191.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 285.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 355.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 38.9l3.2-1.8M147.7 118.9l3.2-1.8M147.7 194.9l3.2-1.8M147.7 280.9l3.2-1.8M147.7 338.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">wake,</span>
          <span style="position:absolute;left:65.6%;top:54%">one</span>
          <span style="position:absolute;left:8.6%;top:92.6%">wake,</span>
          <span style="position:absolute;left:65.6%;top:92.6%">one</span>
        </div>
      </div>
    </div>
  ),
}));

// deno-lint-ignore ban-types -- a picture has no fields
export const Line12 = pattern((_: PatternState<{}>) => ({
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
                d="M19.6 42V69M144.9 42V69M28.4 118V91M26 126Q71 136 116 130M122.4 122V95M122.4 95c1 7 9 8 6 17M153.7 126V99M28.4 198V171M153.7 198V171M28.4 280V253M153.7 280V253M185.1 284V253M151.3 288Q165 298 178.7 292M28.4 358V331M153.7 358V331"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 253H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 43.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 116h.1M20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 281.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 359.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 42.9l3.2-1.8M22.4 118.9l3.2-1.8M116.4 122.9l3.2-1.8M147.7 126.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 280.9l3.2-1.8M179.1 284.9l3.2-1.8M147.7 358.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">sta-</span>
          <span style="position:absolute;left:65.6%;top:54%">tion</span>
          <span style="position:absolute;left:8.6%;top:92.6%">sta-</span>
          <span style="position:absolute;left:65.6%;top:92.6%">tion</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M172.7 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 46V19M153.7 46V19M28.4 126V99M134.3 114v17M138.3 113v17M131.3 120.5l10-3M131.3 126.5l10-3M153.7 122V95M185.1 126V95M151.3 130Q165 140 178.7 134M9 194v17M13 193v17M6 200.5l10-3M6 206.5l10-3M28.4 202V175M153.7 198V171M185.1 202V171M151.3 206Q165 216 178.7 210M28.4 288V261M153.7 276V249M28.4 354V327M134.3 326v17M138.3 325v17M131.3 332.5l10-3M131.3 338.5l10-3M144.9 334V361"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 95H185.7M153.1 171H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 47.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 127.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 203.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 289.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 355.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 46.9l3.2-1.8M147.7 122.9l3.2-1.8M179.1 126.9l3.2-1.8M147.7 198.9l3.2-1.8M179.1 202.9l3.2-1.8M147.7 276.9l3.2-1.8M147.7 334.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">more,</span>
          <span style="position:absolute;left:65.6%;top:54%">and</span>
          <span style="position:absolute;left:8.6%;top:92.6%">more,</span>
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
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M110 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M8.5 31v15l5-1.6M13.5 53v-15l-5 1.6M19.6 42V69M153.7 46V19M28.4 130V103M26 138Q71 144 116 134M122.4 126V99M122.4 99c1 7 9 8 6 17M134.3 114v17M138.3 113v17M131.3 120.5l10-3M131.3 126.5l10-3M153.7 122V95M8.5 195v15l5-1.6M13.5 217v-15l-5 1.6M28.4 206V178M26 214Q71 220 116 210M103 194v17M107 193v17M100 200.5l10-3M100 206.5l10-3M122.4 202V175M122.4 175c1 7 9 8 6 17M153.7 198V171M28.4 280V253M153.7 276V249M19.6 330V357M134.3 326v17M138.3 325v17M131.3 332.5l10-3M131.3 338.5l10-3M144.9 334V361"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 43.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 130h.1M35 206h.1M20 281.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 331.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 46.9l3.2-1.8M22.4 130.9l3.2-1.8M116.4 126.9l3.2-1.8M147.7 122.9l3.2-1.8M22.4 206.9l3.2-1.8M116.4 202.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 276.9l3.2-1.8M147.7 334.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">keep</span>
          <span style="position:absolute;left:65.6%;top:54%">your</span>
          <span style="position:absolute;left:8.6%;top:92.6%">keep</span>
          <span style="position:absolute;left:65.6%;top:92.6%">your</span>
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
                d="M28.4 50V23M153.7 46V19M28.4 118V91M26 126Q71 136 116 130M103 114v17M107 113v17M100 120.5l10-3M100 126.5l10-3M122.4 122V95M122.4 95c1 7 9 8 6 17M153.7 126V99M28.4 194V167M153.7 194V167M8.5 261v15l5-1.6M13.5 283v-15l-5 1.6M19.6 272V299M153.7 276V249M185.1 280V249M151.3 284Q165 294 178.7 288M19.6 338V365M134.3 338v17M138.3 337v17M131.3 344.5l10-3M131.3 350.5l10-3M153.7 346V319"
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
                d="M20 51.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 116h.1M20 195.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 273.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 339.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 46.9l3.2-1.8M22.4 118.9l3.2-1.8M116.4 122.9l3.2-1.8M147.7 126.9l3.2-1.8M147.7 194.9l3.2-1.8M147.7 276.9l3.2-1.8M179.1 280.9l3.2-1.8M147.7 346.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">win-</span>
          <span style="position:absolute;left:65.6%;top:54%">dow</span>
          <span style="position:absolute;left:8.6%;top:92.6%">win-</span>
          <span style="position:absolute;left:65.6%;top:92.6%">dow</span>
        </div>
      </div>
    </div>
  ),
}));

// deno-lint-ignore ban-types -- a picture has no fields
export const Line13 = pattern((_: PatternState<{}>) => ({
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
                d="M19.6 34V61M133.8 31v15l5-1.6M138.8 53v-15l-5 1.6M144.9 42V69M9 114v17M13 113v17M6 120.5l10-3M6 126.5l10-3M28.4 122V95M133.8 99v15l5-1.6M138.8 121v-15l-5 1.6M144.9 110V137M28.4 198V171M153.7 198V171M9 276v17M13 275v17M6 282.5l10-3M6 288.5l10-3M28.4 284V257M153.7 280V253M185.1 284V253M151.3 288Q165 298 178.7 292M8.5 339v15l5-1.6M13.5 361v-15l-5 1.6M28.4 350V323M153.7 358V331"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 253H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 123.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 285.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 351.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 42.9l3.2-1.8M147.7 110.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 280.9l3.2-1.8M179.1 284.9l3.2-1.8M147.7 358.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">full</span>
          <span style="position:absolute;left:65.6%;top:54%">of</span>
          <span style="position:absolute;left:8.6%;top:92.6%">full</span>
          <span style="position:absolute;left:65.6%;top:92.6%">of</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M16 210h16M110 202h16M141.3 202h16M172.7 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M9 30v17M13 29v17M6 36.5l10-3M6 42.5l10-3M19.6 38V65M26 30Q71 20 116 26M113.6 34V61M113.6 61c1-7 9-8 6-17M144.9 30V57M28.4 114V87M153.7 114V87M28.4 210V178M26 218Q71 224 116 214M102.5 195v15l5-1.6M107.5 217v-15l-5 1.6M122.4 206V178M122.4 178c1 7 9 8 6 17M134.3 194v17M138.3 193v17M131.3 200.5l10-3M131.3 206.5l10-3M153.7 202V175M185.1 206V175M151.3 210Q165 220 178.7 214M28.4 288V261M153.7 288V261M28.4 354V327M153.7 358V331"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 175H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M35 38h.1M20 115.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 208h.1M20 289.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 355.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M22.4 38.9l3.2-1.8M116.4 34.9l3.2-1.8M147.7 30.9l3.2-1.8M147.7 114.9l3.2-1.8M22.4 210.9l3.2-1.8M116.4 206.9l3.2-1.8M147.7 202.9l3.2-1.8M179.1 206.9l3.2-1.8M147.7 288.9l3.2-1.8M147.7 358.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">light,</span>
          <span style="position:absolute;left:65.6%;top:54%">and</span>
          <span style="position:absolute;left:8.6%;top:92.6%">light,</span>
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
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M16 202h16M16 210h16M141.3 202h16M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M9 18v17M13 17v17M6 24.5l10-3M6 30.5l10-3M19.6 26V53M144.9 34V61M28.4 114V87M26 122Q71 132 116 126M122.4 118V91M122.4 91c1 7 9 8 6 17M134.3 114v17M138.3 113v17M131.3 120.5l10-3M131.3 126.5l10-3M153.7 122V95M28.4 210V178M133.8 195v15l5-1.6M138.8 217v-15l-5 1.6M153.7 206V178M28.4 292V265M153.7 292V265M9 354v17M13 353v17M6 360.5l10-3M6 366.5l10-3M28.4 362V335M133.8 339v15l5-1.6M138.8 361v-15l-5 1.6M153.7 350V323"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 27.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 114h.1M20 211.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 293.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 363.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 34.9l3.2-1.8M22.4 114.9l3.2-1.8M116.4 118.9l3.2-1.8M147.7 122.9l3.2-1.8M147.7 206.9l3.2-1.8M147.7 292.9l3.2-1.8M147.7 350.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">we</span>
          <span style="position:absolute;left:65.6%;top:54%">will</span>
          <span style="position:absolute;left:8.6%;top:92.6%">we</span>
          <span style="position:absolute;left:65.6%;top:92.6%">will</span>
        </div>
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
                d="M19.6 34V61M133.8 31v15l5-1.6M138.8 53v-15l-5 1.6M144.9 42V69M28.4 118V91M153.7 118V91M8.5 195v15l5-1.6M13.5 217v-15l-5 1.6M28.4 206V178M153.7 206V175M185.1 202V175M151.3 214Q165 220 178.7 210M165.7 194v17M169.7 193v17M162.7 200.5l10-3M162.7 206.5l10-3M28.4 292V265M153.7 288V261M28.4 358V331M153.7 358V331"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 175H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 119.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 207.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 293.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 359.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 42.9l3.2-1.8M147.7 118.9l3.2-1.8M147.7 206.9l3.2-1.8M179.1 202.9l3.2-1.8M147.7 288.9l3.2-1.8M147.7 358.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">sing</span>
          <span style="position:absolute;left:65.6%;top:54%">you</span>
          <span style="position:absolute;left:8.6%;top:92.6%">sing</span>
          <span style="position:absolute;left:65.6%;top:92.6%">you</span>
        </div>
      </div>
    </div>
  ),
}));

// deno-lint-ignore ban-types -- a picture has no fields
export const Line14 = pattern((_: PatternState<{}>) => ({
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
                d="M28.4 46V19M134.3 30v17M138.3 29v17M131.3 36.5l10-3M131.3 42.5l10-3M144.9 38V65M9 114v17M13 113v17M6 120.5l10-3M6 126.5l10-3M28.4 122V95M153.7 118V91M28.4 198V171M153.7 194V167M9 276v17M13 275v17M6 282.5l10-3M6 288.5l10-3M28.4 284V257M26 292Q71 298 116 288M122.4 280V253M122.4 253c1 7 9 8 6 17M153.7 276V249M28.4 354V327M153.7 354V327"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 47.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 123.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 284h.1M20 355.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 38.9l3.2-1.8M147.7 118.9l3.2-1.8M147.7 194.9l3.2-1.8M22.4 284.9l3.2-1.8M116.4 280.9l3.2-1.8M147.7 276.9l3.2-1.8M147.7 354.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">to</span>
          <span style="position:absolute;left:65.6%;top:54%">your</span>
          <span style="position:absolute;left:8.6%;top:92.6%">to</span>
          <span style="position:absolute;left:65.6%;top:92.6%">your</span>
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
                d="M19.6 34V61M144.9 34V61M9 114v17M13 113v17M6 120.5l10-3M6 126.5l10-3M28.4 122V95M153.7 118V91M28.4 198V171M153.7 198V171M28.4 276V249M153.7 280V253M19.6 342V369M26 350Q71 362 116 358M102.5 339v15l5-1.6M107.5 361v-15l-5 1.6M122.4 350V323M122.4 323c1 7 9 8 6 17M134.3 336v18c5-3 8-8 5-10c-2-1-4 0-5 2M153.7 350V323"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 123.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 340h.1"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 34.9l3.2-1.8M147.7 118.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 280.9l3.2-1.8M22.4 342.9l3.2-1.8M116.4 350.9l3.2-1.8M147.7 350.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">door.</span>
          <span style="position:absolute;left:65.6%;top:54%">Good</span>
          <span style="position:absolute;left:8.6%;top:92.6%">door.</span>
          <span style="position:absolute;left:65.6%;top:92.6%">Good</span>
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
                d="M19.6 34V61M144.9 42V69M9 114v17M13 113v17M6 120.5l10-3M6 126.5l10-3M28.4 122V95M153.7 118V91M28.4 198V171M153.7 198V171M28.4 276V249M153.7 272V245M185.1 280V245M151.3 280Q165 292 178.7 288M28.4 354V327M153.7 358V331"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M153.1 245H185.7"
                stroke="#2b2723"
                stroke-width="4"
                stroke-linecap="butt"
              />
              <path
                d="M20 35.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 123.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 277.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM20 355.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8z"
                stroke="#2b2723"
                stroke-width="2.4"
              />
              <path
                d="M147.7 42.9l3.2-1.8M147.7 118.9l3.2-1.8M147.7 198.9l3.2-1.8M147.7 272.9l3.2-1.8M179.1 280.9l3.2-1.8M147.7 358.9l3.2-1.8"
                stroke="#2b2723"
                stroke-width="7"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">night,</span>
          <span style="position:absolute;left:65.6%;top:54%">good</span>
          <span style="position:absolute;left:8.6%;top:92.6%">night,</span>
          <span style="position:absolute;left:65.6%;top:92.6%">good</span>
        </div>
      </div>
      <div style={CELL}>
        <div style={WORDS}>
          <svg viewBox="0 0 220 404" width="100%">
            <g fill="none" stroke-linecap="round" stroke-linejoin="round">
              <path
                d="M0 26h220M0 34h220M0 42h220M0 50h220M0 58h220M219.5 26v32M215 26v32M0 94h220M0 102h220M0 110h220M0 118h220M0 126h220M219.5 94v32M215 94v32M0 162h220M0 170h220M0 178h220M0 186h220M0 194h220M219.5 162v32M215 162v32M0 256h220M0 264h220M0 272h220M0 280h220M0 288h220M219.5 256v32M215 256v32M0 326h220M0 334h220M0 342h220M0 350h220M0 358h220M219.5 326v32M215 326v32M16 366h16"
                stroke="#8d857a"
                stroke-width="0.9"
              />
              <path
                d="M28.4 46V19M9 114v17M13 113v17M6 120.5l10-3M6 126.5l10-3M28.4 122V95M28.4 198V171M9 276v17M13 275v17M6 282.5l10-3M6 288.5l10-3M28.4 284V257M28.4 370V342"
                stroke="#2b2723"
                stroke-width="1.3"
              />
              <path
                d="M20 47.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 46h.1M20 123.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 122h.1M20 199.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 198h.1M20 285.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 284h.1M20 371.4a4.3 2.7-25 1 1 8-2.8a4.3 2.7-25 1 1-8 2.8zM35 370h.1"
                stroke="#2b2723"
                stroke-width="2.4"
              />
            </g>
          </svg>
          <span style="position:absolute;left:8.6%;top:54%">night.</span>
          <span style="position:absolute;left:8.6%;top:92.6%">night.</span>
        </div>
      </div>
    </div>
  ),
}));
