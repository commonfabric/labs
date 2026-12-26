/** The cabinet in which dough rises. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** The proofer and its display. */
// deno-lint-ignore ban-types -- The drawing takes no input.
export const Proofer = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 2200 1000" width="100%" height="100%">
      <path d="M1086 812H1288L1312 842H1070Z" fill="#7d3f26" opacity="0.5" />
      <rect x="1096" y="296" width="186" height="516" rx="10" fill="#7f8d8e" />
      <rect x="1104" y="304" width="170" height="500" rx="6" fill="#c9d3d1" />
      <rect x="1116" y="314" width="146" height="44" rx="5" fill="#2b3638" />
      <path
        d="M1132 324H1146V348H1132V324M1132 336H1146M1156 324H1170V348H1156V324"
        fill="none"
        stroke="#7fe0c4"
        stroke-width="4"
        stroke-linejoin="round"
      />
      <path
        d="M1200 325L1186 347M1183 326H1190V333H1183V326M1196 339H1203V346H1196V339"
        fill="none"
        stroke="#7fe0c4"
        stroke-width="3"
        stroke-linejoin="round"
      />
      <path
        d="M1238 324Q1248 338 1238 346Q1228 338 1238 324Z"
        fill="#7fb9e0"
      />
      <rect x="1118" y="372" width="142" height="418" rx="4" fill="#3f6f6c" />
      <rect x="1124" y="378" width="130" height="406" rx="3" fill="#79b3aa" />
      <path
        d="M1124 454H1254M1124 532H1254M1124 610H1254M1124 688H1254M1124 766H1254"
        stroke="#e8eeec"
        stroke-width="7"
      />
      <path
        d="M1132 450Q1132 424 1152 424Q1172 424 1172 450Z M1178 450Q1178 424 1198 424Q1218 424 1218 450Z M1224 450Q1224 428 1238 428Q1252 428 1252 450Z M1132 528Q1132 500 1152 500Q1172 500 1172 528Z M1178 528Q1178 502 1198 502Q1218 502 1218 528Z M1224 528Q1224 504 1238 504Q1252 504 1252 528Z M1132 606Q1132 580 1152 580Q1172 580 1172 606Z M1178 606Q1178 576 1198 576Q1218 576 1218 606Z M1224 606Q1224 584 1238 584Q1252 584 1252 606Z M1132 684Q1132 660 1152 660Q1172 660 1172 684Z M1178 684Q1178 658 1198 658Q1218 658 1218 684Z M1132 762Q1132 738 1152 738Q1172 738 1172 762Z M1178 762Q1178 734 1198 734Q1218 734 1218 762Z M1224 762Q1224 740 1238 740Q1252 740 1252 762Z"
        fill="#f8ead0"
      />
      <path d="M1124 378H1190L1140 784H1124Z" fill="#ffffff" opacity="0.16" />
      <rect x="1262" y="520" width="13" height="104" rx="6" fill="#4d5b5c" />
      <rect x="1106" y="812" width="24" height="18" fill="#4d5b5c" />
      <rect x="1248" y="812" width="24" height="18" fill="#4d5b5c" />
    </svg>
  ),
}));
