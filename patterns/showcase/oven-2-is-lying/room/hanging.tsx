/** What hangs on the wall and from the ceiling. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** Extractor hood, clock, whiteboard and lamps. */
// deno-lint-ignore ban-types -- The drawing takes no input.
export const Hanging = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 2200 1000" width="100%" height="100%">
      <path d="M640 0H784V152H640Z" fill="#b9c3c3" />
      <path d="M640 40H784M640 96H784" stroke="#97a4a5" stroke-width="6" />
      <path d="M440 150H984L1060 240H364Z" fill="#cdd5d4" />
      <path d="M440 150H984L992 160H432Z" fill="#e4e9e7" />
      <rect x="354" y="238" width="716" height="22" rx="6" fill="#93a1a2" />
      <circle cx="712" cy="198" r="33" fill="#59676a" />
      <path
        d="M712 198C700 178 716 170 728 174C726 186 720 192 712 198ZM712 198C732 192 740 206 736 218C724 216 716 208 712 198ZM712 198C718 218 704 226 692 222C694 210 702 204 712 198ZM712 198C692 204 684 190 688 178C700 180 708 188 712 198Z"
        fill="#aab6b7"
      />
      <circle cx="712" cy="198" r="6" fill="#e4e9e7" />
      <path
        d="M470 214H630M800 214H960"
        stroke="#aebaba"
        stroke-width="8"
        stroke-linecap="round"
      />

      <circle cx="1150" cy="128" r="58" fill="#2b2623" />
      <circle cx="1150" cy="128" r="48" fill="#fffaf0" />
      <path
        d="M1150 86V95M1150 161V170M1108 128H1117M1183 128H1192"
        stroke="#2b2623"
        stroke-width="5"
        stroke-linecap="round"
      />
      <path
        d="M1150 128L1156 154"
        stroke="#2b2623"
        stroke-width="8"
        stroke-linecap="round"
      />
      <path
        d="M1150 128L1130 162"
        stroke="#2b2623"
        stroke-width="5"
        stroke-linecap="round"
      />
      <circle cx="1150" cy="128" r="5" fill="#c4472f" />

      <rect x="1318" y="104" width="424" height="320" rx="10" fill="#8f9c9d" />
      <rect x="1330" y="116" width="400" height="296" rx="4" fill="#fdfefb" />
      <path d="M1330 116H1730V150L1330 210Z" fill="#f3f7f3" />
      <rect x="1430" y="418" width="200" height="14" rx="5" fill="#74827f" />
      <rect x="1446" y="408" width="52" height="11" rx="5" fill="#2d6fae" />
      <rect x="1508" y="408" width="52" height="11" rx="5" fill="#c4472f" />
      <rect x="1578" y="400" width="42" height="19" rx="3" fill="#3d4a4d" />

      <path
        d="M1264 26V150M1860 26V150"
        stroke="#3a332e"
        stroke-width="5"
      />
      <path d="M1220 206Q1226 150 1264 148Q1302 150 1308 206Z" fill="#c4472f" />
      <path d="M1816 206Q1822 150 1860 148Q1898 150 1904 206Z" fill="#c4472f" />
      <path
        d="M1236 206H1292Q1286 226 1264 226Q1242 226 1236 206Z"
        fill="#fff1b8"
      />
      <path
        d="M1832 206H1888Q1882 226 1860 226Q1838 226 1832 206Z"
        fill="#fff1b8"
      />
    </svg>
  ),
}));
