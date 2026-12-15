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

/** Replace control characters in `text` with their Control Pictures glyphs. */
function showControls(text: string): string {
  let out = "";
  for (const cp of text) out += glyphFor(cp);
  return out;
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
  const shown = showControls(chars.join(""));
  let utf16Index = 0;
  for (let i = 0; i < col; i++) utf16Index += chars[i].length;
  const found = graphemeAt(shown, utf16Index);
  const start = [...shown.slice(0, found.start)].length;
  return {
    start,
    end: start + [...shown.slice(found.start, found.end)].length,
  };
}
