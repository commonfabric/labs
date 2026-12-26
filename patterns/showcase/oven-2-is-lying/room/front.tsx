/** The floor in front of everything, and the light of the two lamps. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** Flour, footprints, a wet patch and its sign, and lamplight. */
// deno-lint-ignore ban-types -- The drawing takes no input.
export const Front = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 2200 1000" width="100%" height="100%">
      <path d="M1236 226H1292L1420 712H1108Z" fill="#fff1b8" opacity="0.14" />
      <path d="M1832 226H1888L2016 712H1704Z" fill="#fff1b8" opacity="0.14" />
      <path d="M396 832H668L760 1000H300Z" fill="#ffb347" opacity="0.14" />
      <path d="M762 832H1034L1130 1000H670Z" fill="#ffb347" opacity="0.14" />
      <path
        d="M1330 952Q1356 930 1424 934Q1500 918 1570 936Q1660 930 1680 950Q1684 968 1600 970Q1500 982 1410 970Q1322 972 1330 952Z"
        fill="#fff6e4"
        opacity="0.55"
      />
      <path
        d="M1210 936Q1208 927 1224 927Q1240 928 1248 931V941Q1238 944 1224 944Q1208 944 1210 936Z M1254 931H1264Q1272 936 1264 942H1254Z M1128 904Q1126 895 1142 895Q1158 896 1166 899V909Q1156 912 1142 912Q1126 912 1128 904Z M1172 899H1182Q1190 904 1182 910H1172Z M1040 940Q1038 931 1054 931Q1070 932 1078 935V945Q1068 948 1054 948Q1038 948 1040 940Z M1084 935H1094Q1102 940 1094 946H1084Z M956 902Q954 893 970 893Q986 894 994 897V907Q984 910 970 910Q954 910 956 902Z M1000 897H1010Q1018 902 1010 908H1000Z M872 936Q870 927 886 927Q902 928 910 931V941Q900 944 886 944Q870 944 872 936Z M916 931H926Q934 936 926 942H916Z M796 900Q794 891 810 891Q826 892 834 895V905Q824 908 810 908Q794 908 796 900Z M840 895H850Q858 900 850 906H840Z"
        fill="#fff6e4"
        opacity="0.5"
      />
      <path
        d="M1884 952Q1910 926 1980 930Q2060 918 2110 940Q2170 958 2100 974Q2010 990 1930 978Q1866 974 1884 952Z"
        fill="#a9d5e3"
        opacity="0.75"
      />
      <path
        d="M1916 954Q1960 940 2010 948"
        fill="none"
        stroke="#ffffff"
        stroke-width="6"
        stroke-linecap="round"
        opacity="0.8"
      />
      <path d="M2052 838L2080 838L2110 958H2086Z" fill="#c99a18" />
      <path d="M2046 838H2076L2094 962H2012Z" fill="#ffd23f" />
      <path
        d="M2056 866L2050 896L2038 920M2050 896L2064 922M2052 878L2068 888"
        fill="none"
        stroke="#2b2623"
        stroke-width="6"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
      <circle cx="2057" cy="856" r="6" fill="#2b2623" />
    </svg>
  ),
}));
