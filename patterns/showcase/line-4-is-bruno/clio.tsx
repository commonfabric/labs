/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The last photograph of the Clio, as a drawing. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

export const ClioPicture = pattern((p: PatternState<{ label: string }>) => ({
  [UI]: (
    <div role="img" aria-label={p.label} style="background-color:#f7c873">
      <svg viewBox="0 0 340 190" width="100%">
        <rect width="340" height="190" fill="#f7c873" />
        <circle cx="250" cy="72" r="30" fill="#fbe9b7" />
        <path
          d="M0 96L58 70L112 92L176 58L246 94L340 66V190H0Z"
          fill="#c98a6b"
        />
        <path d="M0 122L90 100L190 120L340 98V190H0Z" fill="#96604f" />
        <path d="M0 156L340 128V190H0Z" fill="#5b3f3c" />
        <path
          d="M8 171L30 169M52 167L74 165M96 163L118 161M250 152L272 150M294 148L316 146"
          stroke="#e8c9a0"
          stroke-width="2"
        />
        <path
          d="M92 138Q92 122 112 119L132 95Q137 89 146 89H186Q196 89 203 95L226 114Q246 116 247 130V137Q247 141 242 141L96 148Q92 148 92 144Z"
          fill="#f5b800"
        />
        <path d="M122 118L139 98Q142 95 147 95H162V115Z" fill="#33475f" />
        <path d="M168 95H185Q192 95 197 99L214 113L168 115Z" fill="#33475f" />
        <path d="M165 92V143" stroke="#b98900" stroke-width="1.5" />
        <rect x="237" y="119" width="9" height="6" rx="3" fill="#ffffff" />
        <rect x="93" y="124" width="6" height="8" rx="2" fill="#d7263d" />
        <path d="M212 112L250 96" stroke="#f5b800" stroke-width="5" />
        <circle cx="122" cy="146" r="13" fill="#14213d" />
        <circle cx="122" cy="146" r="5" fill="#d3d9e0" />
        <circle cx="216" cy="140" r="13" fill="#14213d" />
        <circle cx="216" cy="140" r="5" fill="#d3d9e0" />
        <path
          d="M262 84Q256 74 264 66M272 82Q266 72 274 62"
          fill="none"
          stroke="#fff6df"
          stroke-width="3"
          stroke-linecap="round"
        />
        <path d="M42 160V122" stroke="#2f2a33" stroke-width="7" />
        <circle cx="42" cy="114" r="7" fill="#2f2a33" />
        <path d="M42 130L60 140" stroke="#2f2a33" stroke-width="4" />
        <path d="M66 158V126" stroke="#2f2a33" stroke-width="7" />
        <circle cx="66" cy="118" r="7" fill="#2f2a33" />
        <circle cx="80" cy="150" r="10" fill="#14213d" />
        <circle cx="80" cy="150" r="4" fill="#d3d9e0" />
      </svg>
    </div>
  ),
}));
