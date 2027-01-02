/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows whose turn it is for each chore at home. When somebody has done a
 * chore, it passes on to the next person.
 *
 * New here: the server says who sent an event and who looks at the page, each
 * person appears with the name from their own profile (see `../people.ts`), and
 * the role of a person decides what they may change. What the page stores and its
 * handlers are in `chores.ts`.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { join, nameIn, nameOf, pictureOf } from "../people.ts";
import {
  addChore,
  chooseEvery,
  finish,
  removeChore,
  type State,
  undo,
} from "./chores.ts";
import { big, cardStyle, face, grow, heading, quiet } from "./styles.ts";
import {
  dayOf,
  daysLeft,
  inDays,
  latest,
  rhythm,
  turnText,
  whoseTurn,
} from "./turns.ts";

// `viewer` is the principal of whoever looks at the page.
export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const me = s.people.find((p) => p.principal === viewer);
  const ownName = nameIn(s.profile, viewer);

  const list = s.chores.map((chore) => {
    const turns = s.turns.filter((t) => t.chore === chore);
    const last = latest(turns);
    const next = whoseTurn(s.people, turns, s.chores.indexOf(chore));
    return {
      chore,
      left: daysLeft(chore, turns, utcDay),
      who: next === undefined ? "" : nameOf(next),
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

  const joinHere = join(s);
  const done = finish(s);
  const takeBack = undo(s);
  const add = addChore(s);
  const remove = removeChore(s);
  const choose = chooseEvery(s);

  return {
    people: s.people.map((p) => ({ name: nameOf(p) })),
    chores: list.map((c) => ({
      chore: c.chore,
      title: c.chore.title,
      who: c.who,
      left: c.left,
    })),
    join: joinHere,
    finish: done,
    undo: takeBack,
    addChore: add,
    removeChore: remove,
    [TITLE]: "Family chores",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#a8480b", dark: "#f6b26b" } }}>
        <main style="display:grid;gap:0.75rem;width:100%;max-width:36rem;margin:0 auto;padding:1.5rem 1rem;box-sizing:border-box">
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
                    ⭐{" "}
                    {s.turns.filter((t) =>
                      t.by === person.principal && dayOf(t) > utcDay - 7
                    ).length} this week
                  </span>
                </div>
              );
            })}
          </div>

          {!canHelp && <p style={quiet}>You can look, but not take turns.</p>}
          {canHelp && me === undefined && (
            <div style="display:grid;gap:0.5rem">
              {ownName !== "" && (
                <cf-button
                  color="primary"
                  variant="solid"
                  size="lg"
                  onClick={() => joinHere({})}
                >
                  Take turns as {ownName}
                </cf-button>
              )}
              <cf-message-input
                aria-label="Your name"
                placeholder={ownName === ""
                  ? "What does your family call you?"
                  : "Or under another name"}
                buttonText="Join"
                oncf-send={(e) => joinHere({ name: e.message })}
              />
            </div>
          )}
          {me !== undefined && me.profile === undefined && ownName !== "" && (
            <cf-button variant="ghost" size="sm" onClick={() => joinHere({})}>
              Use the name in my profile, {ownName}
            </cf-button>
          )}

          <h2 style={heading}>Today</h2>
          {due.length === 0 && (
            <p style="margin:0">Everything is done. Enjoy your day! 🎉</p>
          )}
          {due.map((c) => (
            <div style={cardStyle(c.mine)}>
              <span style={big}>{c.chore.icon}</span>
              <div style={grow}>
                <strong>{c.chore.title}</strong>
                <div style="font-size:0.875rem">{turnText(c.who, c.mine)}</div>
              </div>
              {me !== undefined && (
                <cf-button
                  aria-label={`Done: ${c.chore.title}`}
                  color="primary"
                  variant={c.mine ? "solid" : "outline"}
                  onClick={() => done({ chore: c.chore })}
                >
                  {c.mine ? "Done" : "I did it"}
                </cf-button>
              )}
            </div>
          ))}

          {later.length > 0 && <h2 style={heading}>Later</h2>}
          {later.map((c) => (
            <div style="display:flex;align-items:center;gap:0.75rem;padding:0 1rem;min-height:2.5rem">
              <span>{c.chore.icon}</span>
              <div style={grow}>
                {c.chore.title}
                <div style={quiet}>
                  {turnText(c.who, c.mine)} {inDays(c.left)}
                </div>
              </div>
              {c.undoable && (
                <cf-button
                  aria-label={`Undo: ${c.chore.title}`}
                  variant="ghost"
                  onClick={() => takeBack({ chore: c.chore })}
                >
                  Undo
                </cf-button>
              )}
            </div>
          ))}

          {isOwner && (
            <details style="margin-top:1rem">
              <summary>Change the chores</summary>
              <div style="display:grid;gap:0.5rem;padding:0.75rem 1rem">
                {s.chores.map((chore) => (
                  <div style="display:flex;align-items:center;gap:0.5rem">
                    <span style={grow}>
                      {chore.title}, {rhythm(chore.every)}
                    </span>
                    <cf-button
                      aria-label={`Remove: ${chore.title}`}
                      variant="ghost"
                      size="sm"
                      onClick={() => remove({ chore })}
                    >
                      Remove
                    </cf-button>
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
                  oncf-send={(e) => add({ title: e.message })}
                />
              </div>
            </details>
          )}
        </main>
      </cf-theme>
    ),
  };
});
