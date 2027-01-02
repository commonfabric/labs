/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Guests of a potluck offer what they bring, and the table shows what is still
 * missing. Each plate is one thing that the host asked for.
 *
 * Practice for level 5. Uses what 06, 08, 21 and 22 show. `actions.ts` has
 * the handlers, and `dishes.ts` the list of the host and the look of the table.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { join, nameIn, nameOf, pictureOf } from "../../people.ts";
import {
  ask,
  askNoMore,
  bringOther,
  comeEmpty,
  offer,
  setNote,
  setWhen,
  type State,
  stayHome,
  withdraw,
} from "./actions.ts";
import {
  checks,
  face,
  foodStyle,
  heading,
  line,
  listText,
  missingText,
  noteStyle,
  oneLine,
  placeStyle,
  plateStyle,
  quiet,
  section,
  wrap,
} from "./dishes.ts";

export default pattern((s: PatternState<State>, { viewer }) => {
  const me = s.people.find((p) => p.principal === viewer);
  const ownName = nameIn(s.profile, viewer);
  const role = myRole();
  const canWrite = role === "owner" || role === "writer";

  const places = s.dishes.map((dish) => {
    const offer = s.offers.find((o) => o.dish === dish);
    const by = s.people.find((p) =>
      offer !== undefined && p.principal === offer.by
    );
    return {
      dish,
      taken: offer !== undefined,
      mine: offer !== undefined && offer.by === viewer,
      who: by === undefined ? "missing" : nameOf(by),
    };
  });
  const guests = s.people.map((person) => {
    const text = listText(s.offers.filter((o) => o.by === person.principal));
    return {
      person,
      name: nameOf(person),
      brings: text !== ""
        ? text
        : s.emptyHands.some((e) => e.by === person.principal)
        ? "Brings a good appetite"
        : "Is still thinking",
    };
  });
  const missing = places.filter((p) => !p.taken);
  const own = s.offers.filter((o) => o.by === viewer);
  const undecided = own.length === 0 &&
    !s.emptyHands.some((e) => e.by === viewer);

  const joinHere = join(s);
  const bring = offer(s);
  const other = bringOther(s);
  const write = setNote(s);
  const back = withdraw(s);
  const empty = comeEmpty(s);
  const away = stayHome(s);
  const askFor = ask(s);
  const drop = askNoMore(s);
  const moveTo = setWhen(s);

  return {
    places,
    missing: missing.length,
    guests: guests.map((g) => ({ name: g.name, brings: g.brings })),
    offers: s.offers,
    join: joinHere,
    offer: bring,
    bringOther: other,
    setNote: write,
    withdraw: back,
    comeEmpty: empty,
    stayHome: away,
    ask: askFor,
    askNoMore: drop,
    setWhen: moveTo,
    [TITLE]: "Potluck",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#2b5c9e", dark: "#9cc3f5" } }}>
        <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1.75rem;box-sizing:border-box;width:100%;max-width:46rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <header style="text-align:center">
            <h1 style="margin:0;font-size:2rem">Everybody brings something</h1>
            <p style={`margin:0.25rem 0 0;${wrap};${quiet}`}>{s.when}</p>
          </header>

          {!canWrite && (
            <p style={`margin:0;text-align:center;${quiet}`}>
              You can look at the table, but not offer anything.
            </p>
          )}
          {canWrite && me === undefined && (
            <div style={section}>
              {ownName !== "" && (
                <cf-button
                  color="primary"
                  variant="solid"
                  size="lg"
                  onClick={() => joinHere({})}
                >
                  I am coming: {ownName}
                </cf-button>
              )}
              <cf-message-input
                aria-label="Your name"
                placeholder={ownName === ""
                  ? "Are you coming? Your name"
                  : "Or under another name"}
                buttonText="I am coming"
                oncf-send={(e) =>
                  joinHere({ name: e.message })}
              />
            </div>
          )}

          <section
            aria-label="The table"
            style="border-radius:0.5rem;overflow:hidden;background-color:var(--cf-theme-color-primary-soft);box-shadow:0 2px 10px #0003"
          >
            <div style="display:flex;color:var(--cf-theme-color-primary)">
              <svg viewBox="0 0 480 20" width="100%" aria-hidden="true">
                <path d={checks()} fill="currentColor" opacity={0.6} />
              </svg>
            </div>
            <p
              role="status"
              style="margin:0;padding:1.25rem 1rem 0.5rem;text-align:center;font-size:1.25rem;font-weight:700"
            >
              {missingText(missing.length)}
            </p>
            <div style="display:grid;grid-template-columns:repeat(auto-fill, minmax(5.75rem, 1fr));gap:1.25rem 0.5rem;padding:0.75rem 0.75rem 1.5rem">
              {places.map((p) => (
                <button
                  type="button"
                  aria-label={p.taken || me === undefined
                    ? `${p.dish.title}: ${p.who}`
                    : `Bring: ${p.dish.title}`}
                  disabled={p.taken || me === undefined}
                  style={placeStyle}
                  onClick={() => bring({ dish: p.dish })}
                >
                  <span style={plateStyle(p.taken, p.mine)}>
                    <span style={foodStyle(p.taken)}>{p.dish.icon}</span>
                  </span>
                  <span style={`max-width:100%;${wrap}`}>{p.dish.title}</span>
                  <span style={oneLine}>{p.who}</span>
                </button>
              ))}
            </div>
          </section>

          {me !== undefined && (
            <section style={section} aria-label="What you bring">
              <h2 style={heading}>You bring</h2>
              {own.length === 0 && (
                <p style={`margin:0;${quiet}`}>
                  {undecided
                    ? "Press an empty plate to fill it."
                    : "Yourself and a good appetite. A plate is still welcome."}
                </p>
              )}
              {own.map((o) => (
                <div style={line}>
                  <span style="font-size:1.75rem">{o.dish.icon}</span>
                  <div style="flex:1;min-width:0">
                    <strong style={wrap}>{o.dish.title}</strong>
                    <input
                      aria-label={`Note: ${o.dish.title}`}
                      placeholder="Vegan? With nuts?"
                      style={noteStyle}
                      value={o.note}
                      onChange={(e) => write({ offer: o, note: e.value })}
                    />
                  </div>
                  <cf-button
                    variant="outline"
                    aria-label={`Withdraw: ${o.dish.title}`}
                    onClick={() =>
                      back({ offer: o })}
                  >
                    Withdraw
                  </cf-button>
                </div>
              ))}
              <cf-message-input
                aria-label="Something else"
                placeholder="Something that is not on the table"
                buttonText="Bring it"
                oncf-send={(e) =>
                  other({ title: e.message })}
              />
              {undecided && (
                <div>
                  <cf-button variant="ghost" onClick={empty}>
                    I bring only myself
                  </cf-button>
                </div>
              )}
            </section>
          )}

          <section style={section} aria-label="Who comes">
            <h2 style={heading}>
              {guests.length === 0
                ? "Nobody has answered yet"
                : `${guests.length} at the table`}
            </h2>
            {guests.map((g) => {
              const picture = pictureOf(g.person);
              return (
                <div style={line}>
                  {picture === undefined
                    ? <cf-avatar name={g.name} size="lg" />
                    : <img alt="" src={picture} style={face} />}
                  <div style={wrap}>
                    <strong>{g.name}</strong>
                    <div style={quiet}>{g.brings}</div>
                  </div>
                </div>
              );
            })}
          </section>

          {me !== undefined && (
            <details>
              <summary>I cannot come after all</summary>
              <div style={`${section};padding:0.75rem 1rem`}>
                <span>What you offered is missing again then.</span>
                <div>
                  <cf-button variant="outline" onClick={away}>
                    Take me off the list
                  </cf-button>
                </div>
              </div>
            </details>
          )}

          {role === "owner" && (
            <details>
              <summary>For the host</summary>
              <div style={`${section};padding:0.75rem 1rem`}>
                <input
                  aria-label="When and where"
                  style={noteStyle}
                  value={s.when}
                  onChange={(e) => moveTo({ when: e.value })}
                />
                {missing.map((p) => (
                  <div style={line}>
                    <span style={`flex:1;${wrap}`}>
                      {p.dish.icon} {p.dish.title}
                    </span>
                    <cf-button
                      variant="ghost"
                      size="sm"
                      aria-label={`Not needed: ${p.dish.title}`}
                      onClick={() => drop({ dish: p.dish })}
                    >
                      Not needed
                    </cf-button>
                  </div>
                ))}
                <cf-message-input
                  aria-label="Ask for something"
                  placeholder="What else does the table need?"
                  buttonText="Ask"
                  oncf-send={(e) => askFor({ title: e.message })}
                />
              </div>
            </details>
          )}
        </div>
      </cf-theme>
    ),
  };
});
