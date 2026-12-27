/** The colors and measures that the parts of the page share. */

export const PAGE =
  "--cf-size-md-height:42px;--cf-size-md-font-size:17px;--cf-size-md-line-height:24px;--cf-size-md-padding-h:12px;--cf-theme-color-surface:#fffafa;--cf-theme-color-primary:#1c5444;--cf-theme-color-primary-foreground:#ffffff;--cf-theme-color-border:#b99aa3;--cf-theme-color-text:#1d2b27;--cf-theme-font-family:Seravek, Avenir Next, Calibri, Trebuchet MS, sans-serif;box-sizing:border-box;flex:1 1 0;min-height:0;overflow-y:auto;background:#f5e9ea;color:#1d2b27;font-family:Seravek, Avenir Next, Calibri, Trebuchet MS, sans-serif;font-size:18px;line-height:1.45";
export const WIDE =
  "box-sizing:border-box;width:100%;max-width:1200px;margin:0 auto;padding-left:20px;padding-right:20px";
export const H1 =
  "margin:0;font-family:Hoefler Text, Baskerville, Palatino, Georgia, serif;font-weight:400;color:#143a30;font-size:calc(34px + 1.6vw);line-height:1.04;letter-spacing:-0.01em";
export const H2 =
  "margin:0;font-family:Hoefler Text, Baskerville, Palatino, Georgia, serif;font-weight:400;color:#143a30;font-size:30px;line-height:1.15";
export const H3 = "margin:0;font-size:19px;line-height:1.25;font-weight:600";
export const LEAD =
  "margin:0;font-family:Hoefler Text, Baskerville, Palatino, Georgia, serif;font-weight:400;color:#143a30;font-size:23px;line-height:1.35";
export const NOTE = "margin:0;color:#5b4a4f;font-size:16.5px";
export const CARD =
  "box-sizing:border-box;background:#fffafa;border:1px solid #e6cfd3;border-radius:14px;padding:20px 22px 22px";
export const PRESS =
  "min-height:44px;padding:8px 16px;border:1.5px solid #1c5444;border-radius:23px;font-size:16.5px;font-family:inherit;font-weight:600;cursor:pointer;background:#1c5444;color:#ffffff";
export const QUIET =
  "min-height:44px;padding:8px 16px;border:1.5px solid #1c5444;border-radius:23px;font-size:16.5px;font-family:inherit;font-weight:600;cursor:pointer;background:#fffafa;color:#1c5444";
export const ROW =
  "display:flex;flex-wrap:wrap;gap:10px;align-items:center;margin:0";
export const ALARM =
  "box-sizing:border-box;background:#7c2140;color:#ffffff;border-radius:14px;padding:18px 22px";

export function plural(count: number, one: string, many: string): string {
  return count === 1 ? `1 ${one}` : `${count} ${many}`;
}
