/** ANSI terminal controls and 24-bit colors for the interactive browser. */

export type Rgb = readonly [number, number, number];

export interface Style {
  readonly fg?: Rgb;
  readonly bg?: Rgb;
  readonly bold?: boolean;
  readonly dim?: boolean;
  readonly italic?: boolean;
  readonly underline?: boolean;
  readonly strikethrough?: boolean;
}

export const ESC = "\x1b";
export const CSI = `${ESC}[`;

/** Operating System Command introducer. */
const OSC = `${ESC}]`;

/** The BEL terminator that closes an OSC sequence. */
const BEL = "\x07";
export const RESET = `${CSI}0m`;

/** Build the SGR escape that turns a {@link Style} on. Empty string if no-op. */
export function sgr(style: Style): string {
  const codes: number[] = [];
  if (style.bold) codes.push(1);
  if (style.dim) codes.push(2);
  if (style.italic) codes.push(3);
  if (style.underline) codes.push(4);
  if (style.strikethrough) codes.push(9);
  if (style.fg) codes.push(38, 2, style.fg[0], style.fg[1], style.fg[2]);
  if (style.bg) codes.push(48, 2, style.bg[0], style.bg[1], style.bg[2]);
  if (codes.length === 0) return "";
  return `${CSI}${codes.join(";")}m`;
}

/** Parse an `#rrggbb` hex string into an {@link Rgb} triple. */
export function hex(value: string): Rgb {
  const v = value.replace(/^#/, "");
  return [
    parseInt(v.slice(0, 2), 16),
    parseInt(v.slice(2, 4), 16),
    parseInt(v.slice(4, 6), 16),
  ];
}

/** A CSI escape sequence, or an OSC one that ends with BEL. */
const ESCAPE_SOURCE = String.raw`\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07\x1b]*\x07`;

const ANSI_PATTERN = new RegExp(ESCAPE_SOURCE, "g");

/** Strip every ANSI escape from `text`. Used for width maths and tests. */
export function stripAnsi(text: string): string {
  return text.replace(ANSI_PATTERN, "");
}

//
// Terminal control
//

export const term = {
  enterAltScreen: `${CSI}?1049h`,
  leaveAltScreen: `${CSI}?1049l`,
  hideCursor: `${CSI}?25l`,
  showCursor: `${CSI}?25h`,
  clearLine: `${CSI}2K`,

  /** Move the cursor to a 1-based (row, col). */
  moveTo(row: number, col: number): string {
    return `${CSI}${row};${col}H`;
  },

  /** `text` as a link to `url` (OSC 8), which a terminal without links
   * shows as the text alone. Every character of `url` outside printable
   * ASCII is percent-encoded as its UTF-8 bytes, so that a link taken
   * from content cannot end the sequence or start another. */
  hyperlink(url: string, text: string): string {
    const safe = url.replace(
      /[^!-~]/gu,
      (char) =>
        Array.from(
          new TextEncoder().encode(char),
          (byte) => `%${byte.toString(16).toUpperCase().padStart(2, "0")}`,
        ).join(""),
    );
    return `${OSC}8;;${safe}${BEL}${text}${OSC}8;;${BEL}`;
  },
};
