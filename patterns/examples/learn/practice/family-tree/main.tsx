/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows a family as a fan: one person in the middle, and three rings of
 * ancestors around them. Press a name to put that person in the middle.
 *
 * Practice for level 4. Uses what 08, 10, 13, 16 and 18 show. `family.ts` has
 * the rules of a family, `actions.ts` the handlers, `fan.ts` the drawing, and
 * `starters.ts` an invented family.
 */

import {
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import {
  add,
  ask,
  askToUnlink,
  cancel,
  pressPlace,
  remove,
  rename,
  setBorn,
  show,
  type State,
  undo,
  unlink,
} from "./actions.ts";
import {
  ancestors,
  childAt,
  firstName,
  labelAt,
  partnersOf,
  personOf,
  question,
  tieOf,
  unfit,
  yearOf,
} from "./family.ts";
import { colorOf, outline, placeStyle, turnOf } from "./fan.ts";
import {
  chipsStyle,
  chipStyle,
  cutStyle,
  formStyle,
  headStyle,
  inputStyle,
  middleStyle,
  mutedStyle,
  rowStyle,
  wrapStyle,
} from "./styles.ts";

export default pattern((s: PatternState<State>) => {
  const person = personOf(s.people, s.middle) ?? s.people.at(0);
  const id = person?.id ?? 0;
  const fan = ancestors(s.people, id);
  const parents = s.people.filter((one) =>
    one.id === person?.parentA || one.id === person?.parentB
  );
  const partnerIds = partnersOf(s.couples, id);
  const relatives = person === undefined ? [] : s.people
    .map((one) => ({
      one,
      tie: tieOf(s.people, { person, parents, partnerIds }, one),
    }))
    .filter((row) => row.tie.kind !== "none")
    .toSorted((a, b) => a.tie.order - b.tie.order || a.one.born - b.one.born);
  const role = s.role;
  // A `Set` is quick to ask for every person, where a long array is not.
  const not = new Set<number>();
  for (const one of role ? unfit(s.people, s.couples, role) : []) not.add(one);
  const fitting = s.people
    .filter((one) => role !== undefined && !not.has(one.id))
    .toSorted((a, b) => a.born - b.born);
  return {
    middle: person?.name,
    born: person?.born,
    fan: fan.slice(2).map((one) => one?.name ?? "?"),
    relatives: relatives.map(({ one, tie }) => `${one.name}, ${tie.text}`),
    fitting: fitting.map((one) => one.name),
    show: show(s),
    ask: ask(s),
    add: add(s),
    [TITLE]: "Family tree",
    [UI]: (
      <cf-theme
        theme={{
          accentColor: { light: "#7a4a21", dark: "#e3b98c" },
          fontFamily: "Iowan Old Style, Palatino, Georgia, serif",
        }}
      >
        <div style="display:flex;flex-wrap:wrap;align-items:flex-start;justify-content:center;gap:1.5rem 3rem;box-sizing:border-box;width:100%;max-width:70rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <section
            aria-label="Ancestors"
            style="position:relative;flex:1 1 20rem;min-width:0;max-width:38rem;aspect-ratio:3 / 2"
          >
            <svg viewBox="0 0 360 240" width="100%" aria-hidden="true">
              {[2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15].map((place) =>
                childAt(fan, place) !== undefined && (
                  <path
                    d={outline(place)}
                    transform={`rotate(${turnOf(place)} 180 180)`}
                    fill={fan[place] === undefined
                      ? "currentColor"
                      : colorOf(place)}
                    fill-opacity={fan[place] === undefined ? 0.07 : 0.4}
                  />
                )
              )}
            </svg>
            {person !== undefined && (
              <h1 style={middleStyle}>
                <span style={cutStyle}>{firstName(person.name)}</span>
                <small>{yearOf(person.born)}</small>
              </h1>
            )}
            {[2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15].map((place) =>
              childAt(fan, place) !== undefined && (
                <button
                  type="button"
                  aria-label={labelAt(fan, place)}
                  title={labelAt(fan, place)}
                  style={placeStyle(place)}
                  onClick={() =>
                    pressPlace(s)({
                      id: fan[place]?.id,
                      child: childAt(fan, place)?.id ?? 0,
                      second: place % 2 === 1,
                    })}
                >
                  <span style={cutStyle}>
                    {firstName(fan[place]?.name ?? "?")}
                    <br />
                    <small>{yearOf(fan[place]?.born ?? 0)}</small>
                  </span>
                </button>
              )
            )}
          </section>
          <section
            aria-label="Relatives"
            style="flex:1 1 18rem;min-width:0;display:flex;flex-direction:column;gap:1rem"
          >
            {s.removed !== undefined && (
              <div style={rowStyle}>
                <span style={wrapStyle}>{s.removed.name} was removed.</span>
                <cf-button variant="outline" onClick={undo(s)}>Undo</cf-button>
              </div>
            )}
            {role !== undefined || person === undefined
              ? (
                <div style={formStyle}>
                  <h2 style={headStyle}>
                    {role === undefined
                      ? "Begin with yourself"
                      : question(s.people, role)}
                  </h2>
                  {
                    /* The question about the parents of somebody has a field
                      for each child. With one field for all, a name that is not
                      sent yet would stay there, and answer the next question. */
                  }
                  {role?.kind !== "parent"
                    ? (
                      <cf-message-input
                        aria-label="Name and year"
                        placeholder="Hanne Lund, 1929"
                        buttonText="Add"
                        oncf-send={(e) => add(s)({ text: e.message })}
                      />
                    )
                    : (
                      <div>
                        {s.people.map((one) =>
                          one.id === role.child && (
                            <cf-message-input
                              aria-label="Name and year"
                              placeholder="Hanne Lund, 1929"
                              buttonText="Add"
                              oncf-send={(e) => add(s)({ text: e.message })}
                            />
                          )
                        )}
                      </div>
                    )}
                  {
                    /* Closed at first. This form takes the place of the button
                      that opened it, and a second quick press would choose
                      whoever is there. */
                  }
                  {fitting.length > 0 && (
                    <details>
                      <summary style="cursor:pointer">
                        Or choose somebody who is here already
                      </summary>
                      {role?.kind !== "partner" && (
                        <p style={mutedStyle}>
                          Nobody can be their own ancestor, so some are missing.
                        </p>
                      )}
                      <div style={`${chipsStyle};padding-top:0.75rem`}>
                        {fitting.map((one) => (
                          <button
                            type="button"
                            style={chipStyle}
                            aria-label={`Choose ${one.name}`}
                            onClick={() => add(s)({ id: one.id })}
                          >
                            {one.name} <small>{yearOf(one.born)}</small>
                          </button>
                        ))}
                      </div>
                    </details>
                  )}
                  {role !== undefined && (
                    <div>
                      <cf-button variant="ghost" onClick={cancel(s)}>
                        Cancel
                      </cf-button>
                    </div>
                  )}
                </div>
              )
              : (
                <div style={formStyle}>
                  {
                    /* One person at most, so that each has fields of their own.
                      If somebody removes this person while another one types, the
                      name goes with the field, and not to the next person. */
                  }
                  {s.people.filter((one) => one.id === id).map((one) => (
                    <div style="display:grid;grid-template-columns:minmax(0, 1fr) 4rem;gap:0.75rem">
                      <input
                        aria-label="Name"
                        style={inputStyle}
                        value={one.name}
                        onChange={(e) =>
                          rename(s)({ id: one.id, name: e.value })}
                      />
                      <input
                        aria-label="Year of birth"
                        placeholder="Year"
                        style={inputStyle}
                        value={yearOf(one.born)}
                        onChange={(e) =>
                          setBorn(s)({ id: one.id, year: e.value })}
                      />
                    </div>
                  ))}
                  {relatives.map(({ one, tie }) => (
                    <div style={rowStyle}>
                      <span style={wrapStyle}>
                        <button
                          type="button"
                          style={chipStyle}
                          onClick={() => show(s)({ id: one.id })}
                        >
                          {one.name} <small>{yearOf(one.born)}</small>
                        </button>{" "}
                        <span style={mutedStyle}>{tie.text}</span>
                      </span>
                      {tie.kind === "partner" && (
                        <cf-button
                          variant="ghost"
                          aria-label={`Add a child with ${one.name}`}
                          onClick={() =>
                            ask(s)({
                              role: {
                                kind: "child",
                                parent: id,
                                other: one.id,
                              },
                            })}
                        >
                          Add a child
                        </cf-button>
                      )}
                      {tie.kind !== "sibling" && s.leaving !== one.id && (
                        <cf-button
                          variant="ghost"
                          color="neutral"
                          aria-label={`Unlink ${one.name}`}
                          onClick={() => askToUnlink(s)({ other: one.id })}
                        >
                          Unlink
                        </cf-button>
                      )}
                      {s.leaving === one.id && (
                        <cf-button
                          aria-label={`Yes, unlink ${one.name}`}
                          onClick={() => unlink(s)({ id, other: one.id })}
                        >
                          Yes, unlink
                        </cf-button>
                      )}
                      {s.leaving === one.id && (
                        <cf-button
                          variant="ghost"
                          color="neutral"
                          aria-label={`Keep ${one.name}`}
                          onClick={() => askToUnlink(s)({})}
                        >
                          Keep
                        </cf-button>
                      )}
                    </div>
                  ))}
                  <div style={chipsStyle}>
                    <cf-button
                      variant="outline"
                      onClick={() =>
                        ask(s)({ role: { kind: "partner", of: id } })}
                    >
                      Add a partner
                    </cf-button>
                    <cf-button
                      variant="outline"
                      onClick={() =>
                        ask(s)({
                          role: { kind: "child", parent: id, other: 0 },
                        })}
                    >
                      Add a child
                    </cf-button>
                    <cf-button
                      variant="ghost"
                      onClick={() => remove(s)({ id })}
                    >
                      Remove this person
                    </cf-button>
                  </div>
                </div>
              )}
            <details>
              <summary style="cursor:pointer">
                Everybody, {s.people.length} people
              </summary>
              <div style={`${chipsStyle};padding-top:0.75rem`}>
                {s.people.toSorted((a, b) => a.born - b.born).map((one) => (
                  <button
                    type="button"
                    style={chipStyle}
                    aria-label={`Show ${one.name}`}
                    onClick={() => show(s)({ id: one.id })}
                  >
                    {one.name} <small>{yearOf(one.born)}</small>
                  </button>
                ))}
              </div>
            </details>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
