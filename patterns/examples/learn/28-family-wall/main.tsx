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
  type Principal,
  TITLE,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

import { Join, join } from "../join.tsx";
import { nameOf, type People, type Person } from "../people.ts";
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

type Kind = "picture" | "countdown" | "poem";

/** A place on the wall. The piece itself stays an instance of its own. */
interface Frame {
  piece: InstanceRef<Piece>;

  /** Who hung it. The name is in `people`, once that person has joined. */
  by: Principal;

  /** Whether somebody has taken it down. It can be hung again. */
  down: boolean;
}

/** `People` adds the people who joined, with their names. */
interface State extends People {
  name: Default<string, "Our family wall">;
  frames: Default<Frame[], []>;

  /** The piece that the viewer chose under "Pieces for sharing" at home. */
  fromHome?: Wish<InstanceRef<Piece>, "home", "shareablePiece">;

  /** The kind that this tab has chosen for the next piece. */
  kind: PerSession<Default<Kind, "picture">>;
}

/**
 * Hangs one piece of each kind, so that there is something to look at. The
 * type of each constant says what the wall goes on knowing about the piece.
 * `hangUp` is inside, because only code in a handler can add a row.
 */
const begin = handler<void, State>((_, s, { issuer, utcDay }) => {
  // The second of two quick presses finds the pieces of the first.
  if (s.frames.length > 0) return;
  const hangUp = (piece: InstanceRef<Piece>) => {
    s.frames.push({ piece, by: issuer, down: false });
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

/** Makes an empty piece of one kind. */
const make = handler<{ kind: Kind; title: string }, State>(
  ({ kind, title }, s, { issuer, utcDay }) => {
    const name = title.trim();
    if (name === "") throw new Error("Give the piece a name.");
    const hangUp = (piece: InstanceRef<Piece>) => {
      s.frames.push({ piece, by: issuer, down: false });
    };
    switch (kind) {
      case "picture": {
        const picture: InstanceRef<Piece> = Picture({ title: name });
        hangUp(picture);
        break;
      }
      case "countdown": {
        const today = new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay });
        const countdown: InstanceRef<Piece> = Countdown({
          title: name,
          date: today.add({ days: 7 }),
        });
        hangUp(countdown);
        break;
      }
      case "poem": {
        const poem: InstanceRef<Piece> = Poem({ title: name, line: [] });
        hangUp(poem);
        break;
      }
    }
  },
);

/**
 * Hangs an instance that exists already, in this space or in another one.
 * `===` compares the instances themselves and not their titles.
 */
const hang = handler<{ piece: InstanceRef<Piece> }, State>(
  ({ piece }, s, { issuer }) => {
    const frame = s.frames.find((frame) => frame.piece === piece);
    if (frame === undefined) {
      s.frames.push({ piece, by: issuer, down: false });
    } else if (frame.down) {
      frame.down = false;
    } else {
      throw new Error("This piece hangs here already.");
    }
  },
);

/**
 * Takes a piece down or hangs it again. Nothing is removed, because the next
 * piece moves into the gap, where a second quick press takes it down too.
 */
const setDown = handler<{ frame: Frame; down: boolean }, State>(
  ({ frame, down }) => {
    frame.down = down;
  },
);

const chooseKind = handler<{ kind: Kind }, State>(({ kind }, s) => {
  s.kind = kind;
});

/** A piece may be removed, or lie in a space that this viewer cannot open. */
function titleOf(piece: InstanceRef<Piece>): string {
  return isUnavailable(piece.title) ? "A piece you cannot open" : piece.title;
}

function hungBy(frame: Frame, people: Person[]): string {
  const person = people.find((p) => p.principal === frame.by);
  return `Hung by ${person === undefined ? "someone" : nameOf(person)}`;
}

const PLAIN =
  "flex:none;padding:0.375rem;border:0;background:transparent;color:var(--cf-theme-color-primary);font-family:inherit;font-size:0.875rem;cursor:pointer";

export default pattern((s: PatternState<State>) => {
  const { fromHome } = s;
  const hanging = s.frames.filter((frame) => !frame.down);
  const kinds: { kind: Kind; label: string }[] = [
    { kind: "picture", label: "🖍️ Picture" },
    { kind: "countdown", label: "📅 Countdown" },
    { kind: "poem", label: "🧲 Poem" },
  ];
  return {
    titles: hanging.map((frame) => titleOf(frame.piece)),
    hungBy: hanging.map((frame) => hungBy(frame, s.people)),
    hang: hang(s),
    make: make(s),
    join: join(s),
    [TITLE]: s.name,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#8a4f1d", dark: "#e0a468" } }}>
        <div style="display:grid;gap:1.5rem;box-sizing:border-box;width:100%;max-width:72rem;margin:0 auto;padding:1.5rem 1rem 3rem">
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
            {hanging.map((frame) => (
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
                    onClick={() => setDown(s)({ frame, down: true })}
                    style={PLAIN}
                  >
                    Take down
                  </button>
                </div>
              </article>
            ))}
          </div>

          {s.frames.filter((frame) =>
            frame.down
          ).map((frame) => (
            <p style="margin:0;text-align:center">
              {titleOf(frame.piece)} is off the wall.{" "}
              <button
                type="button"
                aria-label={`Hang ${titleOf(frame.piece)} up again`}
                onClick={() => setDown(s)({ frame, down: false })}
                style={PLAIN}
              >
                Hang it up again
              </button>
            </p>
          ))}

          <section style="display:grid;justify-items:center;gap:0.75rem;padding-top:1rem;border-top:1px solid var(--cf-theme-color-border)">
            <h2 style="margin:0;font-size:1.125rem">Make something new</h2>
            <div
              role="group"
              aria-label="Kind"
              style="display:flex;flex-wrap:wrap;justify-content:center;gap:0.5rem"
            >
              {kinds.map(({ kind, label }) => (
                <cf-button
                  variant={kind === s.kind ? "solid" : "outline"}
                  aria-pressed={kind === s.kind}
                  onClick={() => chooseKind(s)({ kind })}
                >
                  {label}
                </cf-button>
              ))}
            </div>
            <div style="width:100%;max-width:24rem">
              <cf-message-input
                aria-label="Its name"
                placeholder="Its name, for example Our kite"
                buttonText="Hang it up"
                oncf-send={(e) => make(s)({ kind: s.kind, title: e.message })}
              />
            </div>
            {/* No cf-button: it keeps the first title for a screen reader. */}
            {fromHome !== undefined &&
              !hanging.some((frame) => frame.piece === fromHome) && (
              <button
                type="button"
                onClick={() => hang(s)({ piece: fromHome })}
                style={PLAIN}
              >
                Hang {titleOf(fromHome)} from your home
              </button>
            )}
            <Join
              why="Join to sign what you hang. The others see your name below it."
              people={s.people}
              profile={s.profile}
              join={join(s)}
            />
          </section>
        </div>
      </cf-theme>
    ),
  };
});
