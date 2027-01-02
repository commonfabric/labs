/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows whose turn it is for each chore at home. When somebody has done a
 * chore, it passes on to the next person.
 *
 * New here: the server says who sent an event and who looks at the page, each
 * person appears with the name from their own profile, and the role of a person
 * decides what they may change. `../people.ts` stores the people, `../join.tsx`
 * lets somebody join, and `chores.ts` has the chores and their handlers.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../join.tsx";
import { nameOf, type Person, pictureOf } from "../people.ts";
import {
  addChore,
  askToRemove,
  chooseEvery,
  finish,
  removeChore,
  setAway,
  type State,
  undo,
} from "./chores.ts";
import {
  big,
  cardStyle,
  choice,
  face,
  grow,
  heading,
  quiet,
} from "./styles.ts";
import {
  atHome,
  dayOf,
  daysLeft,
  inDays,
  latest,
  rhythm,
  turnText,
  whoseTurn,
} from "./turns.ts";

/** Empty while nobody has joined. */
function nameOfNext(next: Person | undefined): string {
  return next === undefined ? "" : nameOf(next);
}

// `viewer` is the principal of whoever looks at the page.
export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const me = s.people.find((p) => p.principal === viewer);

  const takers = atHome(s.people, s.away);

  const list = s.chores.map((chore) => {
    const turns = s.turns.filter((t) => t.chore === chore);
    const last = latest(turns);
    const next = whoseTurn(takers, turns, s.chores.indexOf(chore));
    return {
      chore,
      left: daysLeft(chore, turns, utcDay),
      next,
      mine: next !== undefined && next.principal === viewer,
      undoable: last !== undefined && last.by === viewer &&
        dayOf(last) === utcDay,
    };
  });
  const due = list.filter((c) => c.left === 0)
    .toSorted((a, b) => (a.mine ? 0 : 1) - (b.mine ? 0 : 1));
  const later = list.filter((c) => c.left > 0)
    .toSorted((a, b) => a.left - b.left);

  // Show only what this person may do. The server checks it again.
  const role = myRole();
  const isOwner = role === "owner";
  const canHelp = role === "owner" || role === "writer";

  // A profile can be private, and all that a page computes after it has looked at
  // a private value counts as private too. A button refuses such values, and then
  // the page does not open. So this page does not read the viewer's profile. It
  // hands it to `Join`, a part that shows the button "Join as Ben" or a field for
  // a name. 26 shows how to write such parts.
  const joinHere = join(s);

  const done = finish(s);
  const takeBack = undo(s);
  const add = addChore(s);
  const askFirst = askToRemove(s);
  const remove = removeChore(s);
  const choose = chooseEvery(s);
  const mark = setAway(s);

  return {
    people: s.people.map((p) => ({ person: p, name: nameOf(p) })),
    turnsKept: s.turns.length,
    chores: list.map((c) => ({
      chore: c.chore,
      title: c.chore.title,
      who: nameOfNext(c.next),
      left: c.left,
    })),
    join: joinHere,
    finish: done,
    undo: takeBack,
    addChore: add,
    removeChore: remove,
    setAway: mark,
    [TITLE]: "Family chores",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#a8480b", dark: "#f6b26b" } }}>
        <div style="display:grid;gap:0.75rem;width:100%;max-width:36rem;margin:0 auto;padding:1.5rem 1rem;box-sizing:border-box">
          <h1 style="margin:0;font-size:1.75rem">Whose turn is it?</h1>

          <div style="display:flex;flex-wrap:wrap;gap:1.25rem">
            {s.people.map((person) => {
              const picture = pictureOf(person);
              return (
                <div style="display:grid;justify-items:center;gap:0.25rem">
                  {picture === undefined
                    ? <cf-avatar name={nameOf(person)} size="lg" />
                    : <img alt="" src={picture} style={face} />}
                  <strong>{nameOf(person)}</strong>
                  <span style={quiet}>
                    {s.away.some((a) => a.person === person)
                      ? "away"
                      : `⭐ ${
                        s.turns.filter((t) =>
                          t.by === person.principal && dayOf(t) > utcDay - 7
                        ).length
                      } this week`}
                  </span>
                </div>
              );
            })}
          </div>

          {!canHelp && <p style={quiet}>You can look, but not take turns.</p>}
          <Join
            why="Join to take turns. Your family sees your name beside each chore."
            people={s.people}
            profile={s.profile}
            join={joinHere}
          />

          <h2 style={heading}>Today</h2>
          {due.length === 0 && (
            <p style="margin:0">Everything is done. Enjoy your day! 🎉</p>
          )}
          {due.map((c) => {
            // The names of others can be private too, so the label comes first.
            const label = `Done: ${c.chore.title}`;
            return (
              <div style={cardStyle(c.mine)}>
                <span style={big}>{c.chore.icon}</span>
                <div style={grow}>
                  <strong>{c.chore.title}</strong>
                  <div style="font-size:0.875rem">
                    {turnText(nameOfNext(c.next), c.mine)}
                  </div>
                </div>
                {me !== undefined && (
                  <cf-button
                    aria-label={label}
                    color="primary"
                    variant={c.mine ? "solid" : "outline"}
                    onClick={() => done({ chore: c.chore })}
                  >
                    {c.mine ? "Done" : "I did it"}
                  </cf-button>
                )}
              </div>
            );
          })}

          {later.length > 0 && <h2 style={heading}>Later</h2>}
          {later.map((c) => {
            const label = `Undo: ${c.chore.title}`;
            return (
              <div style="display:flex;align-items:center;gap:0.75rem;padding:0 1rem;min-height:2.5rem">
                <span>{c.chore.icon}</span>
                <div style={grow}>
                  {c.chore.title}
                  <div style={quiet}>
                    {turnText(nameOfNext(c.next), c.mine)} {inDays(c.left)}
                  </div>
                </div>
                {c.undoable && (
                  <cf-button
                    aria-label={label}
                    variant="ghost"
                    onClick={() => takeBack({ chore: c.chore })}
                  >
                    Undo
                  </cf-button>
                )}
              </div>
            );
          })}

          {canHelp && s.people.length > 1 && (
            <details style="margin-top:1rem">
              <summary>Who takes turns?</summary>
              <div style="display:flex;flex-wrap:wrap;gap:0.5rem;padding:0.75rem 1rem">
                {s.people.map((person) => {
                  const here = !s.away.some((a) => a.person === person);
                  return (
                    <button
                      type="button"
                      aria-pressed={here}
                      style={choice(here)}
                      onClick={() => mark({ person, away: here })}
                    >
                      {nameOf(person)}
                    </button>
                  );
                })}
              </div>
            </details>
          )}

          {isOwner && (
            <details style="margin-top:1rem">
              <summary>Change the chores</summary>
              <div style="display:grid;gap:0.5rem;padding:0.75rem 1rem">
                {s.chores.map((chore) => (
                  <div style="display:flex;align-items:center;gap:0.5rem">
                    <span style={grow}>
                      {chore.title}, {rhythm(chore.every)}
                    </span>
                    {s.leaving !== chore && (
                      <cf-button
                        aria-label={`Remove: ${chore.title}`}
                        variant="ghost"
                        size="sm"
                        onClick={() => askFirst({ chore })}
                      >
                        Remove
                      </cf-button>
                    )}
                    {s.leaving === chore && (
                      <cf-button
                        aria-label={`Yes, remove: ${chore.title}`}
                        color="primary"
                        size="sm"
                        onClick={() => remove({ chore })}
                      >
                        Yes, remove
                      </cf-button>
                    )}
                    {s.leaving === chore && (
                      <cf-button
                        aria-label={`Keep: ${chore.title}`}
                        variant="ghost"
                        size="sm"
                        onClick={() => askFirst({})}
                      >
                        Keep
                      </cf-button>
                    )}
                  </div>
                ))}
                <div style="display:flex;flex-wrap:wrap;gap:0.5rem;margin-top:0.5rem">
                  {[1, 3, 7, 14].map((days) => (
                    <cf-button
                      size="sm"
                      color="primary"
                      variant={s.newEvery === days ? "solid" : "outline"}
                      aria-pressed={s.newEvery === days}
                      onClick={() => choose({ days })}
                    >
                      {rhythm(days)}
                    </cf-button>
                  ))}
                </div>
                <cf-message-input
                  aria-label="New chore"
                  placeholder="Another chore"
                  buttonText="Add"
                  oncf-send={(e) =>
                    add({ title: e.message })}
                />
              </div>
            </details>
          )}
        </div>
      </cf-theme>
    ),
  };
});
