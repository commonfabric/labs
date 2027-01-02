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
  type PerSession,
  type PerUser,
  type RequiresOwner,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { join, nameIn, nameOf, type People, pictureOf } from "../people.ts";
import { type Film, type FilmList, leading, type Vote } from "./films.ts";

interface State extends People {
  films: FilmList;

  /** Shared, because everybody needs the votes of all to see the result. */
  votes: Default<Vote[], []>;

  /** The film of the evening, once the vote is closed. */
  chosen?: Film;

  /**
   * How long this person can stay, or 0 for as long as it takes. With `PerUser`
   * each person has a value of their own, and finds it again on every device.
   * That alone does not make a value secret.
   */
  stay: PerUser<Default<number, 0>>;

  newMinutes: PerSession<Default<number, 100>>;
}

/**
 * Gives the sender's vote to a film. A person has at most one row in `votes`,
 * so a second press moves the vote, and a press on the same film takes it back.
 */
const vote = handler<{ film: Film }, State>(({ film }, s, { issuer }) => {
  if (s.chosen !== undefined) throw new Error("The vote is closed.");
  if (!s.people.some((p) => p.principal === issuer)) {
    throw new Error("Say who you are first.");
  }
  if (!s.films.includes(film)) throw new Error("That film is gone.");
  const mine = s.votes.find((v) => v.by === issuer);
  if (mine === undefined) s.votes.push({ by: issuer, film });
  else if (mine.film === film) s.votes.remove(mine);
  else mine.film = film;
});

/** Ends the vote. After a tie, chance decides among the leading films. */
const close = handler<RequiresOwner<void>, State>((_, s, { random }) => {
  const best = leading(s.films, s.votes);
  if (best.length === 0) throw new Error("Nobody has voted yet.");
  s.chosen = best.at(Math.floor(random() * best.length));
});

const reopen = handler<RequiresOwner<void>, State>((_, s) => {
  s.chosen = undefined;
});

/** Only the sender's own `stay` changes. Others keep theirs. */
const setStay = handler<{ minutes: number }, State>(({ minutes }, s) => {
  s.stay = minutes;
});

const setNewMinutes = handler<{ value: string }, State>(({ value }, s) => {
  const minutes = Number(value);
  if (minutes >= 1 && minutes <= 999) s.newMinutes = Math.round(minutes);
});

const suggest = handler<{ title: string }, State>(({ title }, s) => {
  const trimmed = title.trim();
  if (trimmed === "") throw new Error("Which film?");
  s.films.push({
    title: trimmed,
    about: "",
    icon: "🎬",
    minutes: s.newMinutes,
  });
});

const removeFilm = handler<{ film: Film }, State>(({ film }, s) => {
  if (s.votes.some((v) => v.film === film)) {
    throw new Error("Somebody wants to see this one.");
  }
  s.films.remove(film);
});

function stayText(minutes: number): string {
  return minutes === 0 ? "All night" : `${minutes} min`;
}

const column = "display:grid;gap:0.5rem";
const row = "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";
const quiet = "color:var(--cf-theme-color-text-muted);font-size:0.875rem";
const face = "width:2.75rem;height:2.75rem;border-radius:50%;object-fit:cover";

function ticket(mine: boolean): string {
  return `display:flex;align-items:start;gap:1rem;padding:1rem;border-width:2px;border-style:solid;border-radius:0.75rem;background-color:var(--cf-theme-color-surface);border-color:var(--cf-theme-color-${
    mine ? "primary" : "border"
  })`;
}

export default pattern((s: PatternState<State>, { viewer }) => {
  const me = s.people.find((p) => p.principal === viewer);
  const ownName = nameIn(s.profile, viewer);
  const role = myRole();
  const canVote = role === "owner" || role === "writer";
  const open = s.chosen === undefined;

  const best = leading(s.films, s.votes);
  const result = s.chosen !== undefined
    ? s.chosen.title
    : best.length === 0
    ? "What shall we watch?"
    : best.map((film) => film.title).join(" or ");

  const films = s.films.map((film) => {
    const votes = s.votes.filter((v) => v.film === film);
    return {
      film,
      votes: votes.length,
      voters: s.people
        .filter((p) => votes.some((v) => v.by === p.principal))
        .map((p) => nameOf(p)).join(", "),
      mine: votes.some((v) => v.by === viewer),
      tooLong: s.stay > 0 && film.minutes > s.stay,
    };
  });

  const joinHere = join(s);
  const voteFor = vote(s);
  const closeHere = close(s);
  const openAgain = reopen(s);
  const chooseStay = setStay(s);
  const add = suggest(s);
  const remove = removeFilm(s);

  return {
    people: s.people.map((p) => ({ name: nameOf(p) })),
    films: films.map((f) => ({
      film: f.film,
      title: f.film.title,
      minutes: f.film.minutes,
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
        <main style="display:grid;gap:1.25rem;width:100%;max-width:48rem;margin:0 auto;padding:1.5rem 1rem;box-sizing:border-box">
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
              const picture = pictureOf(person);
              return (
                <div style="display:grid;justify-items:center;gap:0.25rem">
                  {picture === undefined
                    ? <cf-avatar name={nameOf(person)} size="lg" />
                    : <img alt="" src={picture} style={face} />}
                  <span>
                    {nameOf(person)} {s.votes.find((v) =>
                      v.by === person.principal
                    )?.film
                      .icon ?? "💭"}
                  </span>
                </div>
              );
            })}
          </div>

          {canVote && me === undefined && ownName !== "" && (
            <cf-button
              color="primary"
              variant="solid"
              size="lg"
              onClick={() => joinHere({})}
            >
              Vote as {ownName}
            </cf-button>
          )}
          {canVote && me === undefined && ownName === "" && (
            <div style={column}>
              <span>You have no profile yet. Who is voting?</span>
              <cf-message-input
                aria-label="Your name"
                placeholder="Your name"
                buttonText="Vote"
                oncf-send={(e) => joinHere({ name: e.message })}
              />
            </div>
          )}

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
                  {stayText(minutes)}
                </cf-button>
              ))}
            </div>
          )}

          <div style="display:grid;gap:1rem;grid-template-columns:repeat(auto-fill,minmax(18rem,1fr))">
            {films.map((f) => (
              <article style={ticket(f.mine)}>
                <span style="font-size:3rem;line-height:1">{f.film.icon}</span>
                <div style="display:grid;gap:0.5rem;flex:1;min-width:0">
                  <div style={row}>
                    <strong style="flex:1;min-width:0">{f.film.title}</strong>
                    {open && me !== undefined && f.votes === 0 && (
                      <cf-button
                        aria-label={`Remove: ${f.film.title}`}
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
                  <span style={quiet}>
                    {f.film.minutes} min{f.tooLong ? ", too long for you" : ""}
                  </span>
                  {f.votes > 0 && <span>Votes: {f.voters}</span>}
                  {open && me !== undefined && (
                    <div>
                      <cf-button
                        aria-label={`Vote: ${f.film.title}`}
                        aria-pressed={f.mine}
                        color="primary"
                        variant={f.mine ? "solid" : "outline"}
                        onClick={() => voteFor({ film: f.film })}
                      >
                        {f.mine ? "Your vote" : "Vote"}
                      </cf-button>
                    </div>
                  )}
                </div>
              </article>
            ))}
          </div>

          {open && me !== undefined && (
            <div style={column}>
              <label style={row}>
                Suggest a film of
                <input
                  type="number"
                  aria-label="Minutes"
                  value={`${s.newMinutes}`}
                  style="width:4.5rem"
                  onChange={setNewMinutes(s)}
                />
                minutes
              </label>
              <cf-message-input
                aria-label="Title"
                placeholder="Title"
                buttonText="Suggest"
                oncf-send={(e) => add({ title: e.message })}
              />
            </div>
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
        </main>
      </cf-theme>
    ),
  };
});
