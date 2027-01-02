/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Friends agree on a film. Each person has one vote and can move it until the
 * vote is closed, and everybody sees the result change.
 *
 * New here: one row per person in a shared list, a value that each person has
 * for themselves (`PerUser`), and a result that the page derives from the votes
 * of all.
 */

import {
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  type PerUser,
  type Principal,
  type RequiresOwner,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../join.tsx";
import { nameOf, type People, pictureOf } from "../people.ts";
import {
  type Film,
  type FilmList,
  leading,
  standing,
  type Vote,
} from "./films.ts";
import { face, quiet, row, ticket } from "./styles.ts";

interface State extends People {
  films: FilmList;

  /** Shared, because everybody needs the votes of all to see the result. */
  votes: Default<Vote[], []>;

  /** The film that was removed last, so that it can come back. */
  removed?: { title: string; about: string; icon: string; minutes?: number };

  /** The title for this evening, once the vote is closed. */
  chosen?: string;

  /**
   * How long this person can stay, or 0 for as long as it takes. With `PerUser`
   * each person has a value of their own, and finds it again on every device.
   * That alone does not make a value secret.
   */
  stay: PerUser<Default<number, 0>>;
}

/** Votes and the list of films change only for people with a name, until the end. */
function checkOpen(s: PatternState<State>, sender: Principal) {
  if (s.chosen !== undefined) throw new Error("The vote is closed.");
  if (!s.people.some((p) => p.principal === sender)) {
    throw new Error("Say who you are first.");
  }
}

/**
 * Gives the sender's vote to a film, or takes it back from the film. A person
 * has at most one row in `votes`, so a vote for another film moves it.
 */
const vote = handler<{ film: Film; yes: boolean }, State>(
  ({ film, yes }, s, { issuer }) => {
    checkOpen(s, issuer);
    if (!s.films.includes(film)) throw new Error("That film is gone.");
    const mine = s.votes.find((v) => v.by === issuer);
    if (!yes) {
      if (mine !== undefined && mine.film === film) s.votes.remove(mine);
    } else if (mine === undefined) {
      s.votes.push({ by: issuer, film });
    } else {
      mine.film = film;
    }
  },
);

/** Ends the vote. After a tie, chance decides among the leading films. */
const close = handler<RequiresOwner<void>, State>((_, s, { random }) => {
  // The second of two quick presses must not draw again.
  if (s.chosen !== undefined) return;
  const best = leading(s.films, s.votes);
  if (best.length === 0) throw new Error("Nobody has voted yet.");
  s.chosen = best.at(Math.floor(random() * best.length))?.title;
});

const reopen = handler<RequiresOwner<void>, State>((_, s) => {
  s.chosen = undefined;
});

/** Only the sender's own `stay` changes. Others keep theirs. */
const setStay = handler<{ minutes: number }, State>(({ minutes }, s) => {
  s.stay = minutes;
});

const suggest = handler<{ title: string }, State>(
  ({ title }, s, { issuer }) => {
    checkOpen(s, issuer);
    const trimmed = title.trim();
    if (trimmed === "") throw new Error("Which film?");
    s.films.push({ title: trimmed, about: "", icon: "🎬" });
  },
);

/**
 * The next film moves up, so the second of two quick presses can remove that one
 * too. `putBack` is for that film.
 */
const removeFilm = handler<{ film: Film }, State>(({ film }, s, { issuer }) => {
  checkOpen(s, issuer);
  if (s.votes.some((v) => v.film === film)) {
    throw new Error("Somebody wants to see this one.");
  }
  const { title, about, icon, minutes } = film;
  s.removed = { title, about, icon, minutes };
  s.films.remove(film);
});

const putBack = handler<void, State>((_, s, { issuer }) => {
  checkOpen(s, issuer);
  if (s.removed === undefined) return;
  const { title, about, icon, minutes } = s.removed;
  s.films.push({ title, about, icon, minutes });
  s.removed = undefined;
});

export default pattern((s: PatternState<State>, { viewer }) => {
  const me = s.people.find((p) => p.principal === viewer);
  const role = myRole();
  const open = s.chosen === undefined;

  const result = s.chosen ?? standing(leading(s.films, s.votes));
  const films = s.films.map((film) => {
    const votes = s.votes.filter((v) => v.film === film);
    return {
      film,
      votes: votes.length,
      mine: votes.some((v) => v.by === viewer),
      tooLong: s.stay > 0 && (film.minutes ?? 0) > s.stay,
      voters: s.people.filter((p) => votes.some((v) => v.by === p.principal)),
    };
  });

  const joinHere = join(s);
  const voteFor = vote(s);
  const closeHere = close(s);
  const openAgain = reopen(s);
  const chooseStay = setStay(s);
  const add = suggest(s);
  const remove = removeFilm(s);
  const back = putBack(s);

  return {
    people: s.people.map((p) => ({ name: nameOf(p) })),
    films: films.map((f) => ({
      film: f.film,
      title: f.film.title,
      votes: f.votes,
      tooLong: f.tooLong,
    })),
    result,
    join: joinHere,
    vote: voteFor,
    close: closeHere,
    reopen: openAgain,
    setStay: chooseStay,
    suggest: add,
    removeFilm: remove,
    [TITLE]: "Movie night",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#a61e2e", dark: "#f2b84b" } }}>
        <div style="display:grid;gap:1.25rem;width:100%;max-width:48rem;margin:0 auto;padding:1.5rem 1rem;box-sizing:border-box">
          <header style="display:grid;justify-items:center;gap:0.5rem;padding:1.5rem 1rem;border:6px dotted var(--cf-theme-color-primary);border-radius:1rem;text-align:center;background-color:var(--cf-theme-color-surface)">
            <span style={quiet}>
              {open ? "Movie night" : "Tonight we watch"}
            </span>
            <h1
              role="status"
              style="margin:0;font-size:2rem;text-transform:uppercase;letter-spacing:0.06em"
            >
              {result}
            </h1>
            {s.people.length > 0 && (
              <span style={quiet}>
                {s.votes.length} of {s.people.length} have voted
              </span>
            )}
          </header>

          <div style="display:flex;flex-wrap:wrap;justify-content:center;gap:1.25rem">
            {s.people.map((person) => {
              const theirs = s.votes.find((v) =>
                v.by === person.principal
              );
              const picture = pictureOf(person);
              return (
                <div style="display:grid;justify-items:center;gap:0.25rem">
                  {picture === undefined
                    ? <cf-avatar name={nameOf(person)} size="lg" />
                    : <img alt="" src={picture} style={face} />}
                  <span>
                    {nameOf(person)}{" "}
                    {theirs === undefined ? "💭" : theirs.film.icon}
                  </span>
                </div>
              );
            })}
          </div>

          <Join
            why="Say who you are to vote. The others see your name."
            people={s.people}
            profile={s.profile}
            join={joinHere}
          />

          {open && (
            <div style={row}>
              <span style="width:100%">How long can you stay?</span>
              {[0, 120, 100].map((minutes) => (
                <cf-button
                  size="sm"
                  color="primary"
                  variant={s.stay === minutes ? "solid" : "outline"}
                  aria-pressed={s.stay === minutes}
                  onClick={() => chooseStay({ minutes })}
                >
                  {minutes === 0 ? "All night" : `${minutes} min`}
                </cf-button>
              ))}
            </div>
          )}

          <div style="display:grid;gap:1rem;grid-template-columns:repeat(auto-fill,minmax(18rem,1fr))">
            {films.map((f) => {
              // A button takes only values that everybody here may read, so
              // they come before the names, which can be private.
              const removeLabel = `Remove: ${f.film.title}`;
              const voteLabel = `Vote: ${f.film.title}`;
              const mine = f.mine;
              return (
                <article style={ticket(mine)}>
                  <span style="font-size:3rem;line-height:1">
                    {f.film.icon}
                  </span>
                  <div style="display:grid;gap:0.5rem;flex:1;min-width:0">
                    <div style={row}>
                      <strong style="flex:1;min-width:0">{f.film.title}</strong>
                      {open && me !== undefined && f.votes === 0 && (
                        <cf-button
                          aria-label={removeLabel}
                          variant="ghost"
                          onClick={() => remove({ film: f.film })}
                        >
                          ✕
                        </cf-button>
                      )}
                    </div>
                    {f.film.about !== "" && (
                      <span style={quiet}>{f.film.about}</span>
                    )}
                    {f.film.minutes !== undefined && (
                      <span style={quiet}>
                        {f.film.minutes}{" "}
                        min{f.tooLong ? ", too long for you" : ""}
                      </span>
                    )}
                    <span>
                      {f.votes === 0
                        ? "No votes"
                        : `Votes: ${f.voters.map((p) => nameOf(p)).join(", ")}`}
                    </span>
                    {open && me !== undefined && (
                      <div>
                        <cf-button
                          aria-label={voteLabel}
                          aria-pressed={mine}
                          color="primary"
                          variant={mine ? "solid" : "outline"}
                          onClick={() => voteFor({ film: f.film, yes: !mine })}
                        >
                          {mine ? "Your vote" : "Vote"}
                        </cf-button>
                      </div>
                    )}
                  </div>
                </article>
              );
            })}
          </div>

          {open && me !== undefined && s.removed !== undefined && (
            <div role="status" style={row}>
              <cf-button variant="outline" onClick={back}>Undo</cf-button>
              <span>{s.removed.title} is off the list.</span>
            </div>
          )}

          {open && me !== undefined && (
            <cf-message-input
              aria-label="Another film"
              placeholder="Another film"
              buttonText="Suggest"
              oncf-send={(e) => add({ title: e.message })}
            />
          )}

          {role === "owner" && (open
            ? (
              <cf-button variant="outline" onClick={closeHere}>
                Close the vote
              </cf-button>
            )
            : (
              <cf-button variant="outline" onClick={openAgain}>
                Vote again
              </cf-button>
            ))}
        </div>
      </cf-theme>
    ),
  };
});
