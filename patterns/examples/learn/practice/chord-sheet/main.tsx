/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A folder of songs with their chords. A song moves to another key for a voice
 * that is higher or lower, and the chords move with it.
 *
 * Practice for level 4. Uses what 05, 08, 13 and 16 show. `chords.ts` moves a
 * chord, `song-text.ts` reads a song, and `starters.ts` holds the first songs.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { keyAfter, stepsTo } from "./chords.ts";
import {
  keyOf,
  moved,
  placesOf,
  problemWith,
  sheetOf,
  subtitleOf,
  titleOf,
} from "./song-text.ts";
import type { Starters } from "./starters.ts";
import { keyStyle, layerStyle, tabStyle } from "./styles.ts";

/** A song is one text. The sheet is made from it when the page needs one. */
interface Song {
  text: string;
}

interface State {
  songs: Default<Song[], Starters>;

  /** The song on the page. Without one, the page shows the first. */
  open: PerSession<Song | undefined>;

  /** How many half steps this tab has moved the song up, from 0 to 11. */
  steps: PerSession<Default<number, 0>>;

  /** The text in the editor. Without one, nobody is writing. */
  draft: PerSession<string | undefined>;

  /** The song that the editor changes. Without one, it writes a new song. */
  editing: PerSession<Song | undefined>;

  /** The text of the song that was removed last. */
  removed: PerSession<string | undefined>;
}

const BLANK =
  "{title: }\n{key: C}\n\n[C]Put each chord be[G7]fore its syllable,\n[F]in square [C]brackets.\n\n{comment: Chorus}\n";

const openSong = handler<{ song: Song }, State>(({ song }, s) => {
  s.open = song;
  s.steps = 0;
});

/** The event holds the change, so that three quick presses count three times. */
const move = handler<{ by: number }, State>(({ by }, s) => {
  s.steps = (s.steps + by + 12) % 12;
});

const moveTo = handler<{ steps: number }, State>(({ steps }, s) => {
  s.steps = steps;
});

/**
 * Writes the song down in the key on the page, for everybody. The event holds
 * the key and not the steps. So two people who do this at once do not move the
 * song twice.
 */
const keepKey = handler<{ song: Song; key: string }, State>((e, s) => {
  const home = keyOf(e.song.text);
  const steps = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
  if (!steps.some((step) => keyAfter(home, step) === e.key)) {
    throw new Error("A song cannot move to this key.");
  }
  e.song.text = moved(e.song.text, e.key);
  s.steps = 0;
});

const writeNew = handler<void, State>((_, s) => {
  s.editing = undefined;
  s.draft = BLANK;
});

const change = handler<{ song: Song }, State>(({ song }, s) => {
  s.editing = song;
  s.draft = song.text;
});

const write = handler<{ text: string }, State>(({ text }, s) => {
  s.draft = text;
});

const stopWriting = handler<void, State>((_, s) => {
  s.draft = undefined;
});

/**
 * The button sends no text, and the handler takes the stored draft. What the page
 * shows can lack the last letter if somebody presses right after typing it.
 */
const save = handler<{ text?: string }, State>((event, s) => {
  const text = event.text ?? s.draft;
  // The second of two quick presses finds no draft.
  if (text === undefined) return;
  if (problemWith(text) !== "") throw new Error("The song is not complete.");
  const song = s.editing;
  // Somebody else can remove the song meanwhile. Then the field is undefined
  // too, and the text becomes a new song.
  if (song === undefined) {
    // The page reads the title of each song, and its work has a limit.
    if (s.songs.length >= 100) throw new Error("A folder holds 100 songs.");
    s.songs.push({ text });
    s.open = s.songs.at(-1);
  } else {
    song.text = text;
    s.open = song;
  }
  s.steps = 0;
  s.draft = undefined;
});

const remove = handler<{ song: Song }, State>(({ song }, s) => {
  s.removed = song.text;
  s.songs.remove(song);
  s.open = undefined;
  s.steps = 0;
});

const putBack = handler<void, State>((_, s) => {
  if (s.removed === undefined) return;
  s.songs.push({ text: s.removed });
  s.open = s.songs.at(-1);
  s.steps = 0;
  s.removed = undefined;
});

function distance(steps: number): string {
  if (steps === 0) return "as it is written";
  if (steps === 1) return "1 half step up";
  if (steps === 11) return "1 half step down";
  return steps <= 6
    ? `${steps} half steps up`
    : `${12 - steps} half steps down`;
}

export default pattern((s: PatternState<State>) => {
  const song = s.open ?? s.songs.at(0);
  const written = song?.text ?? "";
  const home = keyOf(written);
  const key = keyAfter(home, s.steps);
  const text = moved(written, key);
  const sheet = sheetOf(text);
  const used = placesOf(text);
  const draft = s.draft ?? "";
  const problem = problemWith(draft);
  const places = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
  return {
    titles: s.songs.map((one) => titleOf(one.text)),
    key,
    chords: sheet.chords,
    words: sheet.words,
    songs: s.songs,
    move: move(s),
    keepKey: keepKey(s),
    save: save(s),
    [TITLE]: song === undefined ? "Chord sheet" : titleOf(written),
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#6a3d9a", dark: "#cbb0f2" } }}>
        <div style="box-sizing:border-box;width:100%;max-width:64rem;margin:0 auto;padding:1rem 1rem 3rem">
          {s.draft !== undefined
            ? (
              <section
                aria-label="Editor"
                style="display:grid;gap:0.75rem;max-width:40rem"
              >
                <h1 style="margin:0;font-size:1.5rem">
                  {s.editing === undefined ? "A new song" : "Change the song"}
                </h1>
                <cf-textarea
                  aria-label="Song"
                  rows={18}
                  value={draft}
                  oncf-input={(e) => write(s)({ text: e.value })}
                />
                <p role="status" style="margin:0">
                  {problem === "" ? `In the key of ${keyOf(draft)}.` : problem}
                </p>
                <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                  <cf-button
                    color="primary"
                    variant="solid"
                    disabled={problem !== ""}
                    onClick={() =>
                      save(s)({})}
                  >
                    Keep this song
                  </cf-button>
                  <cf-button variant="ghost" onClick={stopWriting(s)}>
                    Cancel
                  </cf-button>
                </div>
              </section>
            )
            : (
              <div>
                <nav
                  aria-label="Songs"
                  style="display:flex;flex-wrap:wrap;align-items:flex-end;gap:0 0.25rem"
                >
                  {s.songs.map((one) => (
                    <button
                      type="button"
                      aria-pressed={one === song}
                      style={tabStyle(one === song)}
                      onClick={() => openSong(s)({ song: one })}
                    >
                      {titleOf(one.text)}
                    </button>
                  ))}
                  <cf-button variant="ghost" size="lg" onClick={writeNew(s)}>
                    + New song
                  </cf-button>
                </nav>
                {s.removed !== undefined && (
                  <div
                    role="status"
                    style="display:flex;align-items:center;gap:0.5rem;padding:0.5rem 0.75rem"
                  >
                    <span style="min-width:0;overflow-wrap:anywhere">
                      {titleOf(s.removed)} is out of the folder.
                    </span>
                    <cf-button variant="outline" onClick={putBack(s)}>
                      Put it back
                    </cf-button>
                  </div>
                )}
                {song === undefined
                  ? <p>The folder is empty. Write down a song that you know.</p>
                  : (
                    <div style="display:flex;flex-wrap:wrap;align-items:flex-start;gap:1.5rem">
                      <article
                        aria-label="Sheet"
                        style="box-sizing:border-box;flex:1000 1 21rem;min-width:0;padding:1.25rem 0.75rem;background-color:var(--cf-theme-color-surface);border:1px solid var(--cf-theme-color-border);border-radius:0 0 0.5rem 0.5rem"
                      >
                        <h1 style="margin:0;font-size:1.5rem;overflow-wrap:anywhere">
                          {titleOf(text)}
                        </h1>
                        <p style="margin:0.25rem 0 1rem;color:var(--cf-theme-color-text-muted)">
                          {subtitleOf(text)}
                        </p>
                        <div style="display:flex;align-items:center;gap:0.75rem;margin:0 0 1.25rem">
                          <cf-button
                            variant="outline"
                            size="lg"
                            aria-label="Half a step down"
                            onClick={() => move(s)({ by: -1 })}
                          >
                            −
                          </cf-button>
                          <div
                            role="status"
                            style="min-width:8.5rem;text-align:center"
                          >
                            <strong style="display:block">Key of {key}</strong>
                            <small>{distance(s.steps)}</small>
                          </div>
                          <cf-button
                            variant="outline"
                            size="lg"
                            aria-label="Half a step up"
                            onClick={() => move(s)({ by: 1 })}
                          >
                            +
                          </cf-button>
                        </div>
                        <div style="display:grid;overflow-x:auto">
                          <div
                            aria-label="Words"
                            style={layerStyle}
                          >
                            {sheet.words}
                          </div>
                          <div
                            aria-label="Chords"
                            style={`${layerStyle};font-weight:700;color:var(--cf-theme-color-primary)`}
                          >
                            {sheet.chords}
                          </div>
                        </div>
                      </article>
                      <section
                        aria-label="Keys"
                        style="flex:1 1 18rem;min-width:0;display:grid;justify-items:center;gap:1rem;padding:1rem 0"
                      >
                        <div style="position:relative;width:18rem;height:18rem">
                          <div style="position:absolute;inset:10%;border:1px solid var(--cf-theme-color-border);border-radius:50%" />
                          {places.map((place) => {
                            const steps = stepsTo(place, home);
                            const name = keyAfter(home, steps);
                            return (
                              <button
                                type="button"
                                aria-label={`Key of ${name}`}
                                aria-pressed={steps === s.steps}
                                style={keyStyle(
                                  place,
                                  steps === s.steps,
                                  used.includes(` ${place} `),
                                )}
                                onClick={() => moveTo(s)({ steps })}
                              >
                                {name}
                              </button>
                            );
                          })}
                        </div>
                        <p style="margin:0;max-width:18rem;font-size:0.875rem;color:var(--cf-theme-color-text-muted)">
                          Press a key to move the song there. A ring marks the
                          chords that the song uses. Am shares the place of C,
                          and Em that of G.
                        </p>
                        <div style="display:flex;flex-wrap:wrap;justify-content:center;gap:0.5rem">
                          {s.steps !== 0 && (
                            <cf-button
                              color="primary"
                              variant="solid"
                              onClick={() => keepKey(s)({ song, key })}
                            >
                              Write it down in this key
                            </cf-button>
                          )}
                          <cf-button
                            variant="outline"
                            onClick={() => change(s)({ song })}
                          >
                            Change the song
                          </cf-button>
                          <cf-button
                            variant="ghost"
                            onClick={() => remove(s)({ song })}
                          >
                            Take it out
                          </cf-button>
                        </div>
                      </section>
                    </div>
                  )}
              </div>
            )}
        </div>
      </cf-theme>
    ),
  };
});
