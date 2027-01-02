/** Decides when the metronome clicks. All times are seconds of one clock. */

/** The next beat that has not been handed out yet. */
export interface Pulse {
  /** When it begins. */
  at: number;

  /** Its place in the bar, from 0. */
  place: number;
}

/**
 * Hands out the beats that begin before `until` and moves `pulse` past them.
 * Each beat is placed from the one before it and not from the time of the
 * call, so calls that come late do not make the metronome slow. Beats that
 * were over before `now` are counted in the bar and left out of the result.
 */
export function takeBeats(
  pulse: Pulse,
  now: number,
  until: number,
  tempo: number,
  beats: number,
): Pulse[] {
  const due: Pulse[] = [];
  while (pulse.at < until) {
    if (pulse.at >= now) due.push({ ...pulse });
    pulse.at += 60 / tempo;
    pulse.place = (pulse.place + 1) % beats;
  }
  return due;
}
