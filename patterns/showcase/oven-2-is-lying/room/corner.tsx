/** Bread trolley on the left, mixer and walk-in cold room on the right. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** Both ends of the room. */
// deno-lint-ignore ban-types -- The drawing takes no input.
export const Corners = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 2200 1000" width="100%" height="100%">
      <path d="M52 878H322L346 906H30Z" fill="#7d3f26" opacity="0.5" />
      <path
        d="M66 452H308M66 452V868M308 452V868"
        fill="none"
        stroke="#7f8d8e"
        stroke-width="13"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
      <path
        d="M96 536Q94 496 128 494Q164 496 162 536Z M166 536Q164 498 198 494Q234 498 232 536Z M236 536Q236 500 264 496Q294 500 292 536Z"
        fill="#b9692c"
      />
      <path
        d="M112 512L130 500M118 526L144 508M182 512L200 500M190 526L216 508M250 514L266 502M256 528L282 512"
        stroke="#f0cf97"
        stroke-width="6"
        stroke-linecap="round"
      />
      <path
        d="M84 630Q82 600 108 598Q134 600 132 630Z M134 630Q132 602 158 600Q184 602 182 630Z M186 630Q184 600 210 598Q236 600 234 630Z M238 630Q236 602 262 600Q290 602 288 630Z"
        fill="#d58f43"
      />
      <path
        d="M94 616Q108 604 122 616M144 618Q158 606 172 618M196 616Q210 604 224 616M248 618Q262 606 276 618"
        fill="none"
        stroke="#f7dba6"
        stroke-width="5"
        stroke-linecap="round"
      />
      <path
        d="M88 724Q86 676 142 674Q198 676 196 724Z M198 724Q196 680 246 676Q292 680 290 724Z"
        fill="#8f4a22"
      />
      <path
        d="M112 704H172M118 692H166M216 706H272M222 694H266"
        stroke="#d59a5b"
        stroke-width="6"
        stroke-linecap="round"
      />
      <path
        d="M90 818Q98 786 130 792Q140 770 168 786Q196 768 212 790Q246 780 256 798Q286 796 288 818Z"
        fill="#e2b271"
      />
      <path
        d="M66 540H308M66 634H308M66 728H308M66 822H308"
        stroke="#a7b3b3"
        stroke-width="11"
      />
      <circle cx="78" cy="882" r="14" fill="#2b2623" />
      <circle cx="296" cy="882" r="14" fill="#2b2623" />
      <circle cx="78" cy="882" r="5" fill="#a7b3b3" />
      <circle cx="296" cy="882" r="5" fill="#a7b3b3" />
      <path
        d="M306 470Q326 462 330 486"
        fill="none"
        stroke="#7a5230"
        stroke-width="5"
        stroke-linecap="round"
      />
      <path d="M300 486H360L366 578H296Z" fill="#d9bf95" />
      <path
        d="M300 486L308 496L316 486L324 496L332 486L340 496L348 486L354 496L360 486Z"
        fill="#c3a272"
      />
      <path
        d="M318 520Q320 510 332 510Q346 512 344 524Q342 536 318 556H346"
        fill="none"
        stroke="#6b452e"
        stroke-width="6"
        stroke-linecap="round"
        stroke-linejoin="round"
      />

      <path d="M1828 884H2010L2040 912H1806Z" fill="#7d3f26" opacity="0.5" />
      <path
        d="M1836 846H2004V884Q2004 890 1998 890H1842Q1836 890 1836 884Z"
        fill="#8e2f1f"
      />
      <path d="M1958 520H2004V850H1952Z" fill="#c4472f" />
      <path d="M1988 520H2004V850H1988Z" fill="#a3391f" />
      <path
        d="M1830 498Q1830 456 1872 454H1980Q2008 456 2008 486V544H1958L1940 556H1846Q1830 552 1830 534Z"
        fill="#d8573c"
      />
      <path d="M1830 512H2008" stroke="#a3391f" stroke-width="5" />
      <path
        d="M1846 470Q1860 462 1880 462H1940"
        stroke="#f0907a"
        stroke-width="7"
        stroke-linecap="round"
        fill="none"
      />
      <circle cx="1976" cy="586" r="13" fill="#fffaf0" />
      <path d="M1976 586L1982 578" stroke="#2b2623" stroke-width="4" />
      <circle cx="1976" cy="626" r="12" fill="#3f8f5c" />
      <circle cx="1976" cy="662" r="12" fill="#2b2623" />
      <rect x="1872" y="556" width="34" height="34" fill="#93a1a2" />
      <path
        d="M1889 590V640Q1862 652 1872 690"
        fill="none"
        stroke="#93a1a2"
        stroke-width="12"
        stroke-linecap="round"
      />
      <path
        d="M1812 646H1952Q1952 780 1916 806H1848Q1812 780 1812 646Z"
        fill="#c9d3d1"
      />
      <path d="M1812 646H1952V664H1812Z" fill="#e8eeec" />
      <path
        d="M1826 680Q1828 756 1852 792"
        fill="none"
        stroke="#f7faf8"
        stroke-width="8"
        stroke-linecap="round"
      />
      <path d="M1908 724Q1924 730 1920 748Q1906 752 1900 740Z" fill="#a3b0b0" />
      <path d="M1846 806H1918L1928 846H1836Z" fill="#93a1a2" />

      <rect x="2040" y="232" width="160" height="590" fill="#90a3a8" />
      <rect x="2054" y="246" width="146" height="566" rx="6" fill="#dfe9ea" />
      <rect x="2070" y="264" width="130" height="530" rx="4" fill="#cddbdd" />
      <path d="M2070 264H2200V320L2070 420Z" fill="#dce8e9" />
      <rect x="2054" y="486" width="34" height="96" rx="8" fill="#6d7d81" />
      <path d="M2070 514H2140Q2152 516 2150 530H2070Z" fill="#3d4a4d" />
      <rect x="2104" y="296" width="76" height="52" rx="6" fill="#2b3638" />
      <path
        d="M2122 308H2138V322H2126M2138 322V336H2122M2154 308H2162V316H2154V308"
        fill="none"
        stroke="#8fd6f2"
        stroke-width="4"
        stroke-linejoin="round"
      />
      <path
        d="M2054 806Q2070 780 2084 806Q2098 770 2114 806Q2130 786 2142 806Q2160 776 2176 806Q2188 790 2200 804V822H2054Z"
        fill="#f7fcfd"
      />
      <path
        d="M2126 420V468M2105 432L2147 456M2147 432L2105 456"
        stroke="#7fb3c8"
        stroke-width="6"
        stroke-linecap="round"
      />
      <path
        d="M2004 296H2026V306"
        fill="none"
        stroke="#3a332e"
        stroke-width="6"
        stroke-linecap="round"
      />
      <path
        d="M2010 330Q2024 298 2038 330"
        fill="none"
        stroke="#3a332e"
        stroke-width="5"
      />
      <rect x="2008" y="330" width="32" height="12" rx="4" fill="#2f6f69" />
      <rect x="2011" y="342" width="26" height="38" rx="5" fill="#ffe08a" />
      <path d="M2018 346V376M2030 346V376" stroke="#c99a2f" stroke-width="3" />
      <rect x="2006" y="380" width="36" height="15" rx="4" fill="#2f6f69" />
      <rect x="2012" y="430" width="22" height="34" rx="4" fill="#fffaf0" />
      <rect x="2019" y="438" width="8" height="16" rx="3" fill="#2b2623" />
    </svg>
  ),
}));
