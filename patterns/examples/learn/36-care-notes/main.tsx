/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Notes about a parent who needs care. Everybody on the page reads most of
 * them, and the parent is one of these people. Some notes are for the children
 * only.
 *
 * New here: a stored list that names its readers, a group of readers that the
 * page keeps, and a list on the page that leaves out what its viewer may not
 * read.
 *
 * What is protected: the server sends a private note only to the person who
 * wrote it and to the people who were in the group at that moment. For anybody
 * else the page looks as if the note did not exist. An owner of the space has no
 * exception: no later version of this pattern gives a stored note more readers.
 *
 * What is not protected:
 * - Everybody can see who is in the group, and that private notes are possible.
 * - A program can find out that there is a private note. It may read the list
 *   while the list is empty, and is refused once it holds a note that its person
 *   may not read. It learns neither the text nor the writer.
 * - The history of the space, which owners can open, shows when something was
 *   written, also if it was a private note.
 * - An owner decides who is in the group, and can add themselves. Whoever
 *   created the page can do the same with `cf bind` on `children`, also if they
 *   are only a writer now. They then read the notes that follow.
 * - Anybody can join under a name that they type, and could type another
 *   person's. Then the page shows two people with this name, and an owner could
 *   let the wrong one into the group.
 * - An owner can install a version that also sends the next note somewhere else.
 *   Whoever writes here has to trust the owners with what they type.
 * - Somebody who leaves the group gets no new notes and keeps the earlier ones.
 * - While somebody is in the group who came after a note was written, the writer
 *   cannot remove that note. The removal changes the list, which the new person
 *   may read, so the server refuses it.
 * - Whoever runs the server can read what it stores.
 */

import {
  listWithSkip,
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../join.tsx";
import { nameOf } from "../people.ts";
import {
  addChild,
  keepAtTop,
  removeAnyNote,
  removeChild,
  removeNote,
  removePrivateNote,
  setCurrent,
  type State,
  tellChildren,
  tellEverybody,
} from "./notes.ts";

function dayWords(day: number, now: number): string {
  if (day >= now) return "today";
  return day === now - 1 ? "yesterday" : `${now - day} days ago`;
}

/** "Ada", "Ada and Ben" or "Ada, Ben and Cleo". */
function listed(names: string[]): string {
  if (names.length < 2) return names.join("");
  return `${names.slice(0, -1).join(", ")} and ${names.slice(-1).join("")}`;
}

/** Somebody can be in the group before they join. The page has no name then. */
function notJoined(count: number): string[] {
  if (count === 0) return [];
  return [
    count === 1
      ? "one person who has not joined"
      : `${count} people who have not joined`,
  ];
}

const SECTION =
  "display:flex;flex-direction:column;gap:0.875rem;min-width:0;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-radius:1rem;background-color:var(--cf-theme-color-surface)";
const PRIVATE =
  "display:flex;flex-direction:column;gap:0.875rem;min-width:0;padding:1.25rem;border:2px dashed var(--cf-theme-color-accent);border-radius:1rem;background-color:var(--cf-theme-color-background)";
const HEADING =
  "display:flex;align-items:center;gap:0.5rem;margin:0;font-size:1.125rem;font-weight:650";
const LIST =
  "display:flex;flex-direction:column;gap:0.875rem;margin:0;padding:0";
const QUIET =
  "margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";
/**
 * For the buttons of a row that moves away. They are closed at first, so that the
 * second press of a double click does not change the row that takes its place.
 */
const MORE = "align-self:start;padding-top:0.3rem;text-align:right";
const LINE =
  "display:flex;align-items:center;justify-content:space-between;gap:0.5rem;min-height:2rem";

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const me = s.people.find((person) => person.principal === viewer);
  const role = myRole();
  const isOwner = role === "owner";
  const canWrite = role === "owner" || role === "writer";
  const joined = s.people.filter((person) =>
    s.children.includes(person.principal)
  );
  const group = [
    ...joined.map((person) => nameOf(person)),
    ...notJoined(s.children.length - joined.length),
  ];
  const current = s.facts.filter((fact) => fact.ended === undefined);
  const earlier = s.facts.filter((fact) => fact.ended !== undefined);
  return {
    people: s.people,
    facts: s.facts,
    notes: s.notes.map((note) => ({
      note,
      text: note.text,
      name: note.name,
    })),
    privateNotes: s.privateNotes.map((note) => ({
      note,
      text: note.text,
      name: note.name,
    })),
    group: listed(group),
    join: join(s),
    tellEverybody: tellEverybody(s),
    tellChildren: tellChildren(s),
    removeNote: removeNote(s),
    removeAnyNote: removeAnyNote(s),
    removePrivateNote: removePrivateNote(s),
    addChild: addChild(s),
    removeChild: removeChild(s),
    [TITLE]: `Care notes for ${s.parent}`,
    [UI]: (
      <cf-theme
        theme={{
          accentColor: { light: "#9a3f5d", dark: "#f0a3bb" },
        }}
      >
        <div style="display:flex;flex-direction:column;gap:1.25rem;box-sizing:border-box;width:100%;max-width:62rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <h1 style="margin:0;font-size:1.75rem">Care notes for {s.parent}</h1>

          <section
            aria-label="Every day"
            style="padding:1rem 1.25rem;border-radius:1rem;background-color:var(--cf-theme-color-accent-soft)"
          >
            <ul style="display:flex;flex-wrap:wrap;gap:0.875rem 1.5rem;margin:0;padding:0">
              {current.map((fact) => (
                <li style="display:block;flex:1 1 15rem">
                  <p style="margin:0;font-weight:600">{fact.text}</p>
                  <div style={LINE}>
                    <span style="font-size:0.875rem">{fact.source}</span>
                    {me !== undefined && (
                      <details style={MORE}>
                        <summary style="font-size:0.875rem">More</summary>
                        <cf-button
                          size="sm"
                          variant="outline"
                          aria-label={`Out of date: ${fact.text}`}
                          onClick={() =>
                            setCurrent(s)({ fact, current: false })}
                        >
                          Out of date
                        </cf-button>
                      </details>
                    )}
                  </div>
                </li>
              ))}
            </ul>
            {earlier.length > 0 && (
              <details style="padding-top:0.875rem">
                <summary style="font-size:0.875rem">
                  Earlier ({earlier.length})
                </summary>
                <ul style={LIST}>
                  {earlier.map((fact) => (
                    <li style={LINE}>
                      <span style="font-size:0.875rem;overflow-wrap:anywhere">
                        {fact.text} Until {dayWords(fact.ended ?? 0, utcDay)}.
                      </span>
                      {me !== undefined && (
                        <cf-button
                          size="sm"
                          variant="ghost"
                          aria-label={`Use again: ${fact.text}`}
                          onClick={() => setCurrent(s)({ fact, current: true })}
                        >
                          Use again
                        </cf-button>
                      )}
                    </li>
                  ))}
                </ul>
              </details>
            )}
          </section>

          {!canWrite && (
            <p style={QUIET}>You can read this page, but not write on it.</p>
          )}
          <Join
            why="Join to write notes. The others see your name beside them."
            people={s.people}
            profile={s.profile}
            join={join(s)}
          />

          <div style="display:flex;flex-wrap:wrap;align-items:flex-start;gap:1.25rem">
            <section
              aria-label="Notes for everybody"
              style={`flex:1 1 18rem;${SECTION}`}
            >
              <h2 style={HEADING}>For everybody</h2>
              <p style={QUIET}>{s.parent} reads these too.</p>
              {me !== undefined && (
                <cf-message-input
                  aria-label="Note for everybody"
                  placeholder="How is today?"
                  buttonText="Tell everybody"
                  oncf-send={tellEverybody(s)}
                />
              )}
              {s.notes.length === 0 && (
                <p style={QUIET}>
                  Nothing yet. Write what the next visitor should know.
                </p>
              )}
              <ul style={LIST}>
                {s.notes.toReversed().map((note) => (
                  <li role="note" aria-label="Note" style="display:block">
                    <p style="margin:0;overflow-wrap:anywhere">{note.text}</p>
                    <div style={LINE}>
                      <span style={QUIET}>
                        {note.name}, {dayWords(note.day, utcDay)}
                      </span>
                      {(me !== undefined || isOwner) && (
                        <details style={MORE}>
                          <summary style={QUIET}>More</summary>
                          {me !== undefined && (
                            <cf-button
                              size="sm"
                              variant="outline"
                              onClick={() => keepAtTop(s)({ note })}
                            >
                              Keep at the top
                            </cf-button>
                          )}
                          {note.by === viewer && (
                            <cf-button
                              size="sm"
                              variant="outline"
                              onClick={() => removeNote(s)({ note })}
                            >
                              Remove
                            </cf-button>
                          )}
                          {isOwner && note.by !== viewer && (
                            <cf-button
                              size="sm"
                              variant="outline"
                              onClick={() => removeAnyNote(s)({ note })}
                            >
                              Remove
                            </cf-button>
                          )}
                        </details>
                      )}
                    </div>
                  </li>
                ))}
              </ul>
            </section>

            <section
              aria-label="Notes for the children"
              style={`flex:1 1 18rem;${PRIVATE}`}
            >
              <h2 style={HEADING}>
                <svg viewBox="0 0 20 20" width="18" height="18">
                  <path
                    d="M6 9 V6.5 A4 4 0 0 1 14 6.5 V9"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="2"
                  />
                  <rect
                    x="3.5"
                    y="9"
                    width="13"
                    height="9"
                    rx="2"
                    fill="currentColor"
                  />
                </svg>
                For the children only
              </h2>
              <p style={QUIET}>
                Only {listed(["the writer", ...group])} can read a new note.
              </p>
              {me !== undefined && (
                <cf-message-input
                  aria-label="Note for the children"
                  placeholder="A private note"
                  buttonText="Tell the children"
                  oncf-send={tellChildren(s)}
                />
              )}
              <ul style={LIST}>
                {listWithSkip(s.privateNotes).toReversed().map((note) => (
                  <li
                    role="note"
                    aria-label="Private note"
                    style="display:block"
                  >
                    <p style="margin:0;overflow-wrap:anywhere">{note.text}</p>
                    <div style={LINE}>
                      <span style={QUIET}>
                        {note.name}, {dayWords(note.day, utcDay)}
                      </span>
                      {note.by === viewer && (
                        <details style={MORE}>
                          <summary style={QUIET}>More</summary>
                          <cf-button
                            size="sm"
                            variant="outline"
                            onClick={() => removePrivateNote(s)({ note })}
                          >
                            Remove
                          </cf-button>
                        </details>
                      )}
                    </div>
                  </li>
                ))}
              </ul>
              <p style={QUIET}>You see only the notes that you may read.</p>
            </section>
          </div>

          <section aria-label="Who is here" style={SECTION}>
            <h2 style={HEADING}>Who is here</h2>
            {s.people.length === 0 && <p style={QUIET}>Nobody has joined.</p>}
            <ul style={LIST}>
              {s.people.map((person) => {
                const name = nameOf(person);
                const inGroup = s.children.includes(person.principal);
                return (
                  <li style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem 0.75rem">
                    <cf-avatar name={name} size="sm" />
                    <span style="flex:1 1 10rem">
                      {name}
                      {inGroup ? ", reads the private notes" : ""}
                    </span>
                    {
                      /* Both stay in place. If one took the place of the other, a
                        double click would take the change back. */
                    }
                    {isOwner && (
                      <cf-button
                        size="sm"
                        variant="outline"
                        disabled={inGroup}
                        onClick={() => addChild(s)({ person })}
                      >
                        Let {name} read private notes
                      </cf-button>
                    )}
                    {isOwner && (
                      <cf-button
                        size="sm"
                        variant="outline"
                        disabled={!inGroup}
                        onClick={() => removeChild(s)({ person })}
                      >
                        Send {name} no new ones
                      </cf-button>
                    )}
                  </li>
                );
              })}
            </ul>
            {isOwner && (
              <p style={QUIET}>
                Somebody you add reads the private notes written from then on.
                While they are in the group, nobody can remove the earlier ones.
                Somebody you take out keeps the ones they could read.
              </p>
            )}
          </section>
        </div>
      </cf-theme>
    ),
  };
});
