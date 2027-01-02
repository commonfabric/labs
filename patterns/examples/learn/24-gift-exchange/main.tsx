/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Everybody draws one name for a gift and sees only the name that they drew.
 *
 * New here: `Confidential`, and checking what another person receives.
 *
 * A page that only hides a name does not keep it secret, because anybody can
 * read the same data with `cf read` or with a page of their own. Here the name
 * carries a label that says who may read it, and the server checks that for
 * every person. Draw the names, list the envelopes as the owner, and then read
 * one of them as each person in turn:
 *
 *     cf instances <space>
 *     cf read <address of an envelope>/receiver
 *
 * Its giver gets the principal of somebody, in hexadecimal digits. Every other
 * person, the owner of the space included, gets "not-found".
 *
 * What this does not protect:
 *
 * - The owner can cheat on purpose, so use a space whose owner you trust with
 *   the hat. Before the draw, an owner can install a version of this pattern
 *   that writes the names down for them, and the page shows nothing of it.
 *   After the draw, an owner can make themself the giver of an envelope, with
 *   `cf bind` or with a new version, and read it. The page shows a broken seal
 *   only until the owner puts the giver back.
 * - Whoever runs the server can read its files.
 * - Everybody who can open the page sees who takes part and what they wish for.
 * - The names go around in one circle, so the person whose name you drew did
 *   not draw yours. Three people can each work out the whole draw from that.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  type RequiresOwner,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { join, nameIn, nameOf, type People, pictureOf } from "../people.ts";
import Envelope from "./envelope.tsx";

type EnvelopeRef = InstanceRef<{ giver: Principal; receiver: Principal }>;

interface Match {
  giver: Principal;
  envelope: EnvelopeRef;
}

interface GiftWish {
  by: Principal;
  text: string;
}

interface State extends People {
  matches: Default<Match[], []>;
  wishes: Default<GiftWish[], []>;

  /** Each tab starts with a closed envelope, in case somebody looks on. */
  opened: PerSession<Default<boolean, false>>;

  /** Whether the page asks the owner if the draw should really go. */
  asking: PerSession<Default<boolean, false>>;
}

/**
 * Puts all names in a hat and fills an envelope for each person.
 *
 * Only an owner may draw. Whoever creates an instance may also change its
 * inputs, so otherwise one more person could take an envelope.
 */
const draw = handler<RequiresOwner<void>, State>((_, s, { random }) => {
  if (s.people.length < 3) throw new Error("This needs three people.");
  if (s.matches.length > 0) throw new Error("The names are already drawn.");

  const slips: { principal: Principal; place: number }[] = [];
  for (const person of s.people) {
    slips.push({ principal: person.principal, place: random() });
  }
  const hat = slips.toSorted((a, b) => a.place - b.place);

  // Everybody can read the order of the rows in `matches`. In the order of the
  // hat, the next row would give the name away. This is the order of joining.
  for (const person of s.people) {
    const at = hat.findIndex((slip) => slip.principal === person.principal);
    const next = hat.at(at + 1) ?? hat.at(0);
    if (next === undefined) break;
    const envelope: EnvelopeRef = Envelope({
      giver: person.principal,
      receiver: next.principal,
    });
    s.matches.push({ giver: person.principal, envelope });
  }
});

/**
 * Somebody may have bought a gift already, and nobody can bring a draw back.
 * Only an owner may do this, and the page asks first.
 */
const startOver = handler<RequiresOwner<void>, State>((_, s) => {
  for (const match of [...s.matches]) s.matches.remove(match);
  s.asking = false;
});

/**
 * `ask` and `keep` are two handlers without an event. One handler that takes
 * `{ asking: true }` from the page would be refused here: what the page computes
 * beside a confidential value counts as confidential too, and for now a
 * `PerSession` field does not take it.
 */
const ask = handler<void, State>((_, s) => {
  s.asking = true;
});

const keep = handler<void, State>((_, s) => {
  s.asking = false;
});

const wish = handler<{ text: string }, State>(({ text }, s, { issuer }) => {
  if (!s.people.some((p) => p.principal === issuer)) {
    throw new Error("Take part first.");
  }
  if (text.length > 200) throw new Error("Write a shorter wish.");
  const mine = s.wishes.find((w) => w.by === issuer);
  if (mine === undefined) s.wishes.push({ by: issuer, text: text.trim() });
  else mine.text = text.trim();
});

const turn = handler<void, State>((_, s) => {
  s.opened = !s.opened;
});

const column = "display:grid;gap:0.75rem";
const heading = "margin:0;font-size:1.125rem";
const quiet = "color:var(--cf-theme-color-text-muted)";
const face =
  "width:2.5rem;height:2.5rem;border-radius:999px;object-fit:cover;flex:none";

export default pattern((s: PatternState<State>, { viewer }) => {
  const role = myRole();
  const canWrite = role === "owner" || role === "writer";
  const me = s.people.find((p) => p.principal === viewer);
  const ownName = nameIn(s.profile, viewer);
  const ownWish = s.wishes.find((w) => w.by === viewer)?.text ?? "";
  const drawn = s.matches.length > 0;

  // The label goes along with the value: what is computed from `receiver` has
  // the same single reader. Without `isUnavailable()`, the server would withhold
  // the whole page from somebody whose envelope an owner has taken.
  const mine = s.matches.find((m) => m.giver === viewer);
  const taken = mine !== undefined && isUnavailable(mine.envelope.receiver);
  const receiver = mine === undefined || isUnavailable(mine.envelope.receiver)
    ? undefined
    : mine.envelope.receiver;
  const drew = s.people.find((p) => p.principal === receiver);
  const theirWish = s.wishes.find((w) => w.by === drew?.principal)?.text ?? "";
  const open = drew !== undefined && s.opened;

  const joinHere = join(s);
  const wishHere = wish(s);
  return {
    [TITLE]: "Gift exchange",
    people: s.people,
    matches: s.matches,
    wishes: s.wishes,
    join: joinHere,
    wish: wishHere,
    draw: draw(s),
    startOver: startOver(s),
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#a3203a", dark: "#f59aa9" } }}>
        <div style="display:grid;gap:2rem;width:100%;max-width:34rem;margin:0 auto;padding:1.5rem 1rem 3rem;box-sizing:border-box">
          <header style="display:grid;gap:0.5rem">
            <h1 style="margin:0;font-size:1.75rem">Gift exchange</h1>
            <p style={`margin:0;${quiet}`}>
              One name each, one gift each, about $20. We unwrap them together
              on the longest night of the year.
            </p>
          </header>

          <section style={column} aria-label="Your envelope">
            <div style="position:relative;color:var(--cf-theme-color-primary)">
              <svg
                viewBox={open ? "0 0 320 210" : "0 56 320 154"}
                width="100%"
                aria-hidden="true"
              >
                {open && (
                  <path
                    d="M12 92 L160 4 L308 92 Z"
                    fill="currentColor"
                    opacity={0.28}
                  />
                )}
                <rect
                  x="12"
                  y="62"
                  width="296"
                  height="142"
                  rx="8"
                  fill="currentColor"
                  opacity={open ? 0.14 : 0.18}
                />
                {!open && (
                  <path
                    d="M14 66 L160 150 L306 66"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="2"
                    opacity={0.7}
                  />
                )}
                {!open && (
                  <circle cx="160" cy="146" r="21" fill="currentColor" />
                )}
              </svg>
              {drew !== undefined && s.opened && (
                <div style="position:absolute;left:12%;right:12%;top:26%;bottom:12%;display:flex;flex-direction:column;justify-content:center;align-items:center;gap:0.25rem;padding:0.75rem;box-sizing:border-box;text-align:center;overflow:auto;border-radius:0.5rem;background-color:var(--cf-theme-color-surface);color:var(--cf-theme-color-text)">
                  <span style={quiet}>You have a gift for</span>
                  <strong
                    role="status"
                    aria-label="Your match"
                    style="font-size:2rem;line-height:1.2;max-width:100%;overflow-wrap:anywhere"
                  >
                    {nameOf(drew)}
                  </strong>
                </div>
              )}
            </div>
            {open && theirWish !== "" && (
              <p style="margin:0;text-align:center;overflow-wrap:anywhere">
                {theirWish}
              </p>
            )}
            {taken && (
              <p role="alert" style="margin:0">
                An owner of this space has taken your envelope. Ask for a new
                draw.
              </p>
            )}
            {drew !== undefined && !s.opened && (
              <cf-button
                size="lg"
                color="primary"
                variant="solid"
                onClick={turn(s)}
              >
                Open your envelope
              </cf-button>
            )}
            {open && (
              <cf-button
                size="lg"
                color="primary"
                variant="outline"
                onClick={turn(s)}
              >
                Close it again
              </cf-button>
            )}
            {drawn && mine === undefined && (
              <p style={`margin:0;${quiet}`}>
                The names are drawn, and you are not in the hat this time.
              </p>
            )}
          </section>

          {!drawn && me === undefined && !canWrite && (
            <p style={`margin:0;${quiet}`}>
              You can look, but not take part. Ask the owner to let you in.
            </p>
          )}
          {!drawn && me === undefined && canWrite && (
            <div style={column}>
              {ownName !== "" && (
                <cf-button
                  size="lg"
                  color="primary"
                  variant="solid"
                  onClick={() => joinHere({})}
                >
                  Put my name in the hat: {ownName}
                </cf-button>
              )}
              <cf-message-input
                aria-label="Your name"
                placeholder={ownName === ""
                  ? "Your name for the hat"
                  : "Or under another name"}
                buttonText="Take part"
                oncf-send={(e) => joinHere({ name: e.message })}
              />
            </div>
          )}

          {role === "owner" && !drawn && s.people.length > 0 && (
            <section style={column}>
              {s.people.length < 3
                ? (
                  <p style={`margin:0;${quiet}`}>
                    You can draw the names once three people are in the hat.
                  </p>
                )
                : (
                  <cf-button
                    size="lg"
                    color="primary"
                    variant="solid"
                    onClick={draw(s)}
                  >
                    Draw the names
                  </cf-button>
                )}
              {s.people.length === 3 && (
                <p style={`margin:0;${quiet}`}>
                  With three people, everybody can work out the rest from their
                  own name. Four are better.
                </p>
              )}
            </section>
          )}
          {s.people.length > 0 && (
            <section style={column}>
              <h2 style={heading}>In the hat</h2>
              {s.people.map((person) => {
                const text = s.wishes.find((w) => w.by === person.principal)
                  ?.text ?? "";
                const match = s.matches.find((m) =>
                  m.giver === person.principal
                );
                const picture = pictureOf(person);
                return (
                  <div
                    role="group"
                    aria-label={nameOf(person)}
                    style="display:flex;align-items:center;gap:0.75rem"
                  >
                    {picture === undefined
                      ? <cf-avatar name={nameOf(person)} />
                      : <img alt="" src={picture} style={face} />}
                    <div style="display:grid;flex:1;min-width:0">
                      <strong>{nameOf(person)}</strong>
                      <span style={`overflow-wrap:anywhere;${quiet}`}>
                        {text === "" ? "Happy with a surprise" : text}
                      </span>
                    </div>
                    {match !== undefined && (
                      <span
                        role="note"
                        aria-label={`Envelope of ${nameOf(person)}`}
                        style={`flex:none;${quiet}`}
                      >
                        {
                          /* The page asks for every name. `isUnavailable()` says
                              that the server did not send this one. */
                        }
                        {match.envelope.giver !== match.giver
                          ? "⚠️ Seal broken"
                          : match.giver === viewer
                          ? "💌 Yours"
                          : isUnavailable(match.envelope.receiver)
                          ? "✉️ Sealed"
                          : "⚠️ Not sealed"}
                      </span>
                    )}
                  </div>
                );
              })}
            </section>
          )}

          {me !== undefined && (
            <section style={column}>
              <h2 style={heading}>
                {ownWish === "" ? "What would you like?" : "Change your wish"}
              </h2>
              <cf-message-input
                aria-label="Your wish"
                placeholder="Warm socks, a book you loved"
                buttonText="Save"
                oncf-send={(e) => wishHere({ text: e.message })}
              />
            </section>
          )}

          {role === "owner" && drawn && (
            <div>
              {s.asking
                ? (
                  <div style={column}>
                    <p style="margin:0">
                      Somebody may have bought a gift already, and nobody can
                      bring this draw back.
                    </p>
                    <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                      <cf-button onClick={startOver(s)}>
                        Yes, take all envelopes back
                      </cf-button>
                      <cf-button
                        variant="ghost"
                        onClick={keep(s)}
                      >
                        Keep this draw
                      </cf-button>
                    </div>
                  </div>
                )
                : (
                  <cf-button
                    variant="ghost"
                    onClick={ask(s)}
                  >
                    Put all names back in the hat
                  </cf-button>
                )}
            </div>
          )}
        </div>
      </cf-theme>
    ),
  };
});
