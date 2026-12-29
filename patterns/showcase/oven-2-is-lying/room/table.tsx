/** The long table without the things on it. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** The table, its drawer and the sacks below it. */
// deno-lint-ignore ban-types -- The drawing takes no input.
export const Table = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 2200 1000" width="100%" height="100%">
      <path d="M1318 892H1800L1830 922H1290Z" fill="#7d3f26" opacity="0.5" />
      <path
        d="M1346 700H1376V900H1346Z M1744 700H1774V900H1744Z"
        fill="#8a5d3d"
      />
      <path
        d="M1346 700H1356V900H1346Z M1744 700H1754V900H1744Z"
        fill="#a97a50"
      />
      <rect x="1360" y="832" width="400" height="16" rx="3" fill="#a97a50" />
      <path
        d="M1384 832Q1372 786 1392 762Q1386 746 1398 744H1448Q1460 746 1454 762Q1476 786 1464 832Z"
        fill="#efe3cb"
      />
      <path
        d="M1396 760H1450M1404 784V818M1426 778V820M1446 784V816"
        stroke="#cdb991"
        stroke-width="5"
        stroke-linecap="round"
      />
      <path
        d="M1480 832Q1470 790 1488 770Q1482 754 1494 752H1540Q1552 754 1546 770Q1566 792 1556 832Z"
        fill="#e4d3b2"
      />
      <path
        d="M1492 768H1542M1504 800H1534M1504 814H1534"
        stroke="#bfa678"
        stroke-width="5"
        stroke-linecap="round"
      />
      <rect x="1584" y="768" width="66" height="64" rx="8" fill="#6fa3a0" />
      <rect x="1578" y="758" width="78" height="16" rx="6" fill="#4b7d7a" />
      <rect x="1672" y="780" width="62" height="52" rx="8" fill="#c9854f" />
      <rect x="1666" y="770" width="74" height="16" rx="6" fill="#9a5f33" />

      <rect x="1306" y="644" width="508" height="30" rx="6" fill="#dcae77" />
      <rect x="1306" y="664" width="508" height="12" fill="#b98652" />
      <rect x="1330" y="676" width="460" height="54" fill="#b98652" />
      <rect x="1492" y="682" width="152" height="46" rx="4" fill="#cf9d67" />
      <path d="M1488 734H1650L1642 746H1496Z" fill="#7a5230" />
      <rect x="1486" y="690" width="164" height="46" rx="4" fill="#dcae77" />
      <circle cx="1568" cy="712" r="9" fill="#7a5230" />
      <path
        d="M1510 690L1524 670M1536 690V664M1604 690L1618 672"
        stroke="#93a1a2"
        stroke-width="7"
        stroke-linecap="round"
      />
    </svg>
  ),
}));
