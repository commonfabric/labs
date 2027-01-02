/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Drawings that stand in for the photos that nobody has added yet. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import type { Scene } from "./album.ts";

/** A lake in the morning, a mountain trail, or a camp fire at night. */
export const Drawing = pattern((s: PatternState<{ scene: Scene }>) => ({
  [UI]: (
    <svg viewBox="0 0 400 300" width="100%" height="100%" aria-hidden="true">
      {s.scene === "lake" && (
        <g>
          <rect x="0" y="0" width="400" height="300" fill="#f3d9c0" />
          <circle cx="270" cy="112" r="34" fill="#fff4dc" />
          <path
            d="M0 160 L70 96 L130 146 L210 74 L300 150 L350 118 L400 154 V190 H0 Z"
            fill="#8fa6ad"
          />
          <rect x="0" y="168" width="400" height="132" fill="#6f97a3" />
          <path
            d="M0 168 H400 V186 C300 178 220 200 120 188 C70 182 30 190 0 186 Z"
            fill="#dfe5e2"
            opacity="0.7"
          />
          <path d="M120 236 H214 L198 256 H138 Z" fill="#5a3a28" />
          <path d="M166 236 V196 L196 232 Z" fill="#fbf3e6" />
        </g>
      )}
      {s.scene === "trail" && (
        <g>
          <rect x="0" y="0" width="400" height="300" fill="#bfe0ee" />
          <path d="M40 300 L210 48 L390 300 Z" fill="#7d8f74" />
          <path
            d="M210 48 L244 96 L222 88 L206 104 L190 86 L176 98 Z"
            fill="#ffffff"
          />
          <path d="M0 300 C90 210 170 250 400 232 V300 Z" fill="#4f7a4a" />
          <path
            d="M130 300 C190 272 250 268 226 244 C204 222 160 226 186 196 C204 176 232 178 214 150"
            fill="none"
            stroke="#f2e2b8"
            stroke-width="8"
            stroke-linecap="round"
          />
          <path d="M214 150 V112 L242 122 L214 132" fill="#c8472f" />
        </g>
      )}
      {s.scene === "fire" && (
        <g>
          <rect x="0" y="0" width="400" height="300" fill="#1f2b46" />
          <circle cx="86" cy="58" r="3" fill="#ffffff" />
          <circle cx="160" cy="34" r="2" fill="#ffffff" />
          <circle cx="250" cy="70" r="2.5" fill="#ffffff" />
          <circle cx="330" cy="40" r="3" fill="#ffffff" />
          <path d="M0 236 H400 V300 H0 Z" fill="#131b2e" />
          <path d="M36 240 L96 130 L156 240 Z" fill="#d98b3f" />
          <path d="M84 240 L96 176 L110 240 Z" fill="#7a4317" />
          <circle cx="280" cy="212" r="62" fill="#f2a33c" opacity="0.25" />
          <path
            d="M280 148 C318 190 312 236 280 240 C248 236 244 196 280 148 Z"
            fill="#f2a33c"
          />
          <path
            d="M281 188 C300 210 296 236 280 238 C264 236 264 214 281 188 Z"
            fill="#ffe08a"
          />
          <path
            d="M238 246 L322 232 M238 232 L322 246"
            fill="none"
            stroke="#7a4317"
            stroke-width="9"
            stroke-linecap="round"
          />
        </g>
      )}
    </svg>
  ),
}));
