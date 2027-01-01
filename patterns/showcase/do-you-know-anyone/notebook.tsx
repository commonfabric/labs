/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A notebook with a few lines about the people its owner knows. It is meant
 * for a space that nobody else can read. A circle reads `book` through the
 * reference that its owner keeps there.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { yearOf } from "./calendar.ts";
import { plain } from "./match.ts";
import {
  FIELD,
  INK_BUTTON,
  LINING,
  LINING_BUTTON,
  PAPER,
  SANS,
  SOLID_BUTTON,
  WRITING,
} from "./styles.ts";

interface Person {
  name: string;
  note: string;
  words: string;
  year: number;
  /** An invented person who shows what a note can look like. */
  example: boolean;
}

interface State {
  people: PerSpace<Default<Person[], []>>;
  draft: PerSession<Default<string, "">>;
  /** The person whose note is being changed. */
  open?: PerSession<Person>;
}

const LONGEST = 400;

/**
 * Writes one line, or several pasted ones, such as "Ivo: plays the accordion".
 * A line about someone who is in the notebook is added to their note.
 */
const write = handler<{ message: string }, Pick<State, "people" | "draft">>(
  ({ message }, s, { utcDay }) => {
    for (const line of message.split("\n").slice(0, 60)) {
      const text = line.trim();
      const mark = text.indexOf(":");
      const cut = mark > 0 ? mark : text.indexOf(" ");
      if (cut > 0) {
        const name = text.slice(0, cut).trim().slice(0, 60);
        const note = text.slice(cut + 1).trim().slice(0, LONGEST);
        const known = s.people.find((person) =>
          person.name === name && !person.example
        );
        if (note === "") {
          throw new Error("Write what you know about this person.");
        }
        if (known === undefined) {
          s.people.push({
            name,
            note,
            words: plain(`${name} ${note}`),
            year: yearOf(utcDay),
            example: false,
          });
        } else {
          const longer = `${known.note}. ${note}`.slice(0, LONGEST);
          known.note = longer;
          known.words = plain(`${name} ${longer}`);
          known.year = yearOf(utcDay);
        }
      } else if (text !== "") {
        throw new Error(
          "Write a name and what you know, such as “Ivo: plays the accordion”.",
        );
      }
    }
    s.draft = "";
  },
);

const setDraft = handler<{ value: string }, Pick<State, "draft">>(
  ({ value }, s) => {
    s.draft = value;
  },
);

/** Opens a person's note for a change, or closes it again. */
const choose = handler<{ person: Person }, Pick<State, "open">>(
  ({ person }, s) => {
    s.open = s.open === person ? undefined : person;
  },
);

const rewrite = handler<{ value: string }, Pick<State, "open">>(
  ({ value }, s, { utcDay }) => {
    const person = s.open;
    if (person === undefined) return;
    const note = value.trim().slice(0, LONGEST);
    person.note = note;
    person.words = plain(`${person.name} ${note}`);
    person.year = yearOf(utcDay);
  },
);

const forget = handler<{ person: Person }, Pick<State, "people" | "open">>(
  ({ person }, s) => {
    s.open = undefined;
    if (s.people.includes(person)) s.people.remove(person);
  },
);

/** Writes nine invented people into the notebook, to try it out. */
const tryOut = handler<void, Pick<State, "people">>((_, s, { utcDay }) => {
  if (s.people.some((person) => person.example)) return;
  const year = yearOf(utcDay);
  for (
    const { name, note, ago } of [
      { name: "Ivo", note: "plays the accordion, repairs his own", ago: 4 },
      {
        name: "Lena",
        note: "teaches at the music school. Knows everybody there",
        ago: 2,
      },
      {
        name: "Aunt Trude",
        note: "still reads the old German handwriting",
        ago: 6,
      },
      {
        name: "Bartek",
        note: "has a van and a trailer, says yes too often",
        ago: 1,
      },
      { name: "Yusuf", note: "keeps bees on the roof of the library", ago: 3 },
      {
        name: "Marta",
        note: "sewed her own wedding dress, and two others",
        ago: 5,
      },
      {
        name: "Old Mr. Falk",
        note: "was a ship's carpenter. Lonely on Sundays",
        ago: 2,
      },
      { name: "Noor", note: "night nurse, speaks Dari and Farsi", ago: 0 },
      { name: "Sven", note: "knows which mushrooms you can eat", ago: 7 },
    ]
  ) {
    s.people.push({
      name,
      note,
      words: plain(`${name} ${note}`),
      year: year - ago,
      example: true,
    });
  }
});

const clearExamples = handler<void, Pick<State, "people" | "open">>((_, s) => {
  s.open = undefined;
  for (const person of s.people.filter((one) => one.example)) {
    s.people.remove(person);
  }
});

export default pattern((s: PatternState<State>) => {
  const examples = s.people.some((person) => person.example);
  return {
    book: {
      people: s.people.map((person) => ({
        name: person.name,
        note: person.note,
        words: person.words,
        year: person.year,
      })),
    },
    write: write(s),
    tryOut: tryOut(s),
    clearExamples: clearExamples(s),
    [TITLE]: "People I know",
    [UI]: (
      <div
        style={`${SANS};margin:-24px calc(50% - 50vw) -48px;padding:36px 20px 72px;box-sizing:border-box;min-height:100vh;${LINING}`}
      >
        <div style="max-width:720px;margin:0 auto">
          <h1 style="margin:0;font-size:40px;line-height:44px;font-weight:800;letter-spacing:-0.02em">
            People I know
          </h1>
          <p style="margin:10px 0 24px;max-width:560px;font-size:17px;line-height:25px;color:#e6d3ea">
            A few lines about each of them, for the day when a friend asks. Only
            you can open this notebook.
          </p>

          <div style={PAPER}>
            <textarea
              aria-label="A line about someone you know"
              placeholder="Ivo: plays the accordion, repairs his own"
              rows={2}
              value={s.draft}
              onChange={setDraft(s)}
              style={FIELD}
            />
            <div style="display:flex;flex-wrap:wrap;gap:6px 14px;align-items:center;margin:10px 0 0">
              <button
                type="button"
                data-pending-group="write"
                data-pending-text="Writing …"
                onClick={() => write(s)({ message: s.draft })}
                style={SOLID_BUTTON}
              >
                Write it in
              </button>
              <span
                data-pending-output="write"
                style="font-size:15px;line-height:20px;color:#5c6683"
              />
              <span style="font-size:15px;line-height:20px;color:#5c6683">
                One person on each line, a name first.
              </span>
            </div>
            <span data-pending-output="person" style="color:#22408c">
              {s.open === undefined ? "" : `Editing ${s.open.name}`}
            </span>
            <ul style="margin:18px 0 0;padding:0">
              {s.people.toSorted((a, b) => a.name < b.name ? -1 : 1).map((
                person,
              ) => (
                <li style="display:block;margin:0;padding:0;border-bottom:1px solid #b9cfe6">
                  <button
                    type="button"
                    aria-pressed={s.open === person}
                    data-pending-group="person"
                    data-pending-pressed={s.open === person ? "false" : "true"}
                    data-pending-rest="false"
                    data-pending-text={s.open === person
                      ? ""
                      : `Editing ${person.name}`}
                    onClick={() => choose(s)({ person })}
                    style={`${WRITING};display:block;width:100%;margin:0;padding:12px 0 8px;border:0;background-color:transparent;text-align:left;cursor:pointer;color:#22408c`}
                  >
                    <strong style="color:#14265c">{person.name}</strong>:{" "}
                    {person.note}{" "}
                    <span style="font-size:15px;color:#6b7694">
                      {person.example ? "(example) " : ""}
                      {person.year}
                    </span>
                  </button>
                  {s.open === person && (
                    <div style="margin:0 0 14px">
                      <textarea
                        aria-label={`What you know about ${person.name}`}
                        rows={3}
                        value={person.note}
                        onChange={rewrite(s)}
                        style={FIELD}
                      />
                      <button
                        type="button"
                        onClick={() => forget(s)({ person })}
                        style={`${INK_BUTTON};margin:8px 0 0`}
                      >
                        Tear this line out
                      </button>
                    </div>
                  )}
                </li>
              ))}
            </ul>
            {s.people.length === 0 && (
              <div
                style={`${WRITING};color:#6b7694`}
              >
                <p style="margin:0;padding:10px 0;border-bottom:1px solid #b9cfe6">
                  Who can fix what others throw away?
                </p>
                <p style="margin:0;padding:10px 0;border-bottom:1px solid #b9cfe6">
                  Who speaks a language nobody asks about?
                </p>
                <p style="margin:0;padding:10px 0;border-bottom:1px solid #b9cfe6">
                  Who would be glad if somebody called?
                </p>
              </div>
            )}
          </div>

          <div style="margin:22px 0 0">
            {!examples && s.people.length < 4 && (
              <button type="button" onClick={tryOut(s)} style={LINING_BUTTON}>
                Try it with nine invented people
              </button>
            )}
            {examples && (
              <button
                type="button"
                onClick={clearExamples(s)}
                style={LINING_BUTTON}
              >
                Take the invented people out
              </button>
            )}
          </div>
        </div>
      </div>
    ),
  };
});
