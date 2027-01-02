/**
 * Reads a song in the ChordPro format, which many song books use: each chord
 * stands in brackets before its syllable, and facts about the song in braces.
 */

import { chordAfter, keyOfChord, placeOf } from "./chords.ts";

/** The characters in a line. A phone shows 40 of them side by side. */
const WIDTH = 40;

/** A page can only do so much work, and each letter and chord takes some. */
const MAX_LETTERS = 2500;
const MAX_CHORDS = 200;

/**
 * Title, subtitle and key stand at the top of a song. A search through a whole
 * song takes much work, and the page needs the title of each one.
 */
function topOf(text: string): string {
  return text.slice(0, 300);
}

/** What is written as "{title: Amazing Grace}", or an empty text. */
export function titleOf(text: string): string {
  const found = topOf(text).match(/^\{(?:title|t):([^}\n]*)\}/m);
  return found ? found[1].trim() : "";
}

/** Such as "traditional", from "{subtitle: traditional}". */
export function subtitleOf(text: string): string {
  const found = topOf(text).match(/^\{(?:subtitle|st):([^}\n]*)\}/m);
  return found ? found[1].trim() : "";
}

/** The key, such as "G" or "F#m", or an empty text. */
export function keyOf(text: string): string {
  return topOf(text).match(/^\{key: *([A-G][#b]?m?) *\}/m)?.[1] ?? "";
}

/** The song with all its chords moved to the key `to`. */
export function moved(text: string, to: string): string {
  const from = keyOf(text);
  if (from === "" || from === to) return text;
  // A song repeats a few chords many times, and reading one is slow. So each
  // chord is moved once and then looked up.
  const known = new Map<string, string>();
  const parts: string[] = [];
  for (const [i, part] of text.split("[").entries()) {
    const end = part.indexOf("]");
    // Each part after the first one begins inside a bracket.
    if (i === 0 || end < 0) {
      parts.push(part);
      continue;
    }
    const chord = part.slice(0, end);
    const after = known.get(chord) ?? chordAfter(chord, from, to);
    known.set(chord, after);
    parts.push(after + part.slice(end));
  }
  return parts.join("[").replace(/^\{key:[^}]*\}/m, `{key: ${to}}`);
}

/**
 * The two layers of a sheet. Both have the same lines, and a line with chords is
 * empty in the words. The page lays one over the other.
 */
export interface Sheet {
  chords: string;
  words: string;
}

/** Puts the chords of one line above the syllables that they belong to. */
function layOut(line: string): Sheet {
  // Pieces are joined at the end. Adding to a long text copies it each time.
  const chords: string[] = [];
  const words: string[] = [];
  let chordsEnd = 0;
  let wordsEnd = 0;
  for (const [i, part] of line.split("[").entries()) {
    const end = part.indexOf("]");
    if (i === 0 || end < 0) {
      const text = i === 0 ? part : `[${part}`;
      words.push(text);
      wordsEnd += text.length;
      continue;
    }
    // Where two chords are wider than the syllable between them, the words wait.
    const at = chordsEnd === 0 ? wordsEnd : Math.max(wordsEnd, chordsEnd + 1);
    const text = part.slice(end + 1);
    chords.push(" ".repeat(at - chordsEnd), part.slice(0, end));
    words.push(" ".repeat(at - wordsEnd), text);
    chordsEnd = at + end;
    wordsEnd = at + text.length;
  }
  return { chords: chords.join(""), words: words.join("") };
}

/** Where a line can break without cutting a word or a chord in two. */
function breakOf({ chords, words }: Sheet): number {
  const row = words.slice(0, WIDTH).padEnd(WIDTH);
  let at = row.lastIndexOf(" ") + 1;
  while (at > 0) {
    if (chords.charAt(at - 1).trim() === "") return at;
    at = row.slice(0, at - 1).lastIndexOf(" ") + 1;
  }
  return WIDTH;
}

export function sheetOf(text: string): Sheet {
  const chords: string[] = [];
  const words: string[] = [];
  const body = text.replaceAll("\r", "").replaceAll("\t", " ").trim()
    // One empty line separates two parts, also where the text has more.
    .replaceAll(/\n\s+\n/g, "\n\n");
  for (const line of body.split("\n")) {
    // The sheet begins with the first line that shows something.
    if (words.length === 0 && line === "") continue;
    if (line.startsWith("{")) {
      // The name of a part stands among the chords. Other facts stay out.
      const part = line.match(/^\{(?:comment|c):([^}]*)\}/)?.[1];
      if (part === undefined) continue;
      chords.push(part.trim());
      words.push("");
      continue;
    }
    let rest = layOut(line);
    while (Math.max(rest.chords.length, rest.words.length) > WIDTH) {
      const at = breakOf(rest);
      if (rest.chords !== "") {
        chords.push(rest.chords.slice(0, at).trimEnd());
        words.push("");
      }
      chords.push("");
      words.push(rest.words.slice(0, at).trimEnd());
      rest = { chords: rest.chords.slice(at), words: rest.words.slice(at) };
    }
    if (rest.chords !== "") {
      chords.push(rest.chords);
      words.push("");
      // Chords alone, as in a part without singing, need no line for words.
      if (rest.words.trim() === "") continue;
    }
    chords.push("");
    words.push(rest.words);
  }
  return { chords: chords.join("\n"), words: words.join("\n") };
}

/** The places of the chords on the circle of fifths, written as " 0 1 11 ". */
export function placesOf(text: string): string {
  const chords = new Set<string>();
  for (const part of text.split("[").slice(1)) {
    chords.add(part.slice(0, Math.max(0, part.indexOf("]"))));
  }
  let places = " ";
  for (const chord of [...chords]) {
    const key = keyOfChord(chord);
    if (key !== "") places += `${placeOf(key)} `;
  }
  return places;
}

/** What is missing before the text can be kept as a song, or "". */
export function problemWith(text: string): string {
  if (titleOf(text) === "") {
    return "Name the song at the top, as in {title: My song}.";
  }
  if (keyOf(text) === "") {
    return "Name its key at the top, as in {key: G} or {key: Am}.";
  }
  if (!text.includes("[")) return "Put a chord in brackets, as in [G]Hello.";
  if (text.length > MAX_LETTERS || text.split("[").length > MAX_CHORDS) {
    return "This is too long for one sheet. Leave out a part that repeats.";
  }
  return "";
}
