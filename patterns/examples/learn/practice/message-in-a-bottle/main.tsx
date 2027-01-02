/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Letters that are thrown into the sea in a bottle, each for one person on this
 * page.
 *
 * Practice for level 8. Uses what 21, 24, 27 and 36 show. `bottle.tsx` holds the
 * letter and decides who may read it. This file holds the shore.
 *
 * What is protected: once the cork is in, the server sends the letter to the
 * person on the tag and to nobody else. Its writer, the other people on this page
 * and the owners are refused, here and with `cf read`. An owner who installs
 * another version of this pattern cannot open that letter either.
 *
 * What is not protected:
 * - Everybody here sees who writes to whom, and how often. Who tries to read
 *   whether a cork is in can also tell from the refusal that it is.
 * - The person on the tag could read the letter with a program as soon as the
 *   cork is in, before the bottle is thrown.
 * - An owner can install a version that sends the next letter somewhere else, or
 *   one that makes a letter unreadable for everybody. Whoever writes here has to
 *   trust the owners with what they type.
 * - People choose their own names, so somebody could call themselves Ben.
 * - Whoever runs the server can read what it stores.
 */

import {
  type Confidential,
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import {
  join,
  nameIn,
  nameOf,
  type People,
  type Person,
} from "../../people.ts";
import Bottle, { type Me } from "./bottle.tsx";
import Letter, { type BottleRef } from "./letter.tsx";
import Sea from "./sea.tsx";
import {
  glass,
  heading,
  page,
  quiet,
  row,
  sand,
  stack,
  wrap,
} from "./styles.ts";

/** A bottle and the tag on its neck. */
interface Find {
  from: Person;
  to: Person;
  bottle: BottleRef;

  /** False while its writer still has it in hand. */
  afloat: boolean;
}

interface State extends People {
  finds: Default<Find[], []>;

  /**
   * What a person is writing. It is stored, so that a long letter survives a
   * closed page, and only that person can read it.
   */
  draft: PerUser<Confidential<Default<string, "">, readonly [Me]>>;

  /** The bottle that this tab has open. */
  open: PerSession<Find | undefined>;
}

/** An empty bottle for one person. Whoever has one in hand finishes it first. */
const take = handler<{ to: Person }, State>(({ to }, s, { issuer }) => {
  const from = s.people.find((person) => person.principal === issuer);
  if (from === undefined) throw new Error("Write your name in the sand first.");
  if (s.finds.some((f) => f.from.principal === issuer && !f.afloat)) {
    throw new Error("You have a bottle in your hand already.");
  }
  const bottle: BottleRef = Bottle({ from: issuer, to: to.principal });
  s.finds.push({ from, to, bottle, afloat: false });
});

const write = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.draft = detail.value;
});

const throwIn = handler<{ find: Find }, State>(({ find }, s, { issuer }) => {
  if (find.from.principal !== issuer) throw new Error("Not your bottle.");
  find.afloat = true;
  s.draft = "";
});

/** Nobody can take a letter back once it floats. */
const putBack = handler<{ find: Find }, State>(({ find }, s, { issuer }) => {
  if (find.from.principal !== issuer) throw new Error("Not your bottle.");
  if (find.afloat) throw new Error("The sea has it already.");
  s.finds.remove(find);
});

const look = handler<{ find: Find; open: boolean }, State>(
  ({ find, open }, s) => {
    s.open = open ? find : undefined;
  },
);

export default pattern((s: PatternState<State>, { viewer }) => {
  const me = s.people.find((person) => person.principal === viewer);
  const ownName = nameIn(s.profile, viewer);
  const role = myRole();
  const canWrite = role === "owner" || role === "writer";
  const inHand = s.finds.find((f) => f.from.principal === viewer && !f.afloat);
  // The latest bottles come first.
  const forMe = s.finds.filter((f) => f.afloat && f.to.principal === viewer)
    .toReversed();
  const others = s.finds.filter((f) => f.afloat && f.to.principal !== viewer)
    .toReversed();
  return {
    people: s.people,
    finds: s.finds,
    join: join(s),
    take: take(s),
    throwIn: throwIn(s),
    putBack: putBack(s),
    [TITLE]: "Message in a bottle",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#1c6478", dark: "#8ad0df" } }}>
        <div style={page}>
          <Sea waiting={forMe.length} />

          {/* The beach has a tint of its own. */}
          <cf-theme
            theme={{ accentColor: { light: "#855312", dark: "#e9c68d" } }}
          >
            <div style={sand}>
              {!canWrite && (
                <p style={quiet}>
                  You can walk along the shore, but not throw anything in.
                </p>
              )}
              {canWrite && me === undefined && (
                <section aria-label="Your name" style={stack}>
                  <p style="margin:0">
                    Write your name in the sand. Then the others can send you a
                    bottle, and you can send them one.
                  </p>
                  {ownName !== "" && (
                    <cf-button
                      color="primary"
                      variant="solid"
                      size="lg"
                      onClick={() => join(s)({})}
                    >
                      <span style={wrap}>I am {ownName}</span>
                    </cf-button>
                  )}
                  <cf-message-input
                    aria-label="Your name"
                    placeholder={ownName === ""
                      ? "Your name"
                      : "Or under another name"}
                    buttonText="Write it"
                    oncf-send={(e) =>
                      join(s)({ name: e.message })}
                  />
                </section>
              )}

              {me !== undefined && me.profile === undefined && ownName !== "" &&
                (
                  <cf-button
                    variant="ghost"
                    size="sm"
                    onClick={() => join(s)({})}
                  >
                    <span style={wrap}>
                      Use the name in my profile, {ownName}
                    </span>
                  </cf-button>
                )}
              {inHand !== undefined && (
                <section aria-label="In your hand" style={stack}>
                  <h2 style={heading}>
                    In your hand: a bottle for {nameOf(inHand.to)}
                  </h2>
                  {inHand.bottle.corked
                    ? (
                      <div style={stack}>
                        <p style={quiet}>
                          The cork is in. When you throw the bottle, your own
                          copy goes with it, and then not even you can read the
                          letter again.
                        </p>
                        <div style={row}>
                          <cf-button
                            color="primary"
                            variant="solid"
                            size="lg"
                            onClick={() => throwIn(s)({ find: inHand })}
                          >
                            Throw it into the sea
                          </cf-button>
                          <cf-button
                            variant="ghost"
                            onClick={() =>
                              putBack(s)({ find: inHand })}
                          >
                            Take the letter out again
                          </cf-button>
                        </div>
                      </div>
                    )
                    : (
                      <div style={stack}>
                        <cf-textarea
                          aria-label="Your letter"
                          placeholder="What did you never get around to saying?"
                          rows={8}
                          value={s.draft}
                          oncf-input={write(s)}
                        />
                        <div style={row}>
                          <cf-button
                            color="primary"
                            variant="solid"
                            size="lg"
                            onClick={() =>
                              inHand.bottle.cork({ text: s.draft })}
                          >
                            Push the cork in
                          </cf-button>
                          <cf-button
                            variant="ghost"
                            onClick={() => putBack(s)({ find: inHand })}
                          >
                            Put the bottle back
                          </cf-button>
                        </div>
                      </div>
                    )}
                </section>
              )}

              {forMe.length > 0 && (
                <section aria-label="For you" style={stack}>
                  <h2 style={heading}>Washed up for you</h2>
                  {forMe.map((find) => (
                    <div style={stack}>
                      <div style={row}>
                        <span style="flex:1 1 10rem;min-width:0;overflow-wrap:anywhere">
                          From {nameOf(find.from)}
                        </span>
                        <cf-button
                          aria-label={`${
                            s.open === find ? "Roll up" : "Open"
                          } the letter from ${nameOf(find.from)}`}
                          color="primary"
                          variant={s.open === find ? "outline" : "solid"}
                          onClick={() =>
                            look(s)({ find, open: s.open !== find })}
                        >
                          {s.open === find
                            ? "Roll it up again"
                            : "Pull the cork"}
                        </cf-button>
                      </div>
                      {s.open === find && <Letter bottle={find.bottle} />}
                    </div>
                  ))}
                </section>
              )}

              {inHand === undefined && me !== undefined && (
                <section aria-label="Write to somebody" style={stack}>
                  <h2 style={heading}>Take an empty bottle</h2>
                  {s.people.length === 1 && (
                    <p style={quiet}>
                      You are the only one here. Nobody else has written their
                      name in the sand yet.
                    </p>
                  )}
                  <div style={row}>
                    {s.people.filter((person) =>
                      person.principal !== viewer
                    ).map(
                      (person) => (
                        <cf-button
                          aria-label={`For ${nameOf(person)}`}
                          variant="outline"
                          size="lg"
                          onClick={() => take(s)({ to: person })}
                        >
                          <span style={wrap}>For {nameOf(person)}</span>
                        </cf-button>
                      ),
                    )}
                  </div>
                </section>
              )}

              <section aria-label="Along the shore" style={stack}>
                <h2 style={heading}>Along the shore</h2>
                {others.length === 0 && (
                  <blockquote style="margin:0;padding:0 0 0 1rem;border-left:3px solid var(--cf-theme-color-accent)">
                    <p style="margin:0;font-style:italic">
                      “To whoever finds this: it is the third of August and the
                      water is warm at last. Write to somebody who does not
                      expect it.”
                    </p>
                    <p style={quiet}>A scrap of paper. No bottle, no name.</p>
                  </blockquote>
                )}
                <div style="display:grid;grid-template-columns:repeat(auto-fill,minmax(8.5rem,1fr));gap:1rem">
                  {others.map((find) => (
                    <button
                      type="button"
                      aria-label={`Bottle for ${nameOf(find.to)} from ${
                        nameOf(find.from)
                      }`}
                      aria-pressed={s.open === find}
                      style={glass}
                      onClick={() => look(s)({ find, open: s.open !== find })}
                    >
                      <span style="color:var(--cf-theme-color-primary)">
                        <svg viewBox="0 0 90 60" width="90" height="60">
                          <path
                            d="M6 14 h40 q14 0 20 9 h12 v14 h-12 q-6 9 -20 9 h-40 q-5 0 -5 -5 v-22 q0 -5 5 -5 Z"
                            fill="currentColor"
                            opacity={0.35}
                          />
                          <rect
                            x="12"
                            y="23"
                            width="34"
                            height="14"
                            rx="3"
                            fill="currentColor"
                          />
                          <rect
                            x="76"
                            y="24"
                            width="12"
                            height="12"
                            rx="2"
                            fill="currentColor"
                          />
                        </svg>
                      </span>
                      <span>For {nameOf(find.to)}</span>
                      <span style={quiet}>from {nameOf(find.from)}</span>
                      {s.open === find && <Letter bottle={find.bottle} />}
                    </button>
                  ))}
                </div>
              </section>

              <p style={quiet}>
                Everybody here can see who writes to whom. Once the cork is in,
                only the person on the tag can read the letter. The owners of
                this page can change how it treats the next one.
              </p>
            </div>
          </cf-theme>
        </div>
      </cf-theme>
    ),
  };
});
