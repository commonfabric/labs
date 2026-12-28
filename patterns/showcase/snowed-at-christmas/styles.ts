/** The page around the chart: overcast sky, navy ink, white paper. */

/** The whole width of the window, over the shell's own margins. */
export const PAGE =
  "margin:-24px calc(50% - 50vw) -48px;padding:28px calc(1.6vw + 10px) 64px;background-color:#dde5ec;color:#14233a;font-size:15px;line-height:1.5;box-sizing:border-box;overflow-x:hidden";

export const TITLE_STYLE =
  "font-family:Iowan Old Style,Palatino,Georgia,serif;margin:0;font-size:calc(1.3vw + 24px);line-height:1.08;font-weight:700;letter-spacing:-0.01em";

export const LEDE = "margin:8px 0 0;max-width:640px;color:#34485f";

export const RECORD = "text-align:right;flex:1 1 220px";

export const HEADING =
  "font-family:Iowan Old Style,Palatino,Georgia,serif;margin:0;font-size:23px;line-height:1.2;font-weight:700";

export const SMALL_HEADING =
  "margin:16px 0 6px;font-size:13px;line-height:1.3;font-weight:650;color:#34485f";

export const MUTED = "margin:0;color:#4a5d73;font-size:13px;line-height:1.45";

/** One line that is empty until a button is pressed. */
export const PENDING =
  "display:block;height:16px;color:#4a5d73;font-size:12px;line-height:16px";

/** Gives the initials of a person a disk that is visible on every note. */
export const AVATAR = "--cf-avatar-bg:#c5d1dc;--cf-avatar-fg:#14233a";

export const PANEL =
  "background-color:#ffffff;border-radius:18px;padding:18px;box-sizing:border-box";

export const LINK =
  "border:0;background:transparent;padding:0;min-height:0;color:#1c4f8f;font-size:14px;font-weight:600;text-align:left;text-decoration:underline;cursor:pointer";

/** The button that copies measurements, which is pale while it is disabled. */
export function mainButton(ready: boolean): string {
  return "border:1px solid #14233a;border-radius:10px;padding:9px 14px;" +
    "background-color:#14233a;color:#ffffff;font-size:14px;font-weight:650;" +
    (ready ? "cursor:pointer" : "opacity:0.4");
}

export const QUIET =
  "border:1px solid #9fb0c0;border-radius:10px;background-color:#ffffff;color:#14233a;padding:8px 12px;font-size:14px;font-weight:600;cursor:pointer";

export const SELECT =
  "border:1px solid #9fb0c0;border-radius:10px;background-color:#ffffff;color:#14233a;padding:8px 8px;font-size:15px;font-weight:600;height:40px;box-sizing:border-box";

/** Hides a part of the page from everyone, including a screen reader. */
export function shown(visible: boolean): string {
  return visible ? "" : "display:none";
}

/** An answer that can be chosen. */
export function choice(chosen: boolean): string {
  return "border-radius:10px;padding:7px 9px;text-align:left;cursor:pointer;" +
    "font-size:14px;line-height:1.25;flex:1 1 150px;" +
    (chosen
      ? "background-color:#14233a;color:#ffffff;border:1px solid #14233a"
      : "background-color:#f3f7fa;color:#14233a;border:1px solid #c6d2dd");
}

/** One of the three things the form can ask about. */
export function tab(chosen: boolean): string {
  return "border:0;border-radius:9px;padding:8px 6px;flex:1 1 0;" +
    "font-size:14px;font-weight:650;cursor:pointer;" +
    (chosen
      ? "background-color:#ffffff;color:#14233a"
      : "background:transparent;color:#34485f");
}

export const TABS =
  "display:flex;gap:4px;padding:4px;border-radius:12px;background-color:#c5d1dc;margin:0 0 10px";

export const QUOTE =
  "font-family:Iowan Old Style,Palatino,Georgia,serif;margin:0;font-size:17px;line-height:1.4";

export const MEASURED =
  "margin:0;font-size:26px;line-height:1.15;font-weight:700;font-variant-numeric:tabular-nums";

/** A note on the board, tinted when its week is open. */
export function note(open: boolean): string {
  return "flex:1 1 280px;max-width:420px;box-sizing:border-box;" +
    "border-radius:14px;padding:14px 16px;display:flex;" +
    `flex-direction:column;gap:6px;background-color:${
      open ? "#ffffff" : "#eef3f7"
    }`;
}

/** What the station says about a memory. */
export function verdict(good: boolean): string {
  return "margin:0;font-size:14px;line-height:1.4;font-weight:600;" +
    `color:${good ? "#1f6b43" : "#a23325"}`;
}

/** A person's name on the list of regulars. */
export function chip(chosen: boolean): string {
  return "border-radius:999px;padding:6px 12px;font-size:14px;cursor:pointer;" +
    (chosen
      ? "background-color:#14233a;color:#ffffff;border:1px solid #14233a"
      : "background-color:#ffffff;color:#14233a;border:1px solid #c6d2dd");
}
