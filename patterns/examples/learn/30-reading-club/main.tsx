/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A reading club. Everybody keeps their own shelf, and the club shows who is
 * how far in the book that the club reads now.
 *
 * New here: the club reads rows of other instances and calls their queries. A
 * shelf can be closed to somebody, so `isUnavailable` is asked first.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  type PerUser,
  type Principal,
  TITLE,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

import {
  join,
  nameIn,
  nameOf,
  type People,
  type Person,
  type ProfileView,
} from "../people.ts";
import { Shelf, type ShelfRef } from "./shelf.tsx";

/** A book that the club reads or could read. */
interface ClubBook {
  title: string;
  author: string;
  pages: number;
  why: string;
}

/** A member with their shelf. The club copies nothing from it. */
interface Member {
  person: Principal;
  profile?: InstanceRef<ProfileView>;
  shelf: ShelfRef;
}

/** `People` gives the viewer's own profile, and names that people typed. */
interface State extends People {
  picks: Default<ClubBook[], [
    {
      title: "The Summer Book";
      author: "Tove Jansson";
      pages: 176;
      why: "A girl, her grandmother and a very small island.";
    },
    {
      title: "Kindred";
      author: "Octavia E. Butler";
      pages: 264;
      why: "A woman of 1976 is pulled back into 1815.";
    },
    {
      title: "Stoner";
      author: "John Williams";
      pages: 288;
      why: "A quiet life that nobody in the club forgets.";
    },
  ]>;

  /** The book of the month. Without a choice it is the first one. */
  chosen?: ClubBook;
  members: Default<Member[], []>;

  /** The shelf of somebody who left. It goes on existing, for a return. */
  left?: PerUser<ShelfRef>;

  /** The shelf that the viewer chose under "Pieces for sharing" at home. */
  fromHome?: Wish<ShelfRef, "home", "shareablePiece">;
}

/** Makes a shelf in the space of the club, with the book of the month on it. */
const startShelf = handler<void, State>((_, s, { issuer }) => {
  if (s.members.some((member) => member.person === issuer)) {
    throw new Error("You have a shelf here already.");
  }
  const book = s.chosen ?? s.picks.at(0);
  if (book === undefined) throw new Error("The club has no book yet.");
  const shelf: ShelfRef = Shelf({
    books: [{ title: book.title, author: book.author, pages: book.pages }],
  });
  s.members.push({ person: issuer, profile: s.profile, shelf });
});

/** Brings a shelf that exists. It can be in a space that others cannot open. */
const bringShelf = handler<{ shelf: ShelfRef }, State>(
  ({ shelf }, s, { issuer }) => {
    const me = s.members.find((member) => member.person === issuer);
    if (me === undefined) {
      s.members.push({ person: issuer, profile: s.profile, shelf });
    } else {
      me.shelf = shelf;
    }
  },
);

const leave = handler<void, State>((_, s, { issuer }) => {
  const me = s.members.find((member) => member.person === issuer);
  if (me === undefined) return;
  s.left = me.shelf;
  s.members.remove(me);
});

const comeBack = handler<void, State>((_, s, { issuer }) => {
  const shelf = s.left;
  if (shelf === undefined) return;
  if (!s.members.some((member) => member.person === issuer)) {
    s.members.push({ person: issuer, profile: s.profile, shelf });
  }
  s.left = undefined;
});

const choose = handler<{ pick: ClubBook }, State>(({ pick }, s) => {
  s.chosen = pick;
});

/** A profile can be private. Then the name is the one that the person typed. */
function memberName(member: Member, people: Person[]): string {
  const signed = people.find((person) => person.principal === member.person);
  const name = signed === undefined
    ? nameIn(member.profile, member.person)
    : nameOf(signed);
  return name === "" ? "Someone" : name;
}

type Place = { owned: boolean; page: number; pages: number };

function place({ owned, page, pages }: Place): string {
  if (!owned) return "Does not have it yet";
  if (page === 0) return "Not begun";
  return page >= pages ? "Finished" : `Page ${page} of ${pages}`;
}

function percent({ page, pages }: Place): number {
  return pages === 0 ? 0 : Math.round(100 * page / pages);
}

/**
 * Shows what one shelf says. The shelf answers with the access of whoever looks
 * at the club. A view can list the rows of another instance only if the pattern
 * has that instance as an input of its own, here `shelf`.
 */
const Progress = pattern(
  (s: PatternState<{ shelf: ShelfRef; title: string }>) => {
    const progress = s.shelf.progress(s.title);
    return {
      [UI]: (
        <div style="display:grid;gap:0.625rem">
          <p style="margin:0">{place(progress)}</p>
          <div
            aria-hidden="true"
            style="height:0.5rem;overflow:hidden;border-radius:0.25rem;background-color:var(--cf-theme-color-border)"
          >
            <div
              style={`width:${
                percent(progress)
              }%;height:100%;background-color:var(--cf-theme-color-primary)`}
            />
          </div>
          {s.shelf.reading.map((book) => (
            <p style="margin:0;font-size:0.875rem">
              📖 {book.title}, {book.author}
            </p>
          ))}
          <a href={s.shelf}>Open the shelf</a>
        </div>
      ),
    };
  },
);

/**
 * One member. Ask `isUnavailable` about the shelf before calling its query: a
 * query that is refused takes everything away from the pattern that calls it.
 */
const MemberCard = pattern(
  (s: PatternState<{ name: string; shelf: ShelfRef; title: string }>) => ({
    [UI]: (
      <article style="display:grid;grid-template-rows:auto 1fr;gap:0.625rem;padding:1rem;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem;background-color:var(--cf-theme-color-surface)">
        <h3 style="margin:0;font-size:1rem">{s.name}</h3>
        {isUnavailable(s.shelf.reading)
          ? (
            <p style="margin:0;color:var(--cf-theme-color-text-muted)">
              This shelf is closed to you.
            </p>
          )
          : (
            <Progress
              shelf={s.shelf}
              title={s.title}
            />
          )}
      </article>
    ),
  }),
);

export default pattern((s: PatternState<State>, { viewer }) => {
  const book = s.chosen ?? s.picks.at(0);
  const title = book?.title ?? "";
  const { fromHome, left } = s;
  const joined = s.members.some((member) => member.person === viewer);
  return {
    title,
    names: s.members.map((member) => memberName(member, s.people)),
    places: s.members.map((member) =>
      isUnavailable(member.shelf.reading)
        ? "Closed"
        : place(member.shelf.progress(title))
    ),
    startShelf: startShelf(s),
    bringShelf: bringShelf(s),
    [TITLE]: "Reading club",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#8a3b3b", dark: "#f0a3a3" } }}>
        <main style="display:grid;gap:2rem;box-sizing:border-box;width:100%;max-width:56rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          {book !== undefined && (
            <section style="display:flex;flex-wrap:wrap;align-items:center;gap:1.5rem">
              <div
                aria-hidden="true"
                style="display:flex;flex-direction:column;justify-content:space-between;box-sizing:border-box;width:9rem;height:13rem;padding:1rem;border-left:0.5rem solid rgba(0,0,0,0.25);border-radius:0.25rem 0.5rem 0.5rem 0.25rem;background-color:#8a3b3b;color:#fff4e6;box-shadow:0 6px 14px rgba(0,0,0,0.25)"
              >
                <span style="font-family:Georgia, serif;font-size:1.25rem;line-height:1.2">
                  {book.title}
                </span>
                <span style="font-size:0.8125rem">{book.author}</span>
              </div>
              <div style="flex:1 1 16rem;display:grid;gap:0.5rem">
                <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                  The club reads
                </p>
                <h1 style="margin:0;font-family:Georgia, serif;font-size:2rem;line-height:1.15">
                  {book.title}
                </h1>
                <p style="margin:0">{book.author}, {book.pages} pages</p>
                <p style="margin:0">{book.why}</p>
              </div>
            </section>
          )}

          <section style="display:grid;gap:0.875rem">
            <h2 style="margin:0;font-size:1.25rem">How far we are</h2>
            {s.members.length === 0 && (
              <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                Nobody has a shelf here yet. Start one, and the club sees your
                page.
              </p>
            )}
            <div style="display:grid;grid-template-columns:repeat(auto-fill, minmax(15rem, 1fr));gap:1rem">
              {s.members.map((member) => (
                <MemberCard
                  name={memberName(member, s.people)}
                  shelf={member.shelf}
                  title={title}
                />
              ))}
            </div>
            <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
              {joined
                ? (
                  <cf-button variant="ghost" onClick={leave(s)}>
                    Leave the club
                  </cf-button>
                )
                : left !== undefined
                ? (
                  <cf-button
                    color="primary"
                    variant="solid"
                    onClick={comeBack(s)}
                  >
                    Come back with your shelf
                  </cf-button>
                )
                : (
                  <cf-button
                    color="primary"
                    variant="solid"
                    onClick={startShelf(s)}
                  >
                    Start a shelf with this book
                  </cf-button>
                )}
              {/* What was chosen at home may be no shelf. Then it has no `reading`. */}
              {fromHome !== undefined && !isUnavailable(fromHome.reading) &&
                !s.members.some((member) =>
                  member.shelf === fromHome
                ) && (
                <cf-button
                  variant="outline"
                  onClick={() => bringShelf(s)({ shelf: fromHome })}
                >
                  Use the shelf I chose at home
                </cf-button>
              )}
            </div>
            {!s.people.some((person) => person.principal === viewer) && (
              <div style="width:100%;max-width:28rem">
                <cf-message-input
                  aria-label="Your name in the club"
                  placeholder="Name, if your profile is private"
                  buttonText="Use it"
                  oncf-send={(e) => join(s)({ name: e.message })}
                />
              </div>
            )}
          </section>

          <section style="display:grid;gap:0.5rem">
            <h2 style="margin:0;font-size:1.25rem">Books we could read</h2>
            {s.picks.map((pick) => (
              <article style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.5rem 1rem;padding:0.75rem 0;border-top:1px solid var(--cf-theme-color-border)">
                <div style="flex:1 1 14rem">
                  <strong>{pick.title}</strong>, {pick.author}
                  <p style="margin:0.125rem 0 0;color:var(--cf-theme-color-text-muted)">
                    {pick.why}
                  </p>
                </div>
                {pick.title === title ? <span>Reading now</span> : (
                  <cf-button
                    size="sm"
                    variant="outline"
                    aria-label={`Read ${pick.title} next`}
                    onClick={() => choose(s)({ pick })}
                  >
                    Read this
                  </cf-button>
                )}
              </article>
            ))}
          </section>
        </main>
      </cf-theme>
    ),
  };
});
