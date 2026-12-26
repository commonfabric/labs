/** The oven that is lying. Its display says 230. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** Oven 2, with pale loaves. */
// deno-lint-ignore ban-types -- The drawing takes no input.
export const OvenTwo = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 2200 1000" width="100%" height="100%">
      <path d="M726 806H1068L1096 846H716Z" fill="#7d3f26" opacity="0.5" />
      <rect x="742" y="262" width="312" height="546" rx="14" fill="#2c3b3d" />
      <rect x="752" y="272" width="292" height="526" rx="8" fill="#41565a" />
      <rect x="764" y="284" width="268" height="78" rx="6" fill="#d3dad8" />
      <rect x="776" y="292" width="140" height="62" rx="5" fill="#201a17" />
      <path
        d="M792 302H814V322H792V344H814M828 302H850V344H828M828 322H848M864 302H886V344H864V302"
        fill="none"
        stroke="#ff5a36"
        stroke-width="7"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
      <circle cx="902" cy="304" r="4" fill="#ff5a36" />
      <circle cx="950" cy="323" r="19" fill="#5b6a6b" />
      <path d="M950 323L938 311" stroke="#eef2f0" stroke-width="5" />
      <circle cx="1002" cy="323" r="19" fill="#5b6a6b" />
      <path d="M1002 323V305" stroke="#eef2f0" stroke-width="5" />
      <rect x="764" y="376" width="268" height="196" rx="8" fill="#2c3b3d" />
      <rect x="786" y="396" width="224" height="128" rx="6" fill="#7d3413" />
      <rect x="794" y="404" width="208" height="112" rx="4" fill="#dc7c22" />
      <path d="M794 404H1002V432Q898 418 794 446Z" fill="#f3a63c" />
      <path d="M794 498H1002" stroke="#5e2a10" stroke-width="7" />
      <path
        d="M808 494Q806 466 832 464Q860 466 858 494Z M868 494Q866 466 892 464Q920 466 918 494Z M928 494Q926 466 952 464Q982 466 980 494Z"
        fill="#e2b271"
      />
      <path
        d="M820 480L834 472M880 480L894 472M942 480L956 472"
        stroke="#fbe3b7"
        stroke-width="5"
        stroke-linecap="round"
      />
      <path
        d="M786 548H1010"
        stroke="#e8eeec"
        stroke-width="14"
        stroke-linecap="round"
      />
      <path d="M790 553H1006" stroke="#a3b0b0" stroke-width="4" />
      <rect x="764" y="586" width="268" height="196" rx="8" fill="#35484b" />
      <path
        d="M856 612H1010"
        stroke="#e8eeec"
        stroke-width="12"
        stroke-linecap="round"
      />
      <path
        d="M856 672Q858 648 882 648Q908 650 906 674Q902 698 856 752H910"
        fill="none"
        stroke="#f1dfc0"
        stroke-width="16"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
      <rect x="766" y="808" width="30" height="24" fill="#1f292b" />
      <rect x="1000" y="808" width="30" height="24" fill="#1f292b" />
    </svg>
  ),
}));
