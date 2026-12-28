/** What the two knitters share, and what each browser tab keeps to itself. */

import type {
  Default,
  InstanceRef,
  PerSession,
  PerSpace,
  Wish,
} from "@commonfabric/pattern-language";

import type { SleeveChart } from "./chart.ts";
import type {
  Note,
  ProfileView,
  Seat,
  Sleeve,
  Slip,
  Sweater,
} from "./schemas.ts";

/** The shared sweater, and one tab's place in it. */
export interface State {
  /** Who the sweater is for. */
  wearer: PerSpace<Default<string, "Eirik">>;
  rounds: PerSpace<SleeveChart>;
  sleeves: PerSpace<
    Default<Sleeve[], [
      { side: "left"; knitter: ""; example: "Tiril"; gauge: 26; done: 46 },
      { side: "right"; knitter: ""; example: "Ingunn"; gauge: 22; done: 62 },
    ]>
  >;
  seats: PerSpace<Default<Seat[], []>>;
  /** The viewer's own profile, from their home. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
  slips: PerSpace<
    Default<Slip[], [
      {
        round: 16;
        side: "right";
        by: "Ingunn (example)";
        from: 0;
        to: 0;
        yarns: "w";
        charted: "b";
        answer: "family";
        story:
          "One white stitch in the middle of a star. Astrid asked us to keep it.";
        since: "Astrid";
      },
      {
        round: 20;
        side: "left";
        by: "Tiril (example)";
        from: 4;
        to: 3;
        yarns: "bw";
        charted: "wb";
        answer: "same";
        story: "Started this star one stitch early.";
        since: "";
      },
      {
        round: 35;
        side: "right";
        by: "Ingunn (example)";
        from: 3;
        to: 2;
        yarns: "wb";
        charted: "bw";
        answer: "chart";
        story: "Lost count when the phone rang.";
        since: "";
      },
      {
        round: 59;
        side: "right";
        by: "Ingunn (example)";
        from: 4;
        to: 3;
        yarns: "bb";
        charted: "ww";
        answer: "open";
        story: "I was watching the ferry come in.";
        since: "";
      },
    ]>
  >;
  notes: PerSpace<
    Default<Note[], [
      {
        round: 10;
        side: "right";
        by: "Ingunn (example)";
        text:
          "Hold the blue yarn under the white the whole way, or the stars go dull.";
      },
      {
        round: 28;
        side: "left";
        by: "Tiril (example)";
        text: "New ball of blue from here, same dye lot: 4417.";
      },
      {
        round: 47;
        side: "right";
        by: "Ingunn (example)";
        text:
          "The hearts pull in. Spread the stitches on the needle before you change yarn.";
      },
      {
        round: 88;
        side: "right";
        by: "Ingunn (example)";
        text:
          "Put it on a thread here and have him try it on. His arms are long.";
      },
    ]>
  >;
  /** Finished sweaters, oldest first. */
  sweaters: PerSpace<
    Default<Sweater[], [
      {
        wearer: "Magnus";
        year: 1994;
        story: "One knitter made both sleeves. No changes.";
      },
      {
        wearer: "Astrid";
        year: 2019;
        story:
          "A white stitch in round 16 on both sleeves, now part of the chart.";
      },
    ]>
  >;

  /** The round in the close-up, or nothing to follow the viewer's own sleeve. */
  looking?: PerSession<number>;
  /** Whole repeats between the middle of the sleeve and the close-up. */
  aside: PerSession<Default<number, 0>>;
  /** The first picked stitch, counted from the start of the round, or zero. */
  pickedFirst: PerSession<Default<number, 0>>;
  /** The last picked stitch, or zero. */
  pickedLast: PerSession<Default<number, 0>>;
}
