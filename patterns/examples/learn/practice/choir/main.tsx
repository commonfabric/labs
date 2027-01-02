/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A choir plans its rehearsals, and each singer keeps notes on the songs that
 * nobody else can read.
 *
 * Practice for level 8. Uses what 11, 18, 21, 26 and 36 show.
 *
 * What is protected: the server sends a note only to the person who wrote it. The
 * other singers and the owners get an empty list, here and with `cf read`. So
 * they cannot tell whether somebody has a note. Nobody can replace the notes with
 * `cf bind`, and the server refuses a new version of this pattern that gives the
 * stored notes more readers.
 *
 * What is not protected:
 * - An owner can install a version that sends the next note somewhere else.
 *   Whoever writes here has to trust the owners with what they type.
 * - An owner can take the space back to an earlier state with `cf recover`. The
 *   notes go back with it, and the owner still cannot read them.
 * - An owner sees in `cf history` when something changed in the space, but not
 *   who changed what.
 * - Everybody in the space sees who sings what, and who comes.
 * - People choose their own names, so somebody could call themselves Ben.
 * - Whoever runs the server can read what it stores.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../../join.tsx";
import { nameOf } from "../../people.ts";
import {
  comers,
  dayOf,
  inWords,
  isNeeded,
  isOver,
  type State,
  type Voice,
} from "./choir.ts";
import {
  addRehearsal,
  addSong,
  answer,
  chooseVoice,
  clearRehearsal,
  clearSong,
  closeNote,
  loadNote,
  openNote,
  plan,
  saveNote,
  setCancelled,
  setResting,
  toggleVoice,
  typeDay,
  typePlace,
  typeTime,
  typeTitle,
  writeNote,
} from "./handlers.ts";
import { MyNote } from "./my-note.tsx";
import { Programme } from "./programme.tsx";
import { WhoSings } from "./who-sings.tsx";
import {
  card,
  choice,
  column,
  field,
  heading,
  line,
  quiet,
  songRow,
  submit,
} from "./styles.ts";

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const role = myRole();
  const leads = role === "owner";
  const canWrite = role === "owner" || role === "writer";
  // Somebody who can only read now may have joined before. They get no controls.
  const joined = canWrite && s.people.some((p) => p.principal === viewer);
  const voice = s.singers.find((x) => x.by === viewer)?.voice ?? "";
  const voices: Voice[] = ["Soprano", "Alto", "Tenor", "Bass"];

  const coming = s.rehearsals
    .map((rehearsal) => ({ rehearsal, day: dayOf(rehearsal, utcDay) }))
    .filter((c) => !isOver(c.day, utcDay))
    .toSorted((a, b) =>
      a.day - b.day ||
      (a.rehearsal.time < b.rehearsal.time
        ? -1
        : a.rehearsal.time > b.rehearsal.time
        ? 1
        : 0)
    );
  // A song that rests stays here while this person writes a note on it. The
  // field would take along what is not saved yet.
  const songs = s.songs.filter((song) =>
    song.resting !== true || song.number === s.editing
  );
  const resting = s.songs.filter((song) => song.resting === true);

  // There is one draft, and opening a second note would replace what is in it.
  // So the other buttons go until this note is closed.
  const writing = songs.some((song) => song.number === s.editing);

  const joinHere = join(s);
  const choose = chooseVoice(s);
  const say = answer(s);
  const planSong = plan(s);
  const cancel = setCancelled(s);
  const rest = setResting(s);
  const load = loadNote(s);
  const open = openNote(s);
  const save = saveNote(s);
  const toggle = toggleVoice(s);

  return {
    people: s.people.map((p) => ({ name: nameOf(p) })),
    singers: s.singers,
    songs: s.songs,
    rehearsals: coming.map(({ rehearsal, day }) => ({
      rehearsal,
      when: `${inWords(day, utcDay)}, ${rehearsal.time}`,
      voices: voices.map((one) =>
        `${one} ${comers(s.singers, s.answers, rehearsal.number, one).length}`
      ).join(", "),
      missing: voices.filter((one) =>
        isNeeded(s.songs, s.planned, rehearsal.number, one) &&
        comers(s.singers, s.answers, rehearsal.number, one).length === 0
      ).join(", "),
    })),
    // The server answers each person with their own notes.
    notes: s.notes,
    join: joinHere,
    chooseVoice: choose,
    answer: say,
    addRehearsal: addRehearsal(s),
    setCancelled: cancel,
    plan: planSong,
    addSong: addSong(s),
    setResting: rest,
    [TITLE]: "Choir",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#7b2d52", dark: "#eda6c6" } }}>
        <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:2rem;box-sizing:border-box;width:100%;max-width:46rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <header style={column}>
            <h1 style="margin:0;font-size:2rem">Choir rehearsals</h1>
            {!canWrite && (
              <p style={quiet}>You can look at the plan, but not join in.</p>
            )}
          </header>
          <Join
            why="Do you sing with us? The others see your name, your voice and when you come."
            people={s.people}
            profile={s.profile}
            join={joinHere}
          />

          {joined && (
            <section aria-label="Your voice" style={column}>
              <h2 style={heading}>
                {voice === "" ? "What do you sing?" : "Your voice"}
              </h2>
              <div style={line}>
                {voices.map((one) => (
                  <button
                    type="button"
                    aria-pressed={one === voice}
                    style={choice(one === voice)}
                    onClick={() => choose({ voice: one })}
                  >
                    {one}
                  </button>
                ))}
              </div>
            </section>
          )}

          <section aria-label="Rehearsals" style={column}>
            <h2 style={heading}>Next rehearsals</h2>
            {coming.length === 0 && (
              <p style={quiet}>No rehearsal is planned.</p>
            )}
            {coming.map(({ rehearsal, day }) => {
              const words = inWords(day, utcDay);
              const off = rehearsal.cancelled === true;
              const mine = s.answers.find((a) =>
                a.rehearsal === rehearsal.number && a.by === viewer
              );
              return (
                <article aria-label={words} style={card}>
                  <div>
                    <h3 style="margin:0;font-size:1.125rem">{words}</h3>
                    <span style="overflow-wrap:anywhere">
                      {rehearsal.time}, {rehearsal.place}
                    </span>
                  </div>
                  {off && <strong role="status">Cancelled</strong>}
                  {!off && (
                    <Programme
                      rehearsal={rehearsal}
                      songs={s.songs}
                      planned={s.planned}
                      people={s.people}
                      singers={s.singers}
                      answers={s.answers}
                      canPlan={leads}
                      plan={planSong}
                    />
                  )}
                  {!off && voice !== "" && joined && (
                    <div style={line}>
                      {[true, false].map((yes) => (
                        <button
                          type="button"
                          aria-label={`${
                            yes ? "I come" : "I cannot come"
                          }: ${words}`}
                          aria-pressed={mine?.coming === yes}
                          style={choice(mine?.coming === yes)}
                          onClick={() => say({ rehearsal, coming: yes })}
                        >
                          {yes ? "I come" : "I cannot come"}
                        </button>
                      ))}
                    </div>
                  )}
                  {!off && voice === "" && joined && (
                    <p style={quiet}>Choose your voice above to answer.</p>
                  )}
                  {leads && (
                    <details>
                      <summary>{off ? "Hold it after all" : "Cancel"}</summary>
                      <div style="padding-top:0.75rem">
                        <cf-button
                          variant="outline"
                          aria-label={`${
                            off ? "Yes, hold it" : "Yes, cancel it"
                          }: ${words}`}
                          onClick={() => cancel({ rehearsal, cancelled: !off })}
                        >
                          {off ? "Yes, hold it" : "Yes, cancel it"}
                        </cf-button>
                      </div>
                    </details>
                  )}
                </article>
              );
            })}
          </section>

          <section aria-label="Songs" style={column}>
            <h2 style={heading}>Songs</h2>
            {joined && (
              <p style={quiet}>
                This page shows your notes to nobody else, not even to the
                leader.
              </p>
            )}
            {songs.map((song) => (
              <div style={songRow}>
                <div style={line}>
                  <strong style="flex:1 1 10rem;min-width:0;overflow-wrap:anywhere">
                    {song.title}
                  </strong>
                  <span style={quiet}>{song.voices}</span>
                  {joined && !writing && (
                    // One press sends two events: the button loads the note, and
                    // the form opens the field. See `loadNote`.
                    <form
                      role="form"
                      aria-label={`Open my note: ${song.title}`}
                      onSubmit={() => open({ song })}
                    >
                      <button
                        type="submit"
                        aria-label={`My note: ${song.title}`}
                        style={choice(false)}
                        onClick={() => load({ song })}
                      >
                        My note
                      </button>
                    </form>
                  )}
                </div>
                {s.editing !== song.number && (
                  <MyNote song={song} notes={s.notes} />
                )}
                {joined && s.editing === song.number && (
                  <form
                    role="form"
                    aria-label={`My note on ${song.title}`}
                    onSubmit={closeNote(s)}
                    style={column}
                  >
                    {
                      /* `oncf-change` comes once, when the person leaves the
                      field. The server has to confirm each change of a private
                      draft, and with an event for each key that is too slow. */
                    }
                    <cf-textarea
                      aria-label="My note"
                      autofocus
                      placeholder="Breathe after bar 12"
                      rows={3}
                      value={s.draft}
                      oncf-change={writeNote(s)}
                    />
                    <div style={line}>
                      <button
                        type="submit"
                        style={submit}
                        onClick={() => save({ song })}
                      >
                        Save note
                      </button>
                      <cf-button variant="ghost" onClick={closeNote(s)}>
                        Close without saving
                      </cf-button>
                    </div>
                  </form>
                )}
                {leads && (
                  <details>
                    <summary style={quiet}>Not at present</summary>
                    <cf-button
                      variant="outline"
                      aria-label={`Let it rest: ${song.title}`}
                      onClick={() => rest({ song, resting: true })}
                    >
                      Let it rest
                    </cf-button>
                  </details>
                )}
              </div>
            ))}
            {leads && resting.map((song) => (
              <div style={line}>
                <span style="flex:1;min-width:0;overflow-wrap:anywhere">
                  {song.title}, resting
                </span>
                <cf-button
                  variant="outline"
                  aria-label={`Sing again: ${song.title}`}
                  onClick={() => rest({ song, resting: false })}
                >
                  Sing it again
                </cf-button>
              </div>
            ))}
          </section>

          <WhoSings people={s.people} singers={s.singers} />

          {leads && (
            <section aria-label="For the leader" style={column}>
              <h2 style={heading}>For the leader</h2>
              <form
                role="form"
                aria-label="Plan a rehearsal"
                onSubmit={() => clearRehearsal(s)({ utcDay })}
                style={line}
              >
                <input
                  type="date"
                  aria-label="Day"
                  value={s.day}
                  onInput={typeDay(s)}
                  style={field}
                />
                <input
                  type="time"
                  aria-label="Time"
                  value={s.time}
                  onInput={typeTime(s)}
                  style={field}
                />
                <input
                  aria-label="Place"
                  placeholder="Place"
                  value={s.place}
                  onInput={typePlace(s)}
                  style={`flex:1 1 12rem;${field}`}
                />
                <button type="submit" style={submit} onClick={addRehearsal(s)}>
                  Plan the rehearsal
                </button>
              </form>
              <form
                role="form"
                aria-label="Add a song"
                onSubmit={clearSong(s)}
                style={line}
              >
                <input
                  aria-label="Title"
                  placeholder="Another song"
                  value={s.title}
                  onInput={typeTitle(s)}
                  style={`flex:1 1 100%;${field}`}
                />
                {voices.map((one) => (
                  <button
                    type="button"
                    aria-label={`The song has ${one}`}
                    aria-pressed={s.voices.includes(one.slice(0, 1))}
                    style={choice(s.voices.includes(one.slice(0, 1)))}
                    onClick={() => toggle({ letter: one.slice(0, 1) })}
                  >
                    {one}
                  </button>
                ))}
                <button type="submit" style={submit} onClick={addSong(s)}>
                  Add the song
                </button>
              </form>
            </section>
          )}
        </div>
      </cf-theme>
    ),
  };
});
