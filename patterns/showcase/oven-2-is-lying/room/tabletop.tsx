/** What stands on the long table. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** The scale, the dough and the starter named Renate. */
// deno-lint-ignore ban-types -- The drawing takes no input.
export const Tabletop = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 2200 1000" width="100%" height="100%">
      <path
        d="M1322 644H1424V630Q1424 622 1416 622H1330Q1322 622 1322 630Z"
        fill="#4b7d7a"
      />
      <path d="M1336 622L1346 594H1400L1410 622Z" fill="#6fa3a0" />
      <rect x="1348" y="600" width="50" height="17" rx="3" fill="#dff3d0" />
      <path
        d="M1384 604V613M1380 608.5H1388"
        stroke="#3a5a2d"
        stroke-width="3"
        stroke-linecap="round"
      />
      <path
        d="M1392 604L1389 610H1395M1394 607V614"
        fill="none"
        stroke="#3a5a2d"
        stroke-width="2.5"
      />
      <path d="M1318 590H1428L1418 598H1328Z" fill="#c9d3d1" />
      <path
        d="M1338 590Q1340 566 1372 564Q1408 566 1410 590Z"
        fill="#f8ead0"
      />

      <path
        d="M1452 644Q1456 606 1500 602Q1548 600 1556 644Z"
        fill="#f8ead0"
      />
      <path
        d="M1470 632Q1490 614 1514 616"
        fill="none"
        stroke="#e2cda4"
        stroke-width="5"
        stroke-linecap="round"
      />
      <path
        d="M1438 644H1600Q1580 634 1560 640Q1520 630 1500 640Q1470 632 1438 644Z"
        fill="#ffffff"
      />
      <rect x="1584" y="622" width="76" height="22" rx="11" fill="#d9a466" />
      <path
        d="M1572 633H1586M1658 633H1674"
        stroke="#8a5d3d"
        stroke-width="10"
        stroke-linecap="round"
      />

      <rect x="1706" y="540" width="78" height="104" rx="12" fill="#dcebe6" />
      <path
        d="M1712 580Q1744 566 1778 580V628Q1778 638 1768 638H1722Q1712 638 1712 628Z"
        fill="#ecd3a0"
      />
      <g fill="#fdf3da">
        <circle cx="1726" cy="592" r="5" />
        <circle cx="1746" cy="586" r="7" />
        <circle cx="1766" cy="594" r="5" />
        <circle cx="1734" cy="624" r="4" />
        <circle cx="1762" cy="626" r="5" />
      </g>
      <path d="M1700 546Q1704 520 1745 518Q1786 520 1790 546Z" fill="#c4472f" />
      <path d="M1702 546H1788" stroke="#fbf3e2" stroke-width="6" />
      <path d="M1706 600H1784" stroke="#2d6fae" stroke-width="5" />
      <rect x="1716" y="604" width="58" height="22" rx="3" fill="#fffaf0" />
      <path
        d="M1721 621V609H1725Q1728 612 1725 615H1721M1725 615L1728 621M1737 609H1732V621H1737M1732 615H1736M1741 621V609L1747 621V609M1751 621L1754 609L1757 621M1752 617H1756M1759 609H1765M1762 609V621M1772 609H1768V621H1772M1768 615H1771"
        fill="none"
        stroke="#2b2623"
        stroke-width="2"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </svg>
  ),
}));
