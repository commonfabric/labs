/** The styles that the pages of a network share. */

/** A condensed face, as on a transit map. */
export const FONT =
  "font-family:'Avenir Next Condensed','DIN Alternate',Bahnschrift,'Roboto Condensed','Arial Narrow',sans-serif";

/** A plain button. */
export const BUTTON =
  "margin:0;padding:7px 12px;min-height:38px;border:2px solid #14213d;border-radius:4px;background-color:#ffffff;color:#14213d;font-family:inherit;font-size:16px;line-height:20px;font-weight:600;cursor:pointer";

/** The button that does what a form is for. */
export const PRIMARY =
  "margin:0;padding:7px 16px;min-height:38px;border:2px solid #14213d;border-radius:4px;background-color:#14213d;color:#ffffff;font-family:inherit;font-size:16px;line-height:20px;font-weight:600;cursor:pointer";

/** A button that reads as text. */
export const QUIET =
  "margin:0;padding:7px 4px;min-height:38px;border:0;background-color:transparent;color:#14213d;font-family:inherit;font-size:16px;line-height:20px;font-weight:600;text-decoration:underline;cursor:pointer";

/** An input. */
export const FIELD =
  "display:block;box-sizing:border-box;width:100%;margin:2px 0 0;padding:7px 9px;min-height:38px;border:2px solid #8d99aa;border-radius:4px;background-color:#ffffff;color:#14213d;font-family:inherit;font-size:17px;line-height:22px";

/** The words over an input. */
export const LABEL =
  "display:block;font-size:14px;line-height:18px;font-weight:600;color:#55637a";

/** The heading of a column. */
export const HEADING =
  "margin:0 0 14px;padding:0 0 8px;border-bottom:3px solid #14213d;font-size:27px;line-height:32px;font-weight:700;letter-spacing:-0.005em;display:flex;align-items:center;gap:10px";

/** A figure and what it counts. */
export const FACT = "display:flex;align-items:baseline;gap:14px;margin:0 0 8px";

export const FIGURE =
  "display:block;flex-shrink:0;width:64px;font-size:36px;line-height:40px;font-weight:700;text-align:right;font-variant-numeric:tabular-nums";

/** The square that holds the number of a line. */
export const PLATE =
  "display:block;flex-shrink:0;width:28px;height:28px;border-radius:5px;text-align:center;font-size:19px;line-height:28px;font-weight:700";

/** One of a few buttons of which one is on. */
export const CHOICE =
  "text-transform:capitalize;margin:0;padding:5px 12px;min-height:36px;border:0;border-radius:4px;font-family:inherit;font-size:16px;line-height:20px;font-weight:600;cursor:pointer";

/** The colors of twelve lines, for the numbers no line has yet. */
export const NO_LINES =
  "--b1:#5a6b7b;--q1:#dce1e6;--o1:#ffffff;--b2:#5a6b7b;--q2:#dce1e6;--o2:#ffffff;--b3:#5a6b7b;--q3:#dce1e6;--o3:#ffffff;--b4:#5a6b7b;--q4:#dce1e6;--o4:#ffffff;--b5:#5a6b7b;--q5:#dce1e6;--o5:#ffffff;--b6:#5a6b7b;--q6:#dce1e6;--o6:#ffffff;--b7:#5a6b7b;--q7:#dce1e6;--o7:#ffffff;--b8:#5a6b7b;--q8:#dce1e6;--o8:#ffffff;--b9:#5a6b7b;--q9:#dce1e6;--o9:#ffffff;--b10:#5a6b7b;--q10:#dce1e6;--o10:#ffffff;--b11:#5a6b7b;--q11:#dce1e6;--o11:#ffffff;--b12:#5a6b7b;--q12:#dce1e6;--o12:#ffffff";

/**
 * What `lights()`, `viewOf()` and `CHOICE` say while a tab has not chosen
 * anything: every line lit, and the whole year in view.
 */
export const FIRST_LOOK =
  "--l1:var(--b1);--t1:#14213d;--k1:transparent;--j1:#14213d;--l2:var(--b2);--t2:#14213d;--k2:transparent;--j2:#14213d;--l3:var(--b3);--t3:#14213d;--k3:transparent;--j3:#14213d;--l4:var(--b4);--t4:#14213d;--k4:transparent;--j4:#14213d;--l5:var(--b5);--t5:#14213d;--k5:transparent;--j5:#14213d;--l6:var(--b6);--t6:#14213d;--k6:transparent;--j6:#14213d;--l7:var(--b7);--t7:#14213d;--k7:transparent;--j7:#14213d;--l8:var(--b8);--t8:#14213d;--k8:transparent;--j8:#14213d;--l9:var(--b9);--t9:#14213d;--k9:transparent;--j9:#14213d;--l10:var(--b10);--t10:#14213d;--k10:transparent;--j10:#14213d;--l11:var(--b11);--t11:#14213d;--k11:transparent;--j11:#14213d;--l12:var(--b12);--t12:#14213d;--k12:transparent;--j12:#14213d";
export const FIRST_VIEW =
  "--left:0%;--width:100%;--wide:84px;--half:42px;--type:11px;--row:12px;--dates:none;--year:#14213d;--year-ink:#ffffff;--season:transparent;--season-ink:#14213d;--month:transparent;--month-ink:#14213d";

/** The strip that holds the map. Its width in the year view is one year. */
export const STRIP =
  "position:absolute;top:0;height:676px;left:var(--left);width:var(--width);transition:left 0.6s ease, width 0.6s ease;font-size:var(--type);line-height:var(--row);font-weight:600";

/** The colors a line can have, each with a ring that does not show. */
export const SWATCHES =
  "--red:#d7263d;--red-ring:#fbfcfd;--orange:#ee6a12;--orange-ring:#fbfcfd;--yellow:#f5b800;--yellow-ring:#fbfcfd;--green:#4e9a2e;--green-ring:#fbfcfd;--teal:#00897b;--teal-ring:#fbfcfd;--blue:#0b5fb4;--blue-ring:#fbfcfd;--purple:#7a3e9d;--purple-ring:#fbfcfd;--pink:#e0559a;--pink-ring:#fbfcfd;--brown:#8a5a33;--brown-ring:#fbfcfd;--slate:#5a6b7b;--slate-ring:#fbfcfd";

/** A square button that holds one sign. */
export const STEP =
  "margin:0;padding:0;width:36px;height:36px;min-height:0;border:2px solid #14213d;border-radius:4px;background-color:#ffffff;color:#14213d;font-family:inherit;font-size:22px;line-height:28px;font-weight:600;cursor:pointer";

/** The button in the colored head of an open stop. */
export const CHANGE =
  "margin:0;padding:0 12px;height:32px;min-height:0;border:0;border-radius:4px;background-color:#ffffff;color:#14213d;font-family:inherit;font-size:16px;line-height:32px;font-weight:600;cursor:pointer";

/** What a button says beside it while the server works on a press. */
export const WAITING = "margin:0 0 0 14px;color:#55637a";
