/** Names of notes and chords, and how they change when a song moves. */

/** The white keys of a piano, with a dot for each black key between them. */
const KEYS = "C.D.EF.G.A.B";
const LETTERS = "CDEFGAB";

/** How many half steps a note such as "Bb" lies above C, from 0 to 11. */
function heightOf(note: string): number {
  const sign = note.charAt(1);
  const change = sign === "#" ? 1 : sign === "b" ? -1 : 0;
  return (KEYS.indexOf(note.charAt(0)) + change + 12) % 12;
}

/** The usual name of the key that many half steps above C. */
function keyAt(height: number, minor: boolean): string {
  const names = minor
    ? "Cm C#m Dm Ebm Em Fm F#m Gm G#m Am Bbm Bm"
    : "C Db D Eb E F F# G Ab A Bb B";
  return names.split(" ")[height % 12] ?? "";
}

/** The key that a song gets when it moves up by that many half steps. */
export function keyAfter(key: string, steps: number): string {
  // A song that goes back to its own key gets back the name that it had.
  if (steps % 12 === 0) return key;
  return keyAt(heightOf(key) + steps, key.endsWith("m"));
}

/**
 * Moves one note as far as `from` is from `to`. The letter moves as well as the
 * sound: a third above the key stays a third, so D in the key of Bb becomes C#
 * in the key of A and not Db.
 */
function noteAfter(note: string, from: string, to: string): string {
  const letters = LETTERS.indexOf(note.charAt(0)) +
    LETTERS.indexOf(to.charAt(0)) - LETTERS.indexOf(from.charAt(0));
  const letter = LETTERS.charAt((letters + 7) % 7);
  const height = (heightOf(note) + heightOf(to) - heightOf(from) + 12) % 12;
  const change = (height - KEYS.indexOf(letter) + 12) % 12;
  if (change === 0) return letter;
  if (change === 1) return `${letter}#`;
  if (change === 11) return `${letter}b`;
  // A double sharp or a double flat is hard to read. Use the plain name.
  return keyAt(height, false);
}

interface Chord {
  note: string;

  /** What follows the note, such as "m7". It does not change in another key. */
  kind: string;

  /** The note after a slash, or an empty text. */
  bass: string;
}

/**
 * Reads a chord such as "F#m7" or "C/E". Other words in brackets, such as
 * "Chorus", give `undefined`.
 */
function readChord(text: string): Chord | undefined {
  // This first look is cheap, and the expression below is not.
  if (!LETTERS.includes(text.charAt(0))) return undefined;
  const found = text.replaceAll("♯", "#").replaceAll("♭", "b").match(
    /^([A-G][#b]?)((?:maj|min|dim|aug|sus|add|no|[mM°ø+()-]|\/?[#b]?\d+)*)(?:\/([A-G][#b]?))?$/,
  );
  if (!found) return undefined;
  return { note: found[1], kind: found[2], bass: found[3] ?? "" };
}

/** Moves a chord. What is no chord stays as it is. */
export function chordAfter(text: string, from: string, to: string): string {
  const chord = readChord(text);
  if (chord === undefined) return text;
  const { note, kind, bass } = chord;
  return noteAfter(note, from, to) + kind +
    (bass === "" ? "" : `/${noteAfter(bass, from, to)}`);
}

/** The key that has this chord as its first one: "Am" for "Am7/G". */
export function keyOfChord(text: string): string {
  const chord = readChord(text);
  if (chord === undefined) return "";
  const minor = chord.kind.startsWith("m") && !chord.kind.startsWith("maj");
  return minor ? `${chord.note}m` : chord.note;
}

/**
 * The place of a key on the circle of fifths, from 0 for C at the top to 11 for
 * F. Seven half steps lead to the next place. A minor key has the place of the
 * major key with the same notes, as Am has the place of C.
 */
export function placeOf(key: string): number {
  return (heightOf(key) + (key.endsWith("m") ? 3 : 0)) * 7 % 12;
}

/** How far a song has to move up to reach a place on the circle. */
export function stepsTo(place: number, key: string): number {
  return (place - placeOf(key) + 12) * 7 % 12;
}
