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
 * - New words need a new yes from everybody.
 *
 * What is protected: a yes needs the press of that person on a button that showed
 * the words. `cf call` and an agent that works for somebody cannot say yes for
 * them. If the words change before the press arrives, nothing is stored.
 *
 * What is not protected:
 * - Who is asked. People put themselves on the list, and somebody who can open
 *   the page and has not moved in is not asked. An owner can take a person off
 *   the list, and then a rule can count without them.
 * - A program that works for somebody can take their yes back.
 * - An owner can install a version that counts in another way, or one that brings
 *   back a yes that was taken back.
 * - Everybody can read whose yes is missing.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { join, nameIn, nameOf } from "../../people.ts";
import {
  counts,
  earlierWords,
  hasMovedOut,
  missing,
  moveOut,
  propose,
  reword,
  saysYes,
  sayYes,
  setAside,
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
  slip,
  slipText,
  stack,
  table,
  tape,
  wrap,
} from "./styles.ts";

export default pattern((s: PatternState<State>, { viewer }) => {
  const me = s.people.find((person) => person.principal === viewer);
  const ownName = nameIn(s.profile, viewer);
  const role = myRole();
  const isOwner = role === "owner";
  const canWrite = role === "owner" || role === "writer";

  const onTheWall = s.rules.filter((rule) => counts(s.people, s.yeses, rule));
  const onTheTable = s.rules.filter((rule) =>
    rule.aside !== true && !counts(s.people, s.yeses, rule)
  );
  const aside = s.rules.filter((rule) => rule.aside === true);
  const forMe = me === undefined
    ? 0
    : onTheTable.filter((rule) => !saysYes(s.yeses, rule, me)).length;

  return {
    people: s.people,
    rules: s.rules.map((rule) => ({
      rule,
      text: rule.text,
      counts: counts(s.people, s.yeses, rule),
      missing: missing(s.people, s.yeses, rule),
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
                {me !== undefined && (
                  <cf-button
                    size="sm"
                    variant="ghost"
                    aria-label={`Take back my yes: ${rule.text}`}
                    onClick={() => takeBack(s)({ rule })}
                  >
                    Take back my yes
                  </cf-button>
                )}
              </div>
            ))}
          </section>

          {!canWrite && (
            <p style={quiet}>You can read the rules, but not vote on them.</p>
          )}
          {canWrite && me === undefined && (
            <section aria-label="Move in" style={stack}>
              <p style="margin:0">
                Do you live here? Hang up your key. From then on no rule counts
                without your yes.
              </p>
              {ownName !== "" && (
                <div>
                  <cf-button
                    color="primary"
                    variant="solid"
                    size="lg"
                    onClick={() => join(s)({})}
                  >
                    <span style={wrap}>Move in as {ownName}</span>
                  </cf-button>
                </div>
              )}
              <cf-message-input
                aria-label="Your name"
                placeholder={ownName === ""
                  ? "Your name"
                  : "Or under another name"}
                buttonText="Move in"
                oncf-send={(e) =>
                  join(s)({ name: e.message })}
              />
            </section>
          )}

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
                const mine = me !== undefined && saysYes(s.yeses, rule, me);
                const before = me === undefined
                  ? ""
                  : earlierWords(s.yeses, rule, me);
                return (
                  <article aria-label="Proposal" style={slip}>
                    <div aria-hidden="true" style={tape} />
                    <p style={slipText}>{rule.text}</p>
                    {s.people.length > 0 && (
                      <p style={quiet}>
                        Waiting for {missing(s.people, s.yeses, rule)}
                        {rule.wordedBy === undefined
                          ? ""
                          : `. Words by ${rule.wordedBy}`}
                      </p>
                    )}
                    {before !== "" && (
                      <p style={quiet}>
                        You said yes to other words: “{before}”
                      </p>
                    )}
                    {me !== undefined && !mine && (
                      <div>
                        <cf-button
                          color="primary"
                          variant="solid"
                          size="lg"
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
                    {mine && (
                      <div style={row}>
                        <span>You said yes.</span>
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
                      <details>
                        <summary style={quiet}>
                          Change it or set it aside
                        </summary>
                        <div style={stack}>
                          <p style={quiet}>
                            New words ask everybody again, also those who have
                            said yes.
                          </p>
                          <cf-message-input
                            aria-label={`New words for: ${rule.text}`}
                            value={rule.text}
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
                              onClick={() => setAside(s)({ rule, aside: true })}
                            >
                              Set it aside
                            </cf-button>
                          </div>
                        </div>
                      </details>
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
                    <span style="flex:1 1 12rem;min-width:0;overflow-wrap:anywhere">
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
              {s.people.map((person) => (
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
                  {isOwner && person.principal !== viewer && (
                    <details>
                      <summary style={quiet}>Gone?</summary>
                      <cf-button
                        size="sm"
                        variant="outline"
                        aria-label={`${nameOf(person)} has moved out`}
                        onClick={() => hasMovedOut(s)({ person })}
                      >
                        Has moved out
                      </cf-button>
                    </details>
                  )}
                </div>
              ))}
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
            {me !== undefined && me.profile === undefined && ownName !== "" && (
              <cf-button variant="ghost" size="sm" onClick={() => join(s)({})}>
                <span style={wrap}>Use the name in my profile, {ownName}</span>
              </cf-button>
            )}
          </section>
        </div>
      </cf-theme>
    ),
  };
});
