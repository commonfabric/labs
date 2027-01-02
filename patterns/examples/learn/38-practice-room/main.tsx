/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A practice room for people who learn the same pieces. A metronome keeps the
 * beat and measures the time, a log keeps what each person practiced, and each
 * piece shows how far everybody is on the way to its tempo.
 *
 * New here: a guest frame, which is a small web page inside this one. It does
 * the one thing that a native view cannot, a sound at an exact time. A contract
 * names all that the two tell each other.
 */

import {
  guest,
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../join.tsx";
import { nameOf, type Person } from "../people.ts";
import type { MetronomeContract } from "./contract.ts";
import {
  addPiece,
  choose,
  clearEntry,
  clearPiece,
  closeForm,
  forget,
  openForm,
  pickBeats,
  save,
  setTempo,
  slide,
  type State,
  step,
  stopped,
  typeGoal,
  typeMinutes,
  typeNote,
  typeTitle,
} from "./handlers.ts";
import {
  ahead,
  dayName,
  duration,
  FASTEST,
  minutesOf,
  type Piece,
  type Practice,
  progress,
  reached,
  SLOWEST,
  tempoName,
} from "./practice.ts";

/**
 * The frame gets `tempo`, `beats` and the colors of the theme, and it can send
 * `stopped`. It can read nothing else of this page, and it has no network.
 */
const Metronome = guest<MetronomeContract>({
  document: "./index.html",
  script: "./guest.js",
});

const CARD =
  "display:grid;gap:0.9rem;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-surface)";
const COLUMN = "display:grid;gap:1rem;flex:1 1 20rem;min-width:0";
const H2 = "margin:0;font-size:1.05rem;font-weight:600";
const QUIET = "margin:0;color:var(--cf-theme-color-text-muted)";
const ROW = "display:flex;flex-wrap:wrap;gap:0.6rem;align-items:center";
/** Enter submits a form only from a native field and with a native button. */
const FIELD =
  "box-sizing:border-box;min-width:0;min-height:2.125rem;padding:0 0.6rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-background);color:inherit;font-family:inherit;font-size:1rem";
const SUBMIT =
  "min-height:2.125rem;padding:0 0.75rem;border:0;border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-family:inherit;font-size:0.8125rem;cursor:pointer";

/**
 * People at the same tempo stand beside each other. In the second half of the way
 * they line up to the left, so that nobody stands outside the card.
 */
function markerStyle(percent: number, place: number): string {
  const side = percent > 50 ? -1 : 1;
  return `position:absolute;top:0;margin-left:${
    side * place * 0.9 - 0.75
  }rem;transition:left 0.4s;left:${percent}%`;
}

/** Where everybody is on the way from the start of a piece to its goal. */
const Track = pattern(
  (s: PatternState<{ piece: Piece; people: Person[]; log: Practice[] }>) => {
    const log = s.log.filter((entry) => entry.piece === s.piece);
    const tempos = s.people.map((person) => reached(log, s.piece, person));
    return {
      [UI]: (
        <div style="position:relative;height:1.5rem;margin:0 1.4rem">
          <div style="position:absolute;left:0;right:0;top:0.65rem;height:0.2rem;background-color:var(--cf-theme-color-border)" />
          {s.people.map((person) => {
            const place = s.people.indexOf(person);
            return (
              <div
                style={markerStyle(
                  progress(s.piece, tempos[place] ?? s.piece.start),
                  ahead(tempos, place),
                )}
              >
                <cf-avatar size="sm" name={nameOf(person)} />
              </div>
            );
          })}
        </div>
      ),
    };
  },
);

/** One pixel for each minute of a day, up to half an hour. */
function barStyle(minutes: number): string {
  const height = Math.max(3, Math.min(32, minutes));
  const color = minutes > 0 ? "primary" : "border";
  return `width:0.55rem;border-radius:2px;height:${height}px;background-color:var(--cf-theme-color-${color})`;
}

function pieceStyle(chosen: boolean): string {
  const line = chosen ? "var(--cf-theme-color-primary)" : "transparent";
  const fill = chosen ? "var(--cf-theme-color-primary-subtle)" : "transparent";
  return `display:flex;justify-content:space-between;gap:0.75rem;padding:0.5rem 0.7rem;text-align:left;color:inherit;cursor:pointer;border-radius:var(--cf-theme-border-radius);border:1px solid ${line};background-color:${fill}`;
}

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const me = s.people.find((p) => p.principal === viewer);
  const role = myRole();
  const canAdd = role === "owner" || role === "writer";
  const piece = s.pieces.find((p) => p === s.chosen) ?? s.pieces.at(0);
  // A tab that has not moved the metronome begins where its person left off.
  const tempo = s.tempo ??
    (piece === undefined ? 60 : reached(s.log, piece, me));
  // What this tab typed for another piece waits until that one is chosen again.
  const own = s.entryFor === piece;
  const seconds = own ? s.seconds : 0;
  const minutes = own ? s.minutes : "";
  const beats = piece === undefined ? 4 : piece.beats;

  const mine = s.log.filter((entry) => entry.by === me);
  const week = s.log.filter((entry) => entry.day > utcDay - 7);

  const pick = choose(s);
  const set = setTempo(s);
  const change = step(s);
  const store = save(s);
  const drop = forget(s);
  const add = addPiece(s);

  return {
    tempo,
    beats,
    pieces: s.pieces,
    log: s.log,
    minutes,
    join: join(s),
    choose: pick,
    setTempo: set,
    step: change,
    stopped: stopped(s),
    slide: slide(s),
    save: store,
    pickBeats: pickBeats(s),
    addPiece: add,
    forget: drop,
    [TITLE]: "Practice room",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#8a4b1f", dark: "#eab07c" } }}>
        <div style="display:grid;gap:1rem;box-sizing:border-box;width:100%;max-width:62rem;margin:0 auto;padding:1.25rem 1rem 3rem">
          <header style="display:flex;flex-wrap:wrap;gap:0.75rem;align-items:center;justify-content:space-between">
            <h1 style="margin:0;font-size:1.6rem">Practice room</h1>
          </header>

          <Join
            why="Join to keep a log. The others see your name beside it."
            people={s.people}
            profile={s.profile}
            join={join(s)}
          />

          <div style="display:flex;flex-wrap:wrap;gap:1rem;align-items:flex-start">
            <div style={COLUMN}>
              <section style={CARD} aria-label="Metronome">
                <h2 style={H2}>{piece?.title ?? "Metronome"}</h2>
                <div style="display:flex;align-items:center;justify-content:space-between;gap:0.5rem">
                  <cf-button
                    size="lg"
                    variant="outline"
                    aria-label="Slower"
                    onClick={() =>
                      change({ from: tempo, by: -4 })}
                  >
                    −4
                  </cf-button>
                  <p
                    role="status"
                    aria-label="Tempo"
                    style="margin:0;text-align:center"
                  >
                    <strong style="display:block;font-size:3.25rem;line-height:1">
                      {tempo}
                    </strong>
                    <span style={QUIET}>{tempoName(tempo)}</span>
                  </p>
                  <cf-button
                    size="lg"
                    variant="outline"
                    aria-label="Faster"
                    onClick={() => change({ from: tempo, by: 4 })}
                  >
                    +4
                  </cf-button>
                </div>
                <cf-input
                  type="range"
                  aria-label="Beats in a minute"
                  min={`${SLOWEST}`}
                  max={`${FASTEST}`}
                  value={`${tempo}`}
                  oncf-input={(e) => slide(s)({ value: e.value })}
                />
                {
                  /* A frame has no height of its own. The element around it
                    gives it one. */
                }
                <div style="height:176px">
                  <Metronome
                    title="Metronome"
                    tempo={tempo}
                    beats={beats}
                    onStopped={stopped(s)}
                  />
                </div>
              </section>

              <section style={CARD} aria-label="Log your practice">
                <h2 style={H2}>Log your practice</h2>
                <p style={QUIET}>
                  {seconds > 0
                    ? `The metronome ran for ${duration(seconds)}.`
                    : "The metronome fills in the minutes when you stop it."}
                  {" "}
                  Your tempo is {tempo}.
                </p>
                {!own && s.entryFor !== undefined &&
                  (s.minutes !== "" || s.note !== "") && (
                  <p role="status" aria-label="Not saved yet" style={QUIET}>
                    What you wrote for {s.entryFor.title} is not saved yet.
                  </p>
                )}
                <form
                  role="form"
                  aria-label="Practice"
                  onSubmit={clearEntry(s)}
                  style={ROW}
                >
                  <input
                    type="number"
                    aria-label="Minutes"
                    placeholder="Minutes"
                    value={minutes}
                    onInput={typeMinutes(s)}
                    style={`width:7rem;${FIELD}`}
                  />
                  <input
                    aria-label="Note"
                    placeholder="What to work on next"
                    value={own ? s.note : ""}
                    onInput={typeNote(s)}
                    style={`flex:1 1 12rem;${FIELD}`}
                  />
                  {piece !== undefined && me !== undefined && (
                    <button
                      type="submit"
                      style={SUBMIT}
                      onClick={() =>
                        store({
                          piece,
                          tempo,
                        })}
                    >
                      Save practice
                    </button>
                  )}
                </form>
                {me === undefined && (
                  <p style={QUIET}>Join the room to keep a log.</p>
                )}
              </section>
            </div>

            <div style={COLUMN}>
              <section style={CARD} aria-label="Pieces">
                <h2 style={H2}>Pieces</h2>
                {s.pieces.map((p) => (
                  <div style="display:grid;gap:0.5rem">
                    <button
                      type="button"
                      aria-label={`${p.title}, ${
                        reached(mine, p, me)
                      } of ${p.goal}`}
                      aria-pressed={p === piece}
                      onClick={() => pick({ piece: p })}
                      style={pieceStyle(p === piece)}
                    >
                      <strong>{p.title}</strong>
                      <span style="white-space:nowrap">
                        {reached(mine, p, me)} of {p.goal}
                      </span>
                    </button>
                    <Track piece={p} people={s.people} log={s.log} />
                  </div>
                ))}
                {canAdd && !s.adding && (
                  <cf-button variant="ghost" onClick={openForm(s)}>
                    Add a piece
                  </cf-button>
                )}
                {canAdd && s.adding && (
                  <form
                    role="form"
                    aria-label="New piece"
                    onSubmit={clearPiece(s)}
                    style={ROW}
                  >
                    <input
                      aria-label="Title"
                      placeholder="Title and composer"
                      value={s.newTitle}
                      onInput={typeTitle(s)}
                      style={`flex:1 1 100%;${FIELD}`}
                    />
                    <input
                      type="number"
                      aria-label="Goal"
                      placeholder="Goal tempo"
                      value={s.newGoal}
                      onInput={typeGoal(s)}
                      style={`width:8rem;${FIELD}`}
                    />
                    <select
                      aria-label="Beats in a bar"
                      value={s.newBeats}
                      onChange={(e) => pickBeats(s)({ value: e.value })}
                    >
                      <option value="2">2 beats</option>
                      <option value="3">3 beats</option>
                      <option value="4">4 beats</option>
                      <option value="6">6 beats</option>
                    </select>
                    <button
                      type="submit"
                      style={SUBMIT}
                      onClick={() =>
                        add({
                          start: tempo,
                        })}
                    >
                      Add
                    </button>
                    <cf-button variant="ghost" onClick={closeForm(s)}>
                      Cancel
                    </cf-button>
                    <p style={QUIET}>
                      Everybody starts at{" "}
                      {tempo}, the tempo of the metronome, or at the goal if
                      that is slower.
                    </p>
                  </form>
                )}
              </section>

              {s.people.length > 0 && (
                <section style={CARD} aria-label="The last seven days">
                  <h2 style={H2}>The last seven days</h2>
                  {s.people.map((person) => (
                    <div style="display:flex;align-items:center;gap:0.6rem">
                      <cf-avatar size="sm" name={nameOf(person)} />
                      <span style="flex:1">{nameOf(person)}</span>
                      <div
                        aria-hidden="true"
                        style="display:flex;align-items:flex-end;gap:3px;height:2rem"
                      >
                        {[6, 5, 4, 3, 2, 1, 0].map((ago) => (
                          <span
                            style={barStyle(
                              minutesOf(week, person, utcDay - ago),
                            )}
                          />
                        ))}
                      </div>
                      <span style="min-width:4.5rem;text-align:right">
                        {minutesOf(week, person)} min
                      </span>
                    </div>
                  ))}
                </section>
              )}

              {s.log.length > 0 && (
                <section style={CARD} aria-label="Log">
                  <h2 style={H2}>Log</h2>
                  {s.log.length > 20 && (
                    <p style={QUIET}>The latest 20 of {s.log.length}</p>
                  )}
                  {s.log.toReversed().slice(0, 20).map((entry) => {
                    // A button takes only a label that everybody here may read.
                    // So the label comes before the names, which can be private.
                    const label = `Remove ${entry.piece.title}`;
                    return (
                      <div style="display:flex;gap:0.6rem;align-items:flex-start">
                        <cf-avatar size="sm" name={nameOf(entry.by)} />
                        <div style="flex:1">
                          <div>
                            {nameOf(entry.by)}: {entry.piece.title}
                          </div>
                          <div style={QUIET}>
                            {dayName(entry.day, utcDay)}, {entry.minutes} min at
                            {" "}
                            {entry.tempo}
                          </div>
                          {entry.note !== "" && <div>{entry.note}</div>}
                        </div>
                        {/* Closed, so that a double click removes one entry. */}
                        {entry.by.principal === viewer && (
                          <details style="text-align:right">
                            <summary style={QUIET}>More</summary>
                            <cf-button
                              size="sm"
                              variant="outline"
                              aria-label={label}
                              onClick={() => drop({ entry })}
                            >
                              Remove
                            </cf-button>
                          </details>
                        )}
                      </div>
                    );
                  })}
                </section>
              )}
            </div>
          </div>
        </div>
      </cf-theme>
    ),
  };
});
