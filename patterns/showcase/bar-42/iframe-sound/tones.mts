/** Turns the written notes into tones with times. It makes no sound itself. */

export interface Tone {
  /** 1 to 5 from the sopranos down. */
  voice: number;

  /** Beats from the first beat that is played. */
  at: number;
  beats: number;
  pitch: number;
}

/** Every note that sounds in the bars, cut where the bars begin and end. */
export function tones(notes: string, from: number, to: number): Tone[] {
  const first = (from - 1) * 3;
  const last = to * 3;
  return notes.split("|").flatMap((line, v) =>
    line.split(";").flatMap((note) => {
      const [start, beats, pitch] = note.split(",").map(Number);
      const at = Math.max(start, first);
      const end = Math.min(start + beats, last);
      return end > at
        ? [{ voice: v + 1, at: at - first, beats: end - at, pitch }]
        : [];
    })
  );
}

/** The note that a voice starts with at or after a bar. */
export function firstNote(
  notes: string,
  from: number,
  voice: number,
): Tone | undefined {
  return tones(notes, from, 1000).filter((t) => t.voice === voice)
    .sort((a, b) => a.at - b.at)[0];
}

export function hertz(pitch: number): number {
  return 440 * 2 ** ((pitch - 69) / 12);
}
