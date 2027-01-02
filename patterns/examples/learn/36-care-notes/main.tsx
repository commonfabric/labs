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
 * else the page looks as if the note did not exist, and a program that asks for
 * the list or for its length is refused. An owner of the space has no
 * exception, and cannot install a version of this pattern that names more
 * readers.
 *
 * What is not protected:
 * - Everybody can see who is in the group, and that private notes are possible.
 * - An owner decides who is in the group, and can add themselves. They then
 *   read the notes that follow.
 * - Somebody who leaves the group gets no new notes and keeps the earlier ones.
 * - Whoever runs the server can read what it stores.
 */

import {
  type AllowListingSkip,
  type AnyOf,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  listWithSkip,
  myRole,
  pattern,
  type PatternState,
  type Principal,
  type RequiresOwner,
  TITLE,
  UI,
  type UserRole,
} from "@commonfabric/pattern-language";

import { join, nameIn, nameOf, type People, type Person } from "../people.ts";

/**
 * Who may read a private note: the person who stores it, or anybody in the
 * list `children`. `CurrentPrincipal` is the sender of the event. `UserRole`
 * names an input of this pattern that holds a list of principals.
 */
type Readers = readonly [
  AnyOf<
    readonly [
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: CurrentPrincipal;
      },
      UserRole<"children">,
    ]
  >,
];

/** Something that whoever helps has to know on every day. */
interface Fact {
  text: string;
  source: string;
}

/** A note for everybody. */
interface Note {
  text: string;
  name: string;
  by: Principal;
  day: number;
}

/** A note for its writer and the children. */
interface PrivateNote {
  text: string;
  name: string;
  by: Principal;
  day: number;
}

interface State extends People {
  parent: Default<string, "Rosa">;

  /**
   * The group of readers. Everybody here has to be able to read this list: the
   * server refuses a page whose readers are named in a private one.
   */
  children: Principal[];

  facts: Default<Fact[], [
    { text: "Allergic to penicillin."; source: "Hospital letter" },
    {
      text: "Blood pressure tablet at eight, with breakfast.";
      source: "Pharmacy";
    },
    {
      text:
        "Walks to the bakery and back on most days. Take an arm on the steps.";
      source: "Physiotherapist";
    },
  ]>;

  notes: Default<Note[], []>;

  /**
   * `Confidential` gives the whole list its readers, so that the existence of a
   * note is private too. Without `AllowListingSkip`, one note that a person may
   * not read would refuse that person the list.
   */
  privateNotes: AllowListingSkip<
    Confidential<Default<PrivateNote[], []>, Readers>
  >;
}

function today(time: number): number {
  return Math.floor(time / 86400);
}

const tellEverybody = handler<{ message: string }, State>(
  ({ message }, s, { issuer, time }) => {
    const text = message.trim();
    const me = s.people.find((person) => person.principal === issuer);
    if (me === undefined) throw new Error("Join the page first.");
    if (text === "") throw new Error("Write something first.");
    s.notes.push({ text, name: nameOf(me), by: issuer, day: today(time) });
  },
);

const keepAtTop = handler<{ note: Note }, State>(({ note }, s) => {
  s.facts.push({ text: note.text, source: note.name });
  s.notes.remove(note);
});

const removeFact = handler<{ fact: Fact }, State>(({ fact }, s) => {
  s.facts.remove(fact);
});

/** The text has the same readers on its way to the list as in the list. */
const tellChildren = handler<{ message: Confidential<string, Readers> }, State>(
  ({ message }, s, { issuer, time }) => {
    const text = message.trim();
    const me = s.people.find((person) => person.principal === issuer);
    if (me === undefined) throw new Error("Join the page first.");
    if (text === "") throw new Error("Write something first.");
    s.privateNotes.push({
      text,
      name: nameOf(me),
      by: issuer,
      day: today(time),
    });
  },
);

const removeNote = handler<{ note: Note }, State>(
  ({ note }, s, { issuer }) => {
    if (note.by !== issuer) throw new Error("Only its writer removes a note.");
    s.notes.remove(note);
  },
);

const removePrivateNote = handler<{ note: PrivateNote }, State>(
  ({ note }, s, { issuer }) => {
    if (note.by !== issuer) throw new Error("Only its writer removes a note.");
    s.privateNotes.remove(note);
  },
);

/** `RequiresOwner` refuses the event from anybody but an owner of the space. */
const addChild = handler<RequiresOwner<{ person: Person }>, State>(
  ({ person }, s) => {
    if (s.children.includes(person.principal)) return;
    s.children = [...s.children, person.principal];
  },
);

const removeChild = handler<RequiresOwner<{ person: Person }>, State>(
  ({ person }, s) => {
    s.children = s.children.filter((child) => child !== person.principal);
  },
);

function dayWords(day: number, now: number): string {
  if (day >= now) return "today";
  return day === now - 1 ? "yesterday" : `${now - day} days ago`;
}

/** "Ada", "Ada and Ben" or "Ada, Ben and Cleo". */
function listed(names: string[]): string {
  if (names.length < 2) return names.join("");
  return `${names.slice(0, -1).join(", ")} and ${names.slice(-1).join("")}`;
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
const LINE =
  "display:flex;align-items:center;justify-content:space-between;gap:0.5rem;min-height:2rem";

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const me = s.people.find((person) => person.principal === viewer);
  const ownName = nameIn(s.profile, viewer);
  const isChild = s.children.includes(viewer);
  const isOwner = myRole() === "owner";
  const group = listed(
    s.people.filter((person) => s.children.includes(person.principal))
      .map((person) => nameOf(person)),
  );
  return {
    people: s.people,
    facts: s.facts,
    notes: s.notes.map((note) => ({ text: note.text, name: note.name })),
    privateNotes: s.privateNotes.map((note) => ({
      text: note.text,
      name: note.name,
    })),
    group,
    join: join(s),
    tellEverybody: tellEverybody(s),
    tellChildren: tellChildren(s),
    addChild: addChild(s),
    removeChild: removeChild(s),
    [TITLE]: `Care notes for ${s.parent}`,
    [UI]: (
      <cf-theme
        theme={{
          accentColor: { light: "#9a3f5d", dark: "#f0a3bb" },
        }}
      >
        <main style="display:flex;flex-direction:column;gap:1.25rem;max-width:62rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <h1 style="margin:0;font-size:1.75rem">Care notes for {s.parent}</h1>

          <section
            aria-label="Every day"
            style="padding:1rem 1.25rem;border-radius:1rem;background-color:var(--cf-theme-color-accent-soft)"
          >
            <ul style="display:flex;flex-wrap:wrap;gap:0.875rem 1.5rem;margin:0;padding:0">
              {s.facts.map((fact) => (
                <li style="display:block;flex:1 1 15rem">
                  <p style="margin:0;font-weight:600">{fact.text}</p>
                  <div style={LINE}>
                    <span style={QUIET}>{fact.source}</span>
                    {me !== undefined && (
                      <cf-button
                        size="sm"
                        variant="ghost"
                        aria-label={`Out of date: ${fact.text}`}
                        onClick={() => removeFact(s)({ fact })}
                      >
                        Out of date
                      </cf-button>
                    )}
                  </div>
                </li>
              ))}
            </ul>
          </section>

          {me === undefined && (
            <section aria-label="Join" style={SECTION}>
              <p style="margin:0">
                Join to write notes. The others see your name beside them.
              </p>
              {ownName === ""
                ? (
                  <cf-message-input
                    aria-label="Your name"
                    placeholder="Your name"
                    buttonText="Join"
                    oncf-send={(e) => join(s)({ name: e.message })}
                  />
                )
                : (
                  <div>
                    <cf-button
                      color="primary"
                      variant="solid"
                      size="lg"
                      onClick={() => join(s)({})}
                    >
                      Join as {ownName}
                    </cf-button>
                  </div>
                )}
            </section>
          )}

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
                  placeholder="How is today going?"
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
                      <span>
                        {me !== undefined && (
                          <cf-button
                            size="sm"
                            variant="ghost"
                            onClick={() => keepAtTop(s)({ note })}
                          >
                            Keep at the top
                          </cf-button>
                        )}
                        {note.by === viewer && (
                          <cf-button
                            size="sm"
                            variant="ghost"
                            onClick={() => removeNote(s)({ note })}
                          >
                            Remove
                          </cf-button>
                        )}
                      </span>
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
                {group === ""
                  ? "Nobody is in the group yet, so only you would read your note."
                  : isChild
                  ? `${group} can read these, and the person who wrote a note.`
                  : `You write to ${group}. Nobody else can read it.`}
              </p>
              {me !== undefined && (
                <cf-message-input
                  aria-label="Note for the children"
                  placeholder={`What should ${s.parent} not have to read?`}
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
                        <cf-button
                          size="sm"
                          variant="ghost"
                          onClick={() => removePrivateNote(s)({ note })}
                        >
                          Remove
                        </cf-button>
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
                    {isOwner && !inGroup && (
                      <cf-button
                        size="sm"
                        variant="outline"
                        onClick={() => addChild(s)({ person })}
                      >
                        Let {name} read private notes
                      </cf-button>
                    )}
                    {isOwner && inGroup && (
                      <cf-button
                        size="sm"
                        variant="ghost"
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
                Somebody you take out keeps the ones they could read.
              </p>
            )}
          </section>
        </main>
      </cf-theme>
    ),
  };
});
