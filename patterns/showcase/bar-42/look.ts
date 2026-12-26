/** The colors and measures that the parts of the page share. */

export const PAGE =
  "--cf-size-md-height:42px;--cf-size-md-font-size:17px;--cf-size-md-line-height:24px;--cf-size-md-padding-h:12px;--cf-theme-color-surface:#fffdf7;--cf-theme-color-primary:#7b2d26;--cf-theme-color-primary-foreground:#ffffff;--cf-theme-color-border:#a89c86;--cf-theme-color-text:#2b2723;--cf-theme-font-family:Optima, Candara, Gill Sans, Trebuchet MS, sans-serif;box-sizing:border-box;flex:1 1 0;min-height:0;overflow-y:auto;background:#e4ddcd;color:#2b2723;font-family:Optima, Candara, Gill Sans, Trebuchet MS, sans-serif;font-size:18px;line-height:1.45";
export const WIDE =
  "box-sizing:border-box;width:100%;max-width:1120px;margin:0 auto;padding-left:calc(8px + 1vw);padding-right:calc(8px + 1vw)";
export const SHEET =
  "box-sizing:border-box;background:#fffdf7;border:1px solid #d3c8b2;box-shadow:0 2px 14px rgba(70,55,30,0.14);padding:calc(10px + 1vw) calc(6px + 1vw)";
export const H1 =
  "margin:0;font-family:Didot, Bodoni MT, Playfair Display, Georgia, serif;font-weight:400;font-size:calc(38px + 1.8vw);line-height:1.05;letter-spacing:0.005em";
export const H2 =
  "margin:0;font-family:Didot, Bodoni MT, Playfair Display, Georgia, serif;font-weight:400;font-size:28px;line-height:1.2";
export const H3 = "margin:0 0 8px;font-size:18px;font-weight:600";
export const LEAD =
  "margin:0;font-family:Didot, Bodoni MT, Playfair Display, Georgia, serif;font-weight:400;font-size:calc(21px + 0.5vw);line-height:1.3";
export const NOTE = "margin:0;color:#5f5747;font-size:16.5px";
export const CARD =
  "box-sizing:border-box;background:#f5f0e3;border:1px solid #cfc4ad;padding:18px 20px 20px";
export const ROW =
  "display:flex;flex-wrap:wrap;gap:10px;align-items:center;margin:0";
export const PRESS =
  "min-height:44px;padding:8px 15px;border:1.5px solid #7b2d26;border-radius:4px;font-size:16.5px;font-family:inherit;font-weight:600;cursor:pointer;background:#7b2d26;color:#ffffff";
export const QUIET =
  "min-height:44px;padding:8px 15px;border:1.5px solid #7b2d26;border-radius:4px;font-size:16.5px;font-family:inherit;font-weight:600;cursor:pointer;background:#fffdf7;color:#7b2d26";

/** Where the staff of each voice lies in the picture of a bar, in percent. */
const TOPS = "5.0 22.0 38.8 62.0 79.4";

export function staff(voice: number): number {
  return Number(TOPS.split(" ").at(voice - 1) ?? "0");
}

export function voiceName(voice: number): string {
  return ["sopranos", "first altos", "second altos", "tenors", "basses"].at(
    voice - 1,
  ) ?? "";
}

/** Colors the line of one voice, over the notes. */
export function shade(voice: number): string {
  return voice === 0
    ? "display:none"
    : `position:absolute;left:0;right:0;top:${
      staff(voice) - 2.2
    }%;height:15.4%;background-color:rgba(255, 205, 50, 0.3)`;
}

/**
 * Four bars in a row on a wide page, two on a narrow one. The clefs and the bars
 * are drawn to one scale, 46 and 220 wide. The large factor makes each width
 * jump between its two limits where the page is 640 pixels wide.
 */
export const LINE = "display:flex;flex-wrap:wrap;margin:0";
export const CLEF =
  "flex:0 0 auto;width:calc(9.46% - (100% - 640px) * 999);min-width:4.96%;max-width:9.46%";
/** Takes no room on a wide page, where the line does not break here. */
export const BREAK =
  "flex:0 0 auto;overflow:hidden;width:calc((640px - 100%) * 999);min-width:0;max-width:9.46%";
export const CELL =
  "position:relative;box-sizing:border-box;flex:0 0 auto;width:calc(45.26% - (100% - 640px) * 999);min-width:23.75%;max-width:45.26%";

/** What a singer writes, in pencil. */
export const PENCIL =
  "font-family:Bradley Hand, Segoe Print, Comic Sans MS, cursive;color:#3b5382;line-height:1.1;font-size:calc(13px + 0.35vw)";

/** What the conductor writes. */
export const RED =
  "font-family:Bradley Hand, Segoe Print, Comic Sans MS, cursive;color:#b3261e;line-height:1.15";

/** The words under the notes grow with the page. */
export const WORDS =
  "position:relative;font-family:Georgia, serif;font-size:calc(9.5px + 0.45vw);line-height:1;color:#2b2723";

/** The same four places as in a line, over the pictures. */
export const LAYER =
  "position:absolute;left:0;top:0;width:100%;height:100%;display:flex;flex-wrap:wrap;align-items:stretch";

/**
 * The open bar. It stays at the lower edge of the window while the score is on
 * the page, so that a press on a bar shows its marks at once.
 */
export const OPEN_BAR =
  "position:sticky;bottom:0;z-index:2;box-sizing:border-box;width:100%;max-width:1080px;max-height:52vh;overflow-y:auto;margin:0 auto;padding:14px 20px 18px;background:#f5f0e3;border:1px solid #cfc4ad;border-top:4px solid #3b5382;box-shadow:0 -6px 24px rgba(43, 39, 35, 0.25)";

/**
 * A window onto one staff, large, for a narrow page that is scrolled away from
 * the bar. On a wide page it has no width, and so no height either.
 */
export const LENS =
  "position:relative;overflow:hidden;box-sizing:border-box;margin:0 auto;width:calc((640px - 100%) * 999);min-width:0;max-width:100%;aspect-ratio:14/5;background:#fffdf7";

/** Moves a line of four bars so that the lens shows one voice at one bar. */
export function under(voice: number, place: number): string {
  return `position:absolute;left:0;top:0;width:calc(640px + 120%);margin-top:calc((640px + 120%) * -${
    Math.max(0, staff(voice) - 7) * 0.00436
  });margin-left:${
    place === 3
      ? "calc(-20% - 640px)"
      : `calc((640px + 120%) * -${0.045 + 0.2375 * place})`
  }`;
}

/** Marks the bar inside the lens. */
export function edge(place: number): string {
  return `position:absolute;top:0;height:100%;box-sizing:border-box;width:23.75%;left:${
    4.96 + 23.75 * place
  }%;border-left:4px solid #b3261e;border-right:4px solid #b3261e`;
}
