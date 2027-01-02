/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Friends look for a flat together. Somebody pastes an advertisement, a language
 * model proposes the address, the rent and what is good and bad, and a person
 * corrects that and saves it. Then everybody rates the flat from 1 to 5, and the
 * ratings of a flat stay closed until everybody has rated it.
 *
 * Practice for level 8. Uses what 21, 24, 33, 34 and 37 show.
 *
 * In 24 and in the quiz night, a label on the secret names its readers, and the
 * server refuses everybody else. The label names an input of the instance, so
 * here each flat would need an instance of its own, and whoever saved the flat
 * could name themself as a reader with `cf bind`. This page keeps the closed
 * ratings in a list that it shows to nobody, and copies them to the flat when they
 * open. That is shorter, and it protects more against the other friends.
 *
 * What holds, for the friends, the owners and everybody who can open the page:
 * - Nobody receives a closed rating of somebody else: not on the page, not in
 *   what the server sends to the browser, and not with `cf read`.
 * - A friend cannot read the others and then rate in the same round. An open flat
 *   takes no rating, and `cf undo` of a rating does not close it again.
 *
 * What does not hold:
 * - Everybody can see who has rated and who has not.
 * - The program keeps the secret, and no label does. An owner can install a
 *   version that shows the list, and nothing on the page would tell. Somebody who
 *   changes this program can show it by mistake.
 * - An owner can close open ratings again with `cf recover`, which takes the whole
 *   space back to an earlier state.
 * - "Everybody" is whoever is on the list of friends when the ratings open. An
 *   owner can take somebody off. A friend can also leave after all others have
 *   rated, and read the ratings without having given one.
 * - Once they are open, everybody who can open the page can read the ratings.
 * - Whoever runs the server can read its files.
 *
 * Advertisements are not private. The text goes to the language model of the
 * server, and everybody here can read it after the flat is saved.
 */

import {
  generateObject,
  myRole,
  once,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../../join.tsx";
import { nameOf } from "../../people.ts";
import {
  asLines,
  asRent,
  doubts,
  explain,
  grouped,
  instructions,
  LONGEST,
  POINTS,
  type Reading,
} from "./advert.ts";
import { average, isComplete } from "./flat.ts";
import { House } from "./house.tsx";
import {
  allHere,
  askLeaving,
  discard,
  goOnWithout,
  leave,
  open,
  paste,
  rate,
  read,
  removeFlat,
  save,
  setAddress,
  setBad,
  setGone,
  setGood,
  setRent,
  startAgain,
  type State,
  stay,
  tryExample,
} from "./hunt.ts";
import {
  halves,
  heading,
  label,
  original,
  page,
  quiet,
  row,
  sheet,
  stack,
  street,
  wrap,
} from "./styles.ts";

export default pattern((s: PatternState<State>, { viewer }) => {
  const role = myRole();
  const canWrite = role === "owner" || role === "writer";
  const joined = s.people.some((p) => p.principal === viewer);
  const canRate = joined && s.people.length > 1;

  const answer = generateObject<Reading>({
    system: instructions(s.currency),
    prompt: s.asked,
    key: s.attempt,
  });
  const reading = answer.result;
  const checking = s.asked !== undefined && !answer.pending;
  const address = s.address ?? reading?.address ?? "";
  const rent = s.rent ?? asRent(reading?.rent ?? 0);
  const good = s.good ?? asLines(reading?.good ?? []);
  const bad = s.bad ?? asLines(reading?.bad ?? []);
  const doubt = doubts(s.asked ?? "", address, rent);

  // The newest first, and at the end what is gone. A rating does not change this
  // order. Otherwise another flat could slide under the pointer, and a double
  // click would rate that one too.
  const sorted = s.flats.toReversed().toSorted((a, b) =>
    Number(a.gone) - Number(b.gone)
  );
  const free = s.flats.filter((flat) => !flat.gone);
  const toRate = canRate
    ? free.filter((flat) =>
      flat.votes.length === 0 && !flat.rated.includes(viewer)
    ).length
    : 0;
  const best = free.toSorted((a, b) => average(b) - average(a)).at(0);

  // The last rating does not open the ratings itself. Its sender could read the
  // others, take the rating back with `cf undo` and give another one. The server
  // sends this event, so an undo of the rating leaves the open ratings alone.
  // `s.changes` is the key: after each change the server looks at the flat again.
  const openFlat = open(s);
  const opening = s.flats.map((flat) =>
    once(
      openFlat,
      isComplete(flat, s.people, s.everybody) ? { flat } : undefined,
      s.changes,
    ).pending
  );

  const joinHere = join(s);
  const rateFlat = rate(s);
  const again = startAgain(s);
  const gone = setGone(s);
  const remove = removeFlat(s);
  return {
    people: s.people,
    flats: s.flats,
    opening,
    toRate,
    waiting: answer.pending,
    problem: answer.error,
    reading,
    doubt,
    join: joinHere,
    allHere: allHere(s),
    leave: leave(s),
    goOnWithout: goOnWithout(s),
    read: read(s),
    save: save(s),
    rate: rateFlat,
    open: openFlat,
    startAgain: again,
    setGone: gone,
    removeFlat: remove,
    [TITLE]: "Flat hunt",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#1c4587", dark: "#a3c4f7" } }}>
        <div style={page}>
          <header style={stack}>
            <h1 style="margin:0;font-size:2rem;line-height:1.1">Flat hunt</h1>
            <p role="status" aria-label="Summary" style="margin:0">
              {s.flats.length === 0
                ? "No flats yet. The first advertisement starts the street."
                : toRate === 1
                ? "One flat waits for your rating."
                : toRate > 1
                ? `${toRate} flats wait for your rating.`
                : "Nothing waits for you."}
            </p>
            {best !== undefined && best.votes.length > 0 && (
              <p role="note" aria-label="Best" style="margin:0">
                The best so far is {best.address}, with{" "}
                {average(best).toFixed(1)} of 5.
              </p>
            )}
            {joined && s.people.length > 1 && !s.everybody && (
              <div style={row}>
                <p style={quiet}>
                  No ratings open before all of you have joined.
                </p>
                <cf-button
                  size="sm"
                  color="primary"
                  variant="outline"
                  onClick={allHere(s)}
                >
                  Everybody is here
                </cf-button>
              </div>
            )}
          </header>

          {!canWrite && (
            <p style={quiet}>You can look around, but not add or rate flats.</p>
          )}
          <Join
            why="Join the hunt to add flats and to rate them. The others see your name."
            people={s.people}
            profile={s.profile}
            join={joinHere}
          />

          {joined && !checking && (
            <section aria-label="New flat" style={sheet}>
              <h2 style={heading}>Found one?</h2>
              <cf-textarea
                aria-label="Advertisement"
                placeholder="Paste the text of an advertisement"
                rows={5}
                value={s.text}
                disabled={answer.pending && s.asked !== undefined}
                oncf-input={paste(s)}
              />
              <div style={row}>
                <cf-button
                  color="primary"
                  variant="solid"
                  disabled={s.asked !== undefined}
                  onClick={read(s)}
                >
                  Read it
                </cf-button>
                {s.flats.length === 0 && s.text === "" && (
                  <cf-button variant="ghost" onClick={tryExample(s)}>
                    Try an example
                  </cf-button>
                )}
                {s.asked !== undefined && (
                  <cf-button variant="ghost" onClick={discard(s)}>
                    Cancel
                  </cf-button>
                )}
              </div>
              <p role="status" aria-label="Reading" style={quiet}>
                {s.asked !== undefined
                  ? "Reading the advertisement…"
                  : s.text.length >= LONGEST
                  ? `The text ends here after ${
                    grouped(LONGEST)
                  } characters. Is the rent still in it?`
                  : "The text goes to the language model of this server. You check the answer before anything is saved."}
              </p>
            </section>
          )}

          {joined && checking && (
            <section aria-label="Check the flat" style={sheet}>
              <h2 style={heading}>Is this right?</h2>
              {answer.error !== undefined && (
                <p role="alert" style="margin:0">{explain(answer.error)}</p>
              )}
              <div style={halves}>
                <pre aria-label="Original" style={original}>{s.asked}</pre>
                <div style={stack}>
                  <div style={label}>
                    Address
                    <cf-textarea
                      aria-label="Address"
                      rows={2}
                      value={address}
                      oncf-input={setAddress(s)}
                    />
                  </div>
                  <div style={label}>
                    Rent a month in {s.currency}, blank if nobody says
                    <cf-input
                      aria-label="Rent"
                      inputmode="numeric"
                      value={rent}
                      oncf-input={setRent(s)}
                    />
                  </div>
                  <div style={label}>
                    Good, one on each line
                    <cf-textarea
                      aria-label="Good"
                      rows={POINTS}
                      value={good}
                      oncf-input={setGood(s)}
                    />
                  </div>
                  <div style={label}>
                    Bad, one on each line
                    <cf-textarea
                      aria-label="Bad"
                      rows={POINTS}
                      value={bad}
                      oncf-input={setBad(s)}
                    />
                  </div>
                </div>
              </div>
              <p role="status" aria-label="Doubts" style="margin:0">
                {doubt === ""
                  ? "The address and the rent stand in the text. Please check the points."
                  : `⚠️ ${doubt}`}
              </p>
              <div style={row}>
                <cf-button
                  color="primary"
                  variant="solid"
                  onClick={() =>
                    save(s)({ address, rent, good, bad })}
                >
                  Save this flat
                </cf-button>
                <cf-button variant="ghost" onClick={discard(s)}>
                  Back to the text
                </cf-button>
              </div>
            </section>
          )}

          <div style={street}>
            {sorted.map((flat) => (
              <House
                flat={flat}
                people={s.people}
                currency={s.currency}
                joined={joined}
                rate={rateFlat}
                startAgain={again}
                setGone={gone}
                removeFlat={remove}
              />
            ))}
          </div>

          {s.people.length > 0 && (
            <section aria-label="Friends" style={stack}>
              <h2 style={heading}>Who is looking</h2>
              {s.people.map((person) => {
                // Computed before `nameOf()` reads the profile. A component takes
                // no value that depends on a private one.
                const own = person.principal === viewer;
                const drop = own
                  ? "Leave the hunt"
                  : `Go on without ${person.name}`;
                const asked = s.leaving === person;
                return (
                  <div style={stack}>
                    <div style={row}>
                      <span style={wrap}>{nameOf(person)}</span>
                      {(own ? canWrite : role === "owner") && !asked && (
                        <cf-button
                          size="sm"
                          variant="ghost"
                          aria-label={drop}
                          onClick={() => askLeaving(s)({ person })}
                        >
                          {own ? "Leave" : "Go on without"}
                        </cf-button>
                      )}
                    </div>
                    {asked && (
                      <div style={row}>
                        <p style={quiet}>
                          Ratings that wait only for {own ? "you" : person.name}
                          {" "}
                          open at once. Nobody can close them again.
                        </p>
                        {own && (
                          <cf-button size="sm" onClick={leave(s)}>
                            Yes, leave
                          </cf-button>
                        )}
                        {!own && (
                          <cf-button
                            size="sm"
                            onClick={() => goOnWithout(s)({ person })}
                          >
                            Yes, go on
                          </cf-button>
                        )}
                        <cf-button
                          size="sm"
                          variant="ghost"
                          onClick={stay(s)}
                        >
                          No
                        </cf-button>
                      </div>
                    )}
                  </div>
                );
              })}
            </section>
          )}
        </div>
      </cf-theme>
    ),
  };
});
