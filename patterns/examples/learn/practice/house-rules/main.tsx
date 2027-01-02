/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The rules of a shared flat. Anybody who lives there proposes one, and it goes
 * up on the wall once everybody has said yes.
 *
 * Practice for level 8. Uses what 21, 22 and 37 show. `rules.ts` decides when a
 * rule counts.
 *
 * "Everybody" is whoever is on the list of people at this moment, and the page
 * works the result out again after each change:
 * - Somebody who moves in is asked too. Until they say yes, no rule counts.
 * - The yes of somebody who moves out is no longer needed.
 * - New words need a new yes from everybody. If the old words come back, so does
 *   each yes that was given to them and not taken back.
 *
 * What is protected: a yes needs the press of that person on a button that showed
 * the words. `cf call` and an agent that works for somebody cannot give it for
 * them. If the words change before the press arrives, nothing is stored.
 *
 * What is not protected:
 * - Who is asked. People put themselves on the list, under any name that they
 *   type, and somebody who can open the page and has not moved in is not asked. An
 *   owner can take a person off the list, and then a rule can count without them.
 * - A program that works for somebody can take their yes back. With `cf undo` it
 *   can also bring back a yes that they gave and took back, and an owner can too.
 * - An owner can install a version that counts in another way, or one in which
 *   their own press says yes for everybody.
 * - Everybody can read whose yes is missing.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../../join.tsx";
import { nameOf } from "../../people.ts";
import {
  counts,
  earlierWords,
  hasMovedOut,
  inFavor,
  missing,
  moveOut,
  propose,
  reword,
  sayYes,
  setAside,
  startChange,
  type State,
  takeBack,
} from "./rules.ts";
import {
  agreed,
  agreedText,
  board,
  frame,
  heading,
  hook,
  page,
  quiet,
  row,
  said,
  slip,
  slipText,
  stack,
  table,
  tape,
  wrap,
} from "./styles.ts";
import { Waiting } from "./waiting.tsx";

export default pattern((s: PatternState<State>, { viewer }) => {
  const me = s.people.find((person) => person.principal === viewer);
  const role = myRole();
  const isOwner = role === "owner";
  const canWrite = role === "owner" || role === "writer";

  const onTheWall = s.rules.filter((rule) => counts(s.people, s.yeses, rule));
  const onTheTable = s.rules.filter((rule) =>
    rule.aside !== true && !counts(s.people, s.yeses, rule)
  );
  const aside = s.rules.filter((rule) => rule.aside === true);
  // Each person has at most one yes to a rule.
  const open = s.rules.filter((rule) => rule.aside !== true).length;
  const given = s.yeses.filter((yes) =>
    me !== undefined && yes.person === me && !yes.takenBack &&
    yes.rule.aside !== true && yes.words === yes.rule.text
  ).length;
  const forMe = open - given;

  return {
    people: s.people,
    rules: s.rules.map((rule) => ({
      rule,
      text: rule.text,
      counts: counts(s.people, s.yeses, rule),
      missing: rule.aside === true
        ? ""
        : missing(s.people, inFavor(s.people, s.yeses, rule)),
    })),
    join: join(s),
    propose: propose(s),
    sayYes: sayYes(s),
    takeBack: takeBack(s),
    reword: reword(s),
    setAside: setAside(s),
    moveOut: moveOut(s),
    hasMovedOut: hasMovedOut(s),
    [TITLE]: "House rules",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#4a3d8f", dark: "#b9aef5" } }}>
        <div style={page}>
          <section aria-label="On the wall" style={frame}>
            <h1 style="margin:0;font-size:1rem;font-weight:600;letter-spacing:0.3em;text-transform:uppercase">
              House rules
            </h1>
            {onTheWall.length === 0 && (
              <p style={quiet}>
                Nothing counts yet. A rule goes up here once everybody who lives
                here has said yes to it.
              </p>
            )}
            {onTheWall.map((rule) => (
              <div style={agreed}>
                <p role="note" aria-label="Rule" style={agreedText}>
                  {rule.text}
                </p>
                {/* Closed, so that a double click takes back only one yes. */}
                {me !== undefined && (
                  <details>
                    <summary style={quiet}>Not any more?</summary>
                    <cf-button
                      size="sm"
                      variant="outline"
                      aria-label={`Take back my yes: ${rule.text}`}
                      onClick={() =>
                        takeBack(s)({ rule })}
                    >
                      Take back my yes
                    </cf-button>
                  </details>
                )}
              </div>
            ))}
          </section>

          {!canWrite && (
            <p style={quiet}>You can read the rules, but not vote on them.</p>
          )}
          <Join
            why="Do you live here? Hang up your key. From then on no rule counts without your yes."
            people={s.people}
            profile={s.profile}
            join={join(s)}
          />

          <section aria-label="On the table" style={stack}>
            <h2 style={heading}>On the kitchen table</h2>
            {me !== undefined && (
              <p role="status" style={quiet}>
                {forMe === 0
                  ? "Nothing waits for you."
                  : forMe === 1
                  ? "One proposal waits for your yes."
                  : `${forMe} proposals wait for your yes.`}
              </p>
            )}
            <div style={table}>
              {onTheTable.map((rule) => {
                const yes = inFavor(s.people, s.yeses, rule);
                const mine = me !== undefined && yes.includes(me);
                const before = me === undefined
                  ? ""
                  : earlierWords(s.yeses, rule, me);
                return (
                  <article aria-label="Proposal" style={slip}>
                    <div aria-hidden="true" style={tape} />
                    <p style={slipText}>{rule.text}</p>
                    {s.people.length > 0 && (
                      <Waiting people={s.people} yeses={s.yeses} rule={rule} />
                    )}
                    {rule.wordedBy !== undefined && (
                      <p style={quiet}>Words by {rule.wordedBy}</p>
                    )}
                    {
                      /* The button stays in its place after the yes. Otherwise
                        "Take it back" would come under the pointer, and a double
                        click would press both. Without the aria-label, a
                        screen reader says new words of a rule twice. */
                    }
                    {me !== undefined && (
                      <div>
                        <cf-button
                          color="primary"
                          variant="solid"
                          size="lg"
                          disabled={mine}
                          aria-label={`Yes to “${rule.text}”`}
                          data-ui-pattern="HouseRules"
                          data-ui-event-integrity="HouseRules"
                          data-ui-action="SayYes"
                          discloses={[rule.text]}
                          onClick={() => sayYes(s)({ rule })}
                        >
                          <span style={wrap}>Yes to “{rule.text}”</span>
                        </cf-button>
                      </div>
                    )}
                    {(mine || before !== "") && (
                      <div style={row}>
                        <span style={said}>
                          {mine
                            ? "You said yes."
                            : `You said yes to other words: “${before}”`}
                        </span>
                        <cf-button
                          size="sm"
                          variant="ghost"
                          aria-label={`Take back my yes: ${rule.text}`}
                          onClick={() => takeBack(s)({ rule })}
                        >
                          Take it back
                        </cf-button>
                      </div>
                    )}
                    {me !== undefined && (
                      <div>
                        <cf-button
                          size="sm"
                          variant="ghost"
                          aria-label={`Change or set aside: ${rule.text}`}
                          disabled={s.changing === rule}
                          onClick={() => startChange(s)({ rule })}
                        >
                          Change it or set it aside
                        </cf-button>
                      </div>
                    )}
                    {me !== undefined && s.changing === rule && (
                      <div style={stack}>
                        <p style={quiet}>
                          New words ask everybody again, also those who have
                          said yes.
                        </p>
                        {rule.text !== s.wordsThen && (
                          <p role="status" style={quiet}>
                            Somebody has changed the words since you began. They
                            are above.
                          </p>
                        )}
                        {
                          /* The words from when the person began. With
                              `rule.text`, new words of somebody else would
                              replace what is not sent yet. */
                        }
                        <cf-message-input
                          aria-label={`New words for: ${rule.text}`}
                          value={s.wordsThen}
                          buttonText="Change"
                          oncf-send={(e) =>
                            reword(s)({
                              rule,
                              was: rule.text,
                              message: e.message,
                            })}
                        />
                        <div>
                          <cf-button
                            size="sm"
                            variant="outline"
                            aria-label={`Set aside: ${rule.text}`}
                            onClick={() =>
                              setAside(s)({ rule, aside: true })}
                          >
                            Set it aside
                          </cf-button>
                          <cf-button
                            size="sm"
                            variant="ghost"
                            onClick={() =>
                              startChange(s)({})}
                          >
                            Leave it as it is
                          </cf-button>
                        </div>
                      </div>
                    )}
                  </article>
                );
              })}
            </div>
            {me !== undefined && (
              <cf-message-input
                aria-label="Another rule"
                placeholder="What should we agree on?"
                buttonText="Propose"
                oncf-send={propose(s)}
              />
            )}
            {aside.length > 0 && (
              <details>
                <summary style={quiet}>Set aside ({aside.length})</summary>
                {aside.map((rule) => (
                  <div style={row}>
                    <span style={said}>
                      {rule.text}
                    </span>
                    {me !== undefined && (
                      <cf-button
                        size="sm"
                        variant="ghost"
                        aria-label={`Bring back: ${rule.text}`}
                        onClick={() => setAside(s)({ rule, aside: false })}
                      >
                        Bring it back
                      </cf-button>
                    )}
                  </div>
                ))}
              </details>
            )}
          </section>

          <section aria-label="Who lives here" style={stack}>
            <h2 style={heading}>Who lives here</h2>
            {s.people.length === 0 && (
              <p style={quiet}>No key hangs here yet.</p>
            )}
            <div style={board}>
              {s.people.map((person) => {
                // Computed before `nameOf()` reads the profile. A component takes
                // no value that depends on a private one.
                const gone = `${person.name} has moved out`;
                const canSayGone = isOwner && person.principal !== viewer;
                return (
                  <div style={hook}>
                    <svg viewBox="0 0 40 84" width="40" height="84">
                      <path
                        d="M20 0 V12"
                        stroke="currentColor"
                        stroke-width="3"
                      />
                      <circle
                        cx="20"
                        cy="24"
                        r="10"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="5"
                      />
                      <path
                        d="M20 35 V76 M20 62 H30 M20 72 H33"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="5"
                      />
                    </svg>
                    <span>{nameOf(person)}</span>
                    {canSayGone && (
                      <details>
                        <summary style={quiet}>Gone?</summary>
                        <cf-button
                          size="sm"
                          variant="outline"
                          aria-label={gone}
                          onClick={() => hasMovedOut(s)({ person })}
                        >
                          Has moved out
                        </cf-button>
                      </details>
                    )}
                  </div>
                );
              })}
            </div>
            {me !== undefined && (
              <details>
                <summary style={quiet}>You are moving out</summary>
                <div style={stack}>
                  <p style={quiet}>
                    The others no longer need your yes. If you come back, you
                    are asked about every rule again.
                  </p>
                  <div>
                    <cf-button variant="outline" onClick={moveOut(s)}>
                      Take my key with me
                    </cf-button>
                  </div>
                </div>
              </details>
            )}
          </section>
        </div>
      </cf-theme>
    ),
  };
});
