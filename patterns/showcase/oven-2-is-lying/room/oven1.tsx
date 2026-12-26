/** The oven that burns its left back corner. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/** Oven 1, with one black loaf. */
// deno-lint-ignore ban-types -- The drawing takes no input.
export const OvenOne = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <svg viewBox="0 0 2200 1000" width="100%" height="100%">
      <path d="M360 806H704L716 846H330Z" fill="#7d3f26" opacity="0.5" />
      <rect x="376" y="262" width="312" height="546" rx="14" fill="#2c3b3d" />
      <rect x="386" y="272" width="292" height="526" rx="8" fill="#41565a" />
      <rect x="398" y="284" width="268" height="78" rx="6" fill="#d3dad8" />
      <rect x="410" y="298" width="112" height="50" rx="5" fill="#201a17" />
      <path
        d="M424 306H440V322H424V339H440M450 306H466V339H450M450 322H464M476 306H492V339H476V306"
        fill="none"
        stroke="#ffb03a"
        stroke-width="5"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
      <circle cx="556" cy="323" r="19" fill="#5b6a6b" />
      <path d="M556 323L566 310" stroke="#eef2f0" stroke-width="5" />
      <circle cx="622" cy="323" r="24" fill="#8e2f1f" />
      <circle cx="622" cy="321" r="18" fill="#e0573c" />
      <path
        d="M614 314Q618 320 614 328M622 312Q626 320 622 330M630 314Q634 320 630 328"
        fill="none"
        stroke="#ffe3d4"
        stroke-width="3"
        stroke-linecap="round"
      />
      <rect x="398" y="376" width="268" height="196" rx="8" fill="#2c3b3d" />
      <rect x="420" y="396" width="224" height="128" rx="6" fill="#8c3d14" />
      <rect x="428" y="404" width="208" height="112" rx="4" fill="#f09a2c" />
      <path d="M428 404H636V440Q532 420 428 452Z" fill="#ffc452" />
      <path d="M428 498H636" stroke="#5e2a10" stroke-width="7" />
      <path
        d="M444 494Q440 456 476 454Q512 456 508 494Z"
        fill="#3b1c10"
      />
      <path
        d="M516 494Q514 460 546 458Q580 460 576 494Z M584 494Q582 464 606 462Q632 464 630 494Z"
        fill="#a5521c"
      />
      <path
        d="M530 474L542 466M548 478L562 468M596 476L608 468"
        stroke="#f3c27a"
        stroke-width="5"
        stroke-linecap="round"
      />
      <path
        d="M458 442Q448 430 460 420Q470 412 462 404M482 440Q474 428 484 420"
        fill="none"
        stroke="#4b2a1a"
        stroke-width="5"
        stroke-linecap="round"
        opacity="0.6"
      />
      <path
        d="M420 548H644"
        stroke="#e8eeec"
        stroke-width="14"
        stroke-linecap="round"
      />
      <path d="M424 553H640" stroke="#a3b0b0" stroke-width="4" />
      <rect x="398" y="586" width="268" height="196" rx="8" fill="#35484b" />
      <path
        d="M420 612H644"
        stroke="#e8eeec"
        stroke-width="12"
        stroke-linecap="round"
      />
      <path
        d="M516 664L538 648V752M514 752H562"
        fill="none"
        stroke="#f1dfc0"
        stroke-width="16"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
      <rect x="400" y="808" width="30" height="24" fill="#1f292b" />
      <rect x="634" y="808" width="30" height="24" fill="#1f292b" />
    </svg>
  ),
}));
