/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A wall for whatever the family made. It can make three kinds of pieces, and
 * it also hangs pieces that are instances of patterns it has never seen.
 *
 * New here: an interface says what the wall needs from a piece, whichever
 * pattern made it, and a reference in braces shows the piece's own view.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  type PerSession,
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
import { Countdown } from "./countdown.tsx";
import { Picture } from "./picture.tsx";
import { Poem } from "./poem.tsx";

/**
 * All that the wall asks of a piece. An instance of any pattern that exports a
 * title can hang here, also one that is written years after this wall.
 */
interface Piece {
  title: string;
}

/** A place on the wall. The piece itself stays an instance of its own. */
interface Frame {
  piece: InstanceRef<Piece>;

  /** Who hung it, and the profile that gives the name. */
  by: Principal;
  profile?: InstanceRef<ProfileView>;
}

/** `People` gives the viewer's own profile, and names that people typed. */
interface State extends People {
  name: Default<string, "Our family wall">;
  frames: Default<Frame[], []>;

  /** The piece that the viewer chose under "Pieces for sharing" at home. */
  fromHome?: Wish<InstanceRef<Piece>, "home", "shareablePiece">;

  /** The title that this tab types for the next piece. */
  title: PerSession<Default<string, "">>;

  /** What each person took down last. */
  takenDown?: PerUser<InstanceRef<Piece>>;
}

/**
 * Hangs one piece of each kind, so that there is something to look at. The
 * type of each constant says what the wall goes on knowing about the piece.
 * `hangUp` is inside, because only code in a handler can add a row.
 */
const begin = handler<void, State>((_, s, { issuer, utcDay }) => {
  const hangUp = (piece: InstanceRef<Piece>) => {
    s.frames.push({ piece, by: issuer, profile: s.profile });
  };
  const picture: InstanceRef<Piece> = Picture({
    title: "Grandma's garden",
    stamps: [
      { shape: "☀️", x: 0.85, y: 0.18 },
      { shape: "🏠", x: 0.3, y: 0.55 },
      { shape: "🌳", x: 0.62, y: 0.52 },
      { shape: "🐈", x: 0.48, y: 0.82 },
      { shape: "🌷", x: 0.78, y: 0.84 },
    ],
  });
  const today = new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay });
  const countdown: InstanceRef<Piece> = Countdown({
    title: "Train to the sea",
    date: today.add({ days: 24 }),
  });
  const poem: InstanceRef<Piece> = Poem({
    title: "Poem from the fridge",
    line: ["the", "sleepy", "cat", "dreams", "of", "warm", "soup"],
  });
  hangUp(picture);
  hangUp(countdown);
  hangUp(poem);
});

type Kind = "picture" | "countdown" | "poem";

/** Makes an empty piece of one kind, with the typed name or a usual one. */
const make = handler<{ kind: Kind; title: string }, State>(
  ({ kind, title }, s, { issuer, utcDay }) => {
    const name = title.trim();
    const hangUp = (piece: InstanceRef<Piece>) => {
      s.frames.push({ piece, by: issuer, profile: s.profile });
    };
    switch (kind) {
      case "picture": {
        const picture: InstanceRef<Piece> = Picture({
          title: name === "" ? "Picture without a name" : name,
        });
        hangUp(picture);
        break;
      }
      case "countdown": {
        const today = new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay });
        const countdown: InstanceRef<Piece> = Countdown({
          title: name === "" ? "The next big day" : name,
          date: today.add({ days: 7 }),
        });
        hangUp(countdown);
        break;
      }
      case "poem": {
        const poem: InstanceRef<Piece> = Poem({
          title: name === "" ? "Poem" : name,
          line: [],
        });
        hangUp(poem);
        break;
      }
    }
    s.title = "";
  },
);

/**
 * Hangs an instance that exists already, in this space or in another one.
 * `===` compares the instances themselves and not their titles.
 */
const hang = handler<{ piece: InstanceRef<Piece> }, State>(
  ({ piece }, s, { issuer }) => {
    if (s.frames.some((frame) => frame.piece === piece)) {
      throw new Error("This piece hangs here already.");
    }
    s.frames.push({ piece, by: issuer, profile: s.profile });
  },
);

/** Removes the frame. The piece goes on existing, so it can come back. */
const takeDown = handler<{ frame: Frame }, State>(({ frame }, s) => {
  s.takenDown = frame.piece;
  s.frames.remove(frame);
});

const hangAgain = handler<void, State>((_, s, { issuer }) => {
  const { takenDown } = s;
  if (takenDown === undefined) return;
  if (!s.frames.some((frame) => frame.piece === takenDown)) {
    s.frames.push({ piece: takenDown, by: issuer, profile: s.profile });
  }
  s.takenDown = undefined;
});

const nameNext = handler<{ value: string }, State>(({ value }, s) => {
  s.title = value;
});

/** A piece may be removed, or lie in a space that this viewer cannot open. */
function titleOf(piece: InstanceRef<Piece>): string {
  return isUnavailable(piece.title) ? "A piece you cannot open" : piece.title;
}

/** A profile can be private. Then the name is the one that the person typed. */
function hungBy(frame: Frame, people: Person[]): string {
  const signed = people.find((person) => person.principal === frame.by);
  const name = signed === undefined
    ? nameIn(frame.profile, frame.by)
    : nameOf(signed);
  return name === "" ? "Hung by someone" : `Hung by ${name}`;
}

export default pattern((s: PatternState<State>, { viewer }) => {
  const { fromHome, takenDown } = s;
  const kinds: { kind: Kind; label: string }[] = [
    { kind: "picture", label: "🖍️ Picture" },
    { kind: "countdown", label: "📅 Countdown" },
    { kind: "poem", label: "🧲 Poem" },
  ];
  return {
    titles: s.frames.map((frame) => titleOf(frame.piece)),
    hungBy: s.frames.map((frame) => hungBy(frame, s.people)),
    hang: hang(s),
    [TITLE]: s.name,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#8a4f1d", dark: "#e0a468" } }}>
        <main style="display:grid;gap:1.5rem;box-sizing:border-box;width:100%;max-width:72rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <h1 style="margin:0;text-align:center;font-size:1.5rem">{s.name}</h1>

          {s.frames.length === 0 && (
            <section style="display:grid;justify-items:center;gap:1rem;padding:3rem 1rem;text-align:center;border:3px dashed var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius)">
              <p aria-hidden="true" style="margin:0;font-size:3rem">🖼️ 📅 🧲</p>
              <p style="margin:0;max-width:28rem">
                Nothing hangs here yet. Begin with a picture of Grandma's
                garden, the days until the sea, and a poem from the fridge.
              </p>
              <cf-button
                color="primary"
                variant="solid"
                size="lg"
                onClick={begin(s)}
              >
                Hang the first three
              </cf-button>
            </section>
          )}

          <div style="display:grid;grid-template-columns:repeat(auto-fill, minmax(18rem, 1fr));align-items:start;gap:1.75rem">
            {s.frames.map((frame) => (
              <article style="display:grid;gap:0.5rem">
                <div style="contain:paint;padding:1rem;border:10px solid var(--cf-theme-color-primary);border-radius:3px;background-color:var(--cf-theme-color-background);box-shadow:0 6px 14px rgba(0,0,0,0.25)">
                  {frame.piece}
                </div>
                <div style="display:flex;align-items:center;justify-content:space-between;gap:0.5rem">
                  <div style="min-width:0">
                    <a
                      href={frame.piece}
                      style="color:var(--cf-theme-color-text);font-weight:600"
                    >
                      {titleOf(frame.piece)}
                    </a>
                    <p style="margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted)">
                      {hungBy(frame, s.people)}
                    </p>
                  </div>
                  {/* A `cf-button` takes no label that only some people may read. */}
                  <button
                    type="button"
                    aria-label={`Take down ${titleOf(frame.piece)}`}
                    onClick={() => takeDown(s)({ frame })}
                    style="flex:none;padding:0.375rem;border:0;background:transparent;color:var(--cf-theme-color-primary);font-family:inherit;font-size:0.875rem;cursor:pointer"
                  >
                    Take down
                  </button>
                </div>
              </article>
            ))}
          </div>

          {takenDown !== undefined && (
            <p role="status" style="margin:0;text-align:center">
              {titleOf(takenDown)} is off the wall.{" "}
              <cf-button
                size="sm"
                variant="outline"
                onClick={hangAgain(s)}
              >
                Hang it up again
              </cf-button>
            </p>
          )}

          <section style="display:grid;justify-items:center;gap:0.75rem;padding-top:1rem;border-top:1px solid var(--cf-theme-color-border)">
            <h2 style="margin:0;font-size:1.125rem">Make something new</h2>
            <input
              aria-label="Its name"
              placeholder="Its name, for example Our kite"
              value={s.title}
              onInput={(e) =>
                nameNext(s)({ value: e.value })}
              style="box-sizing:border-box;width:100%;max-width:24rem;padding:0.625rem 0.75rem;font-size:1rem;color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-background);border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius)"
            />
            <div style="display:flex;flex-wrap:wrap;justify-content:center;gap:0.5rem">
              {kinds.map(({ kind, label }) => (
                <cf-button
                  variant="outline"
                  onClick={() => make(s)({ kind, title: s.title })}
                >
                  {label}
                </cf-button>
              ))}
            </div>
            {fromHome !== undefined &&
              !s.frames.some((frame) => frame.piece === fromHome) && (
              <cf-button
                variant="ghost"
                onClick={() => hang(s)({ piece: fromHome })}
              >
                Hang {titleOf(fromHome)} from your home
              </cf-button>
            )}
            {!s.people.some((person) => person.principal === viewer) && (
              <div style="width:100%;max-width:28rem">
                <cf-message-input
                  aria-label="Your name on the wall"
                  placeholder="Name, if your profile is private"
                  buttonText="Sign"
                  oncf-send={(e) => join(s)({ name: e.message })}
                />
              </div>
            )}
          </section>
        </main>
      </cf-theme>
    ),
  };
});
