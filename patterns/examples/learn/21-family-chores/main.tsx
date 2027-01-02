/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows whose turn it is for each chore at home. When somebody has done a
 * chore, it passes on to the next person.
 *
 * New here: the server says who sent an event and who looks at the page, each
 * person appears with the name from their own profile (see `../people.ts`), and
 * the role of a person decides what they may change.
 */

import {
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  type RequiresOwner,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { join, nameIn, nameOf, type People, pictureOf } from "../people.ts";
import {
  type Chore,
  dayOf,
  daysLeft,
  latest,
  type Turn,
  whoseTurn,
} from "./turns.ts";

/** `People` adds the list of people and the viewer's own profile. */
interface State extends People {
  chores: Default<Chore[], [
    { title: "Wash the dishes"; icon: "🍽️"; every: 1; first: 0 },
    { title: "Feed the cat"; icon: "🐈"; every: 1; first: 1 },
    { title: "Take out the trash"; icon: "🗑️"; every: 3; first: 2 },
    { title: "Water the plants"; icon: "🪴"; every: 4; first: 3 },
    { title: "Clean the bathroom"; icon: "🛁"; every: 7; first: 4 },
  ]>;
  turns: Default<Turn[], []>;
  newEvery: PerSession<Default<number, 7>>;
}

/**
 * Records that the sender did a chore. `issuer` is the principal of whoever
 * sent the event. It comes from the server and not from the page, so nobody
 * can record a chore under another person's name.
 */
const finish = handler<{ chore: Chore }, State>(
  ({ chore }, s, { issuer, time, utcDay }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Join the family first.");
    }
    if (!s.chores.includes(chore)) throw new Error("That chore is gone.");
    const turns = s.turns.filter((t) => t.chore === chore);
    if (daysLeft(chore, turns, utcDay) > 0) {
      throw new Error("Somebody has just done that.");
    }
    s.turns.push({ chore, by: issuer, at: time });
  },
);

/** Takes back the latest turn of a chore, if it was the sender's own. */
const undo = handler<{ chore: Chore }, State>(({ chore }, s, { issuer }) => {
  const last = latest(s.turns.filter((t) => t.chore === chore));
  if (last === undefined) return;
  if (last.by !== issuer) throw new Error("Somebody else did this one.");
  s.turns.remove(last);
});

/**
 * Everybody who is let into a space gets a role there. An owner may do
 * everything, a writer may change what is shared, and a reader may look. The
 * server refuses shared changes by a reader without any code here. It refuses a
 * handler with `RequiresOwner` for everybody who is not an owner.
 */
const addChore = handler<RequiresOwner<{ title: string }>, State>(
  ({ title }, s) => {
    const trimmed = title.trim();
    if (trimmed === "") throw new Error("What is there to do?");
    s.chores.push({
      title: trimmed,
      icon: "🧹",
      every: s.newEvery,
      first: s.chores.length,
    });
  },
);

const removeChore = handler<RequiresOwner<{ chore: Chore }>, State>(
  ({ chore }, s) => {
    for (const turn of s.turns.filter((t) => t.chore === chore)) {
      s.turns.remove(turn);
    }
    s.chores.remove(chore);
  },
);

const chooseEvery = handler<{ days: number }, State>(({ days }, s) => {
  s.newEvery = days;
});

function rhythm(every: number): string {
  return every === 1 ? "every day" : `every ${every} days`;
}

function turnText(name: string, mine: boolean): string {
  if (mine) return "Your turn";
  return name === "" ? "Waits for the first person" : `${name}’s turn`;
}

function inDays(days: number): string {
  return days === 1 ? "tomorrow" : `in ${days} days`;
}

function cardStyle(mine: boolean): string {
  const look = mine
    ? "background-color:var(--cf-theme-color-primary-soft);border-color:var(--cf-theme-color-primary)"
    : "background-color:var(--cf-theme-color-surface);border-color:var(--cf-theme-color-border)";
  return `display:flex;align-items:center;gap:0.75rem;padding:0.75rem 1rem;border-width:1px;border-style:solid;border-radius:1rem;${look}`;
}

const face = "width:2.75rem;height:2.75rem;border-radius:50%;object-fit:cover";
const big = "font-size:1.75rem;line-height:1";
const grow = "flex:1;min-width:0";
const quiet = "color:var(--cf-theme-color-text-muted);font-size:0.875rem";
const heading = "margin:0.75rem 0 0;font-size:1rem";

// `viewer` is the principal of whoever looks at the page.
export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const me = s.people.find((p) => p.principal === viewer);
  const ownName = nameIn(s.profile, viewer);

  const list = s.chores.map((chore) => {
    const turns = s.turns.filter((t) => t.chore === chore);
    const last = latest(turns);
    const next = whoseTurn(s.people, turns, chore.first);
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
          {canHelp && me === undefined && ownName !== "" && (
            <cf-button
              color="primary"
              variant="solid"
              size="lg"
              onClick={() => joinHere({})}
            >
              Take turns as {ownName}
            </cf-button>
          )}
          {canHelp && me === undefined && ownName === "" && (
            <div style="display:grid;gap:0.5rem">
              <p style="margin:0">
                You have no profile yet. What does your family call you?
              </p>
              <cf-message-input
                aria-label="Your name"
                placeholder="Your name"
                buttonText="Take turns"
                oncf-send={(e) => joinHere({ name: e.message })}
              />
            </div>
          )}
          {me !== undefined && me.profile === undefined && ownName !== "" && (
            <cf-button variant="outline" onClick={() => joinHere({})}>
              Use my profile, {ownName}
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
                  placeholder="Another chore, such as folding the laundry"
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
