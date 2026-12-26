/** Shared page styles. */

/**
 * The page behind the panels, in the gray-blue of an overcast fjord. The
 * margins reach past the column that the shell gives a pattern, to the edges of
 * the window.
 */
export const PAGE =
  'margin:-24px calc(50% - 50vw) -48px;min-height:calc(100vh - 58px);box-sizing:border-box;padding:20px calc(8px + 1.4vw) 56px;--cf-theme-color-primary:#27476b;background-color:#dde5e9;color:#16283d;font-family:"Avenir Next",Avenir,"Segoe UI",system-ui,sans-serif;font-size:16px;line-height:1.45';

/** A light sheet for things to read and press. */
export const PANEL =
  "box-sizing:border-box;border-radius:18px;background-color:#f8faf9;padding:18px";

/** A sheet that asks the viewer something. */
export const ASIDE =
  "margin:0 0 16px;padding:16px 18px;border-radius:18px;background-color:#fdf1d3";

/** A section title. */
export const HEADING =
  "margin:0 0 12px;font-size:21px;line-height:1.25;font-weight:700";

/** The name above a sleeve. */
export const KNITTER =
  "margin:0;font-size:19px;line-height:1.2;font-weight:700;overflow-wrap:anywhere";

/** Supporting text. */
export const MUTED = "margin:0;font-size:15px;color:#44586b";

/**
 * The one control used while knitting, large enough for a knuckle. It stays at
 * the bottom of the screen while a longer panel scrolls behind it.
 */
export const DONE_BUTTON =
  "display:block;position:sticky;bottom:12px;z-index:1;width:100%;min-height:76px;border:0;box-shadow:0 0 0 8px #f8faf9;border-radius:16px;background-color:#27476b;color:#ffffff;font-family:inherit;font-size:25px;font-weight:700;cursor:pointer";

/** An ordinary control. */
export const BUTTON =
  "min-height:44px;padding:0 16px;border:2px solid #27476b;border-radius:12px;background-color:transparent;color:#27476b;font-family:inherit;font-size:16px;font-weight:600;cursor:pointer";

/** A small square control for one step. */
export const STEP_BUTTON =
  "width:48px;height:48px;flex:none;padding:0;border:2px solid #b9c6cf;border-radius:14px;background-color:transparent;color:#27476b;font-family:inherit;font-size:22px;line-height:1;font-weight:700;cursor:pointer";

/** A control that should not compete with the others. */
export const QUIET_BUTTON =
  "min-height:44px;margin:0 20px 0 0;padding:0;border:0;background-color:transparent;color:#27476b;font-family:inherit;font-size:15px;font-weight:600;text-decoration:underline;cursor:pointer";

/** A clear area over one stitch of the working chart. */
export const STITCH_BUTTON =
  "flex:none;width:24px;height:46px;padding:0;margin:0;border:0;background-color:transparent;cursor:pointer";

/** Moves the working chart by one repeat. */
export const TURN_BUTTON =
  "min-width:64px;min-height:40px;padding:0;border:0;background-color:transparent;color:#27476b;font-family:inherit;font-size:15px;font-weight:600;cursor:pointer";

/** A remark about the round on the needle. */
export const REMARK =
  "margin:10px 0 0;padding:10px 12px;border-radius:10px;background-color:#e3ecf1";

/** A remark that changes what to knit. */
export const CHANGE_REMARK =
  "margin:10px 0 0;padding:10px 12px;border-radius:10px;background-color:#fdf1d3";

/** A remark that waits for a decision. */
export const OPEN_REMARK =
  "margin:10px 0 0;padding:10px 12px;border-radius:10px;background-color:#fae5de";

/** One entry in the sweater's record. */
export const ENTRY = "padding:14px 0;border-top:1px solid #c3cfd6";

/** The title of an entry. */
export const ENTRY_TITLE = "margin:0;font-size:17px;font-weight:700";

/** One of two answers, framed more strongly when it is the current one. */
export function answerStyle(chosen: boolean): string {
  return `flex:1 1 0;min-width:0;min-height:64px;padding:10px 14px;` +
    `border-radius:14px;border:3px solid ${chosen ? "#b5482b" : "#ccd6dc"};` +
    `background-color:${chosen ? "#fae5de" : "#ffffff"};color:#16283d;` +
    `font-family:inherit;font-size:17px;line-height:1.25;font-weight:700;` +
    `cursor:pointer;text-align:left`;
}
