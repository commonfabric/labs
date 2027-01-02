/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The songs of one rehearsal and who sings them. It is a part of its own because
 * its lists could not use the rehearsal around them on the page, as in 26. It
 * also keeps the names away from the buttons of the page, since a name can come
 * from a private profile.
 */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Person } from "../../people.ts";
import {
  type Answer,
  comers,
  isNeeded,
  namesOf,
  type Planned,
  type Rehearsal,
  type Singer,
  type Song,
} from "./choir.ts";
import { choice, line, quiet, stave, voiceBox } from "./styles.ts";

interface ProgrammeInput {
  rehearsal: Rehearsal;
  songs: Song[];
  planned: Planned[];
  people: Person[];
  singers: Singer[];
  answers: Answer[];

  /** Whether the viewer leads the choir and chooses the songs. */
  canPlan: boolean;
  plan: Verb<{ rehearsal: Rehearsal; song: Song; on: boolean }>;
}

export const Programme = pattern((p: PatternState<ProgrammeInput>) => {
  const number = p.rehearsal.number;
  const entries = p.planned.filter((e) => e.rehearsal === p.rehearsal.number);
  const choices = p.songs.filter((song) => song.resting !== true);
  return {
    [UI]: (
      <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:0.75rem">
        {entries.length === 0 && <p style={quiet}>No songs are chosen yet.</p>}
        {entries.map((entry) => {
          const song = p.songs.find((one) => one.number === entry.song);
          return song !== undefined && (
            <div style={stave}>
              <span style="flex:1;min-width:0;overflow-wrap:anywhere">
                {song.title}
              </span>
              <span style={quiet}>{song.voices}</span>
            </div>
          );
        })}
        <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(7.5rem, 1fr));gap:0.5rem">
          {["Soprano", "Alto", "Tenor", "Bass"].map((voice) => {
            const here = comers(p.singers, p.answers, number, voice);
            const needed = isNeeded(p.songs, p.planned, number, voice);
            return (
              <div style={voiceBox(needed && here.length === 0)}>
                <div style="display:flex;justify-content:space-between;gap:0.5rem">
                  <span>{voice}</span>
                  <strong>{here.length}</strong>
                </div>
                <span style="font-size:0.875rem">
                  {here.length > 0
                    ? namesOf(p.people, here)
                    : needed
                    ? "⚠️ Nobody yet"
                    : "No part"}
                </span>
              </div>
            );
          })}
        </div>
        {p.canPlan && (
          <details>
            <summary>Choose the songs</summary>
            <div style={`${line};padding-top:0.75rem`}>
              {choices.map((song) => {
                const on = entries.some((e) => e.song === song.number);
                return (
                  <button
                    type="button"
                    aria-pressed={on}
                    style={choice(on)}
                    onClick={() =>
                      p.plan({ rehearsal: p.rehearsal, song, on: !on })}
                  >
                    {song.title}
                  </button>
                );
              })}
            </div>
          </details>
        )}
      </div>
    ),
  };
});
