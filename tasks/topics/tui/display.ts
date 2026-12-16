/**
 * Control-character substitution and grapheme-cluster boundaries for terminal
 * UIs and {@link ./editbuffer.ts}.
 */

import { graphemeAt } from "./width.ts";

/** Whether a Unicode code point is a C0 control, DEL, or a C1 control. */
function isNonPrintableCode(c: number): boolean {
  return c < 0x20 || c === 0x7f || (c >= 0x80 && c <= 0x9f);
}

/** The glyph shown for a code point: itself when printable, else its Control
 * Pictures block glyph. C0 codes map to U+2400+code (so tab → ␉, CR → ␍), DEL to
 * ␡, and the C1 codes — which have no pictures of their own — to the block's
 * substitute glyph. */
export function glyphFor(cp: string): string {
  const c = cp.codePointAt(0);
  if (c === undefined || !isNonPrintableCode(c)) return cp;
  if (c < 0x20) return String.fromCodePoint(0x2400 + c);
  if (c === 0x7f) return "␡";
  return "␦";
}

/** The characters that set the direction text runs in, or break a line. */
const DIRECTING =
  /[\p{Zl}\p{Zp}\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/gu;

/**
 * `text` with a tab drawn as a space, and every other character a terminal
 * would act on rather than print, or that would turn the text around, drawn
 * as a glyph standing for it, so that what the board holds cannot drive the
 * terminal, and is measured as it is drawn.
 */
export function printable(text: string): string {
  let shown = "";
  for (const char of text.replaceAll("\t", " ").replace(DIRECTING, "␦")) {
    shown += glyphFor(char);
  }
  return shown;
}

/**
 * Returns the indices in `chars`, the code points of some text, at which the
 * character that holds the one at `col` starts and ends, as a reader sees
 * characters once control characters are replaced by pictures, or the length
 * of `chars` for both when `col` is past its end.
 */
export function characterAt(
  chars: readonly string[],
  col: number,
): { start: number; end: number } {
  if (col >= chars.length) return { start: chars.length, end: chars.length };
  const shown = printable(chars.join(""));
  let utf16Index = 0;
  for (let i = 0; i < col; i++) utf16Index += chars[i].length;
  const found = graphemeAt(shown, utf16Index);
  const start = [...shown.slice(0, found.start)].length;
  return {
    start,
    end: start + [...shown.slice(found.start, found.end)].length,
  };
}
