/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A jar of pocket money. A child asks for something and a parent approves it.
 * The owners of the space are the parents. Everybody else can ask.
 *
 * New here: a list that only one button can write, and a button that names what
 * the person agrees to. The server accepts a purchase only with the record of a
 * press, and this record holds the texts that the button showed.
 *
 * What is protected: no purchase exists that a parent has not approved with a
 * press on the button below. An event without the record of this press is
 * refused, also if a parent sends it with `cf call`. An agent that works for a
 * parent can read the page and has no press to show. If a text on the button
 * changes or the wish goes away during the press, nothing is bought. An owner
 * cannot install a version of this pattern in which `purchases` needs no press.
 *
 * What is not protected:
 * - Everybody in this space can read everything here. The press limits who
 *   writes, not who reads.
 * - Putting money in asks for the role `owner` and for no press, so a program
 *   that works for a parent can do it.
 * - An owner can install a version with other words on the button, or one that
 *   keeps its purchases in a new list without the condition.
 * - Somebody without a profile types their own name, and could type another
 *   person's.
 * - The server believes what the parent's browser reports about the button and
 *   the press. It cannot know who sat in front of it.
 */

import {
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  type RequiresOwner,
  TITLE,
  type TrustedActionWrite,
  UI,
} from "@commonfabric/pattern-language";

import { join, nameIn, nameOf, type People } from "../people.ts";
import { Jar } from "./jar.tsx";
import { centsIn, dollars } from "./money.ts";

/** Money that came into the jar. */
interface Deposit {
  what: string;
  cents: number;
}

/** What somebody would like to have. */
interface Ask {
  what: string;
  cents: number;
  by: Principal;
  name: string;
  declined: Default<boolean, false>;
}

/** Something that a parent approved. */
interface Purchase {
  what: string;
  cents: number;
  name: string;
  approvedBy: string;
}

interface State extends People {
  weekly: Default<number, 500>;
  deposits: Default<Deposit[], [
    { what: "Weekly money"; cents: 500 },
    { what: "Birthday money from Grandma"; cents: 1000 },
    { what: "Weekly money"; cents: 500 },
    { what: "Washing the car"; cents: 350 },
  ]>;
  asks: Default<Ask[], []>;

  /**
   * Only `approve` can write here, and only after a press on a button with the
   * action "Approve" and the pattern name "PocketMoney". The names are free to
   * choose, and the button below repeats them. `discloses` on that button lists
   * the values that the record of the press holds, and the button shows each.
   */
  purchases: TrustedActionWrite<
    Default<Purchase[], []>,
    typeof approve,
    "Approve",
    "PocketMoney"
  >;

  what: PerSession<Default<string, "">>;
  price: PerSession<Default<string, "">>;
}

function total(rows: readonly { cents: number }[]): number {
  return rows.reduce((sum, row) => sum + row.cents, 0);
}

const setWhat = handler<{ detail: { value: string } }, State>(
  ({ detail }, s) => {
    s.what = detail.value;
  },
);

const setPrice = handler<{ detail: { value: string } }, State>(
  ({ detail }, s) => {
    s.price = detail.value;
  },
);

const ask = handler<{ what: string; price: string }, State>(
  (e, s, { issuer }) => {
    const me = s.people.find((person) => person.principal === issuer);
    const what = e.what.trim();
    const cents = centsIn(e.price);
    if (me === undefined) throw new Error("Join the page first.");
    if (what === "") throw new Error("Write what you would like.");
    if (cents === 0) throw new Error("Write the price like 4.50.");
    s.asks.push({ what, cents, by: issuer, name: nameOf(me) });
    s.what = "";
    s.price = "";
  },
);

const takeBack = handler<{ ask: Ask }, State>(({ ask }, s, { issuer }) => {
  if (ask.by !== issuer) throw new Error("Only the person who asked can.");
  s.asks.remove(ask);
});

/** `RequiresOwner` refuses the event from anybody who is not a parent. */
const putIn = handler<RequiresOwner<{ what: string; price: string }>, State>(
  (e, s) => {
    const what = e.what.trim();
    const cents = centsIn(e.price);
    if (what === "") throw new Error("Write where the money comes from.");
    if (cents === 0) throw new Error("Write the amount like 4.50.");
    s.deposits.push({ what, cents });
    s.what = "";
    s.price = "";
  },
);

const payWeek = handler<RequiresOwner<void>, State>((_, s) => {
  s.deposits.push({ what: "Weekly money", cents: s.weekly });
});

const decline = handler<RequiresOwner<{ ask: Ask }>, State>(({ ask }) => {
  ask.declined = true;
});

/**
 * The one way to a purchase. The server has checked the role and the press
 * before this runs. The handler still checks what no press can show: that the
 * money is there.
 */
const approve = handler<RequiresOwner<{ ask: Ask }>, State>(
  ({ ask }, s, { issuer }) => {
    const parent = s.people.find((person) => person.principal === issuer);
    if (ask.cents > total(s.deposits) - total(s.purchases)) {
      throw new Error("There is not enough money in the jar.");
    }
    s.purchases.push({
      what: ask.what,
      cents: ask.cents,
      name: ask.name,
      approvedBy: parent === undefined ? "a parent" : nameOf(parent),
    });
    s.asks.remove(ask);
  },
);

const CARD =
  "display:flex;flex-direction:column;gap:0.875rem;min-width:0;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-radius:1rem;background-color:var(--cf-theme-color-surface)";
const LIST =
  "display:flex;flex-direction:column;gap:0.75rem;margin:0;padding:0";
const HEADING = "margin:0;font-size:1.125rem;font-weight:650";
const QUIET =
  "margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";
/**
 * A press counts only if the parent could read all of the button. The text of a
 * button stays on one line, so a long wish needs this.
 */
const WRAP = "white-space:normal;overflow-wrap:anywhere";
const AMOUNT = "white-space:nowrap";
const LINE = "display:flex;justify-content:space-between;gap:1rem";

export default pattern((s: PatternState<State>, { viewer }) => {
  const me = s.people.find((person) => person.principal === viewer);
  const ownName = nameIn(s.profile, viewer);
  const role = myRole();
  const isParent = role === "owner";
  const canWrite = role === "owner" || role === "writer";
  const left = total(s.deposits) - total(s.purchases);
  return {
    left,
    people: s.people,
    asks: s.asks,
    purchases: s.purchases,
    join: join(s),
    ask: ask(s),
    takeBack: takeBack(s),
    putIn: putIn(s),
    payWeek: payWeek(s),
    decline: decline(s),
    approve: approve(s),
    [TITLE]: "Pocket money",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#17694a", dark: "#7fd6ab" } }}>
        <main style="display:flex;flex-direction:column;gap:1.25rem;box-sizing:border-box;width:100%;max-width:56rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <h1 style="margin:0;font-size:1.75rem">Pocket money</h1>

          {!canWrite && (
            <p style={QUIET}>You can look at the jar, but not ask.</p>
          )}
          {canWrite && me === undefined && (
            <section aria-label="Join" style={CARD}>
              <p style="margin:0">
                Join first, so that the others see who asks and who approves.
              </p>
              {ownName === ""
                ? (
                  <cf-message-input
                    aria-label="Your name"
                    placeholder="Your name"
                    buttonText="Join"
                    oncf-send={(e) => join(s)({ name: e.message })}
                  />
                )
                : (
                  <div>
                    <cf-button
                      color="primary"
                      variant="solid"
                      size="lg"
                      onClick={() => join(s)({})}
                    >
                      Join as {ownName}
                    </cf-button>
                  </div>
                )}
            </section>
          )}

          <div style="display:flex;flex-wrap:wrap;align-items:flex-start;gap:1.25rem">
            <section
              aria-label="The jar"
              style="display:flex;flex-direction:column;align-items:center;gap:0.5rem;flex:1 1 14rem"
            >
              <Jar cents={left} />
              <p role="status" style="margin:0;font-size:2rem;font-weight:700">
                {dollars(left)}
              </p>
              <p style={QUIET}>in the jar</p>
              {isParent && (
                <cf-button variant="outline" onClick={payWeek(s)}>
                  Put in this week's {dollars(s.weekly)}
                </cf-button>
              )}
            </section>

            <div style="display:flex;flex-direction:column;gap:1.25rem;flex:2 1 20rem;min-width:0">
              <section
                aria-label="Wishes"
                style={CARD}
              >
                <h2 style={HEADING}>Wishes</h2>
                {s.asks.length === 0 && (
                  <p style={QUIET}>
                    {isParent
                      ? "Nobody has asked for anything."
                      : "Nothing is waiting for an answer."}
                  </p>
                )}
                <ul style={LIST}>
                  {s.asks.map((ask) => {
                    const price = dollars(ask.cents);
                    return (
                      <li style="display:flex;flex-direction:column;gap:0.5rem">
                        <div style={LINE}>
                          <strong style="overflow-wrap:anywhere">
                            {ask.what}
                          </strong>
                          <strong style={AMOUNT}>{price}</strong>
                        </div>
                        <p style={QUIET}>
                          {ask.name} asked. {ask.declined
                            ? "The answer is: not now."
                            : ask.cents > left
                            ? `${dollars(ask.cents - left)} more is needed.`
                            : `${dollars(left - ask.cents)} would be left.`}
                        </p>
                        <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem">
                          {isParent && ask.cents <= left && (
                            <cf-button
                              color="primary"
                              variant="solid"
                              size="lg"
                              data-ui-pattern="PocketMoney"
                              data-ui-event-integrity="PocketMoney"
                              data-ui-action="Approve"
                              discloses={[ask.name, price, ask.what]}
                              onClick={() => approve(s)({ ask })}
                            >
                              <span style={WRAP}>
                                Give {ask.name} {price} for {ask.what}
                              </span>
                            </cf-button>
                          )}
                          {isParent && !ask.declined && (
                            <cf-button
                              variant="ghost"
                              onClick={() => decline(s)({ ask })}
                            >
                              Not now
                            </cf-button>
                          )}
                          {ask.by === viewer && (
                            <cf-button
                              variant="ghost"
                              onClick={() => takeBack(s)({ ask })}
                            >
                              Take back
                            </cf-button>
                          )}
                        </div>
                      </li>
                    );
                  })}
                </ul>
              </section>

              {me !== undefined && (
                <section
                  aria-label={isParent ? "Put money in" : "Ask"}
                  style={CARD}
                >
                  <h2 style={HEADING}>
                    {isParent ? "Put money in" : "Ask for something"}
                  </h2>
                  <cf-input
                    size="lg"
                    aria-label={isParent
                      ? "Where it comes from"
                      : "What you would like"}
                    placeholder={isParent
                      ? "Raking the leaves"
                      : "A comic book"}
                    value={s.what}
                    oncf-input={setWhat(s)}
                  />
                  <cf-input
                    size="lg"
                    aria-label="Amount"
                    placeholder="How much, such as 4.50"
                    value={s.price}
                    oncf-input={setPrice(s)}
                  />
                  <div>
                    {isParent
                      ? (
                        <cf-button
                          size="lg"
                          onClick={() =>
                            putIn(s)({ what: s.what, price: s.price })}
                        >
                          Put it in
                        </cf-button>
                      )
                      : (
                        <cf-button
                          color="primary"
                          variant="solid"
                          size="lg"
                          onClick={() =>
                            ask(s)({ what: s.what, price: s.price })}
                        >
                          Ask
                        </cf-button>
                      )}
                  </div>
                </section>
              )}

              <section aria-label="What happened" style={CARD}>
                <h2 style={HEADING}>Spent</h2>
                {s.purchases.length === 0 && <p style={QUIET}>Nothing yet.</p>}
                <ul style={LIST}>
                  {s.purchases.toReversed().map((purchase) => (
                    <li role="note" aria-label="Purchase" style={LINE}>
                      <span style="overflow-wrap:anywhere">
                        {purchase.what} for {purchase.name}
                        <span style={QUIET}>
                          , approved by {purchase.approvedBy}
                        </span>
                      </span>
                      <span style={AMOUNT}>−{dollars(purchase.cents)}</span>
                    </li>
                  ))}
                </ul>
                <h2 style={`${HEADING};padding-top:0.5rem`}>Came in</h2>
                <ul style={LIST}>
                  {s.deposits.toReversed().map((deposit) => (
                    <li style={LINE}>
                      <span style="overflow-wrap:anywhere">{deposit.what}</span>
                      <span style={AMOUNT}>+{dollars(deposit.cents)}</span>
                    </li>
                  ))}
                </ul>
              </section>
            </div>
          </div>
        </main>
      </cf-theme>
    ),
  };
});
