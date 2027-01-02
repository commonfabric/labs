/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Friends come back from a weekend, say who paid for what, and see the few
 * payments that settle it.
 *
 * New here: rows that refer to people and to other rows, an algorithm in a
 * module of its own (`settle.ts`), and a page that shows the result of a press
 * before the server has answered.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../join.tsx";
import { nameOf, type Person } from "../people.ts";
import {
  add,
  claim,
  clearForm,
  editAmount,
  editTitle,
  putBack,
  record,
  removeExpense,
  SHOWN,
  type State,
  takeBack,
  takePart,
  turn,
  unclaim,
} from "./actions.ts";
import { dollars } from "./money.ts";
import { balances, type Expense, owed, settle } from "./settle.ts";

/** What a balance means for the person who has it. */
function standing(cents: number): string {
  if (cents > 0) return `You get ${dollars(cents)}`;
  if (cents < 0) return `You owe ${dollars(-cents)}`;
  return "You are settled";
}

function signed(cents: number): string {
  return cents < 0 ? `-${dollars(-cents)}` : dollars(cents);
}

/** "Ben paid, split by 3" for an expense. */
function splitText(payer: string, count: number, everybody: number): string {
  if (payer === "") return "Who paid this?";
  if (count === 0) return `${payer} paid, and nobody shares it`;
  return count === everybody
    ? `${payer} paid for everybody`
    : `${payer} paid, split by ${count}`;
}

/** A bar that grows to the right for money to get and to the left for debts. */
function barStyle(cents: number, most: number): string {
  const width = most === 0 ? 0 : Math.abs(cents) / most * 50;
  const left = cents < 0 ? 50 - width : 50;
  const color = cents < 0 ? "warning" : "primary";
  return `position:absolute;top:0;bottom:0;left:${left}%;width:${width}%;` +
    `border-radius:0.25rem;background-color:var(--cf-theme-color-${color})`;
}

const column = "display:grid;gap:0.75rem";
const line = "display:flex;align-items:center;gap:0.75rem";
const debt = "display:flex;align-items:center;gap:0.75rem;padding-top:0.75rem";
const grow = "flex:1;min-width:0;overflow-wrap:anywhere";
const quiet = "color:var(--cf-theme-color-text-muted);font-size:0.875rem";
const heading = "margin:0;font-size:1.125rem";
const field =
  "box-sizing:border-box;width:100%;min-width:0;padding:0.5rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-surface);color:inherit;font-family:inherit;font-size:1rem";
const submit =
  "min-height:2.25rem;padding:0 1rem;border:1px solid var(--cf-theme-color-primary);border-radius:var(--cf-theme-border-radius);background-color:transparent;color:var(--cf-theme-color-primary);font-family:inherit;font-size:0.875rem";
const amountStyle = "font-family:var(--cf-theme-mono-font-family)";
const item =
  "display:grid;gap:0.25rem;padding:0.75rem 0;border-bottom:1px dashed var(--cf-theme-color-border)";

export default pattern((s: PatternState<State>, { viewer }) => {
  const me = s.people.find((p) => p.principal === viewer);
  const role = myRole();
  const canWrite = role === "owner" || role === "writer";

  // Who paid each expense, and who takes no share of it. One loop over each list
  // costs much less than a search through all of it for every expense.
  const payers = new Map<Expense, Person>();
  for (const { expense, by } of s.payments) payers.set(expense, by);
  const away = new Map<Expense, Person[]>();
  for (const { expense, person } of s.absences) {
    away.set(expense, [...(away.get(expense) ?? []), person]);
  }

  const all = balances(s);
  const plan = settle(all);
  const people = s.people.map((person) => ({
    person,
    name: nameOf(person),
    cents: all.find((b) => b.person === person)?.cents ?? 0,
  }));
  const most = all.reduce((m, b) => Math.max(m, Math.abs(b.cents)), 0);
  const mine = all.find((b) => b.person === me)?.cents ?? 0;
  // A long trip has more expenses than a page can show at once.
  const first = s.first ?? -SHOWN;
  const before = Math.max(0, s.expenses.length + first);
  const end = Math.min(s.expenses.length, before + SHOWN);
  const total = s.expenses.reduce((sum, e) => sum + e.cents, 0);

  // The tint leaves out the section "You", because the immediate feedback there
  // does not work inside a `cf-theme`.
  const lake = { accentColor: { light: "#0b6b70", dark: "#7ad0cf" } };

  const joinHere = join(s);
  const claimed = claim(s);
  const notMe = unclaim(s);
  const part = takePart(s);
  const removed = removeExpense(s);
  const undo = putBack(s);
  const added = add(s);
  const recorded = record(s);
  const back = takeBack(s);
  const go = turn(s);

  return {
    people,
    mine,
    expenses: s.expenses,
    total,
    join: joinHere,
    claim: claimed,
    unclaim: notMe,
    takePart: part,
    add: added,
    removeExpense: removed,
    putBack: undo,
    transfers: s.transfers,
    record: recorded,
    takeBack: back,
    turn: go,
    [TITLE]: "Lake weekend",
    [UI]: (
      <div style="display:grid;gap:1.75rem;width:100%;max-width:36rem;margin:0 auto;padding:1.5rem 1rem 3rem;box-sizing:border-box">
        <cf-theme theme={lake}>
          <div style={column}>
            <header style={column}>
              <div style="display:flex;border-radius:1rem;overflow:hidden;color:var(--cf-theme-color-primary);background-color:var(--cf-theme-color-accent-soft)">
                <svg viewBox="0 0 360 90" width="100%" aria-hidden="true">
                  <circle
                    cx="290"
                    cy="28"
                    r="13"
                    fill="currentColor"
                    opacity={0.35}
                  />
                  <path
                    d="M0 62 L60 24 L104 52 L150 14 L216 56 L262 38 L360 64 L360 90 L0 90 Z"
                    fill="currentColor"
                    opacity={0.3}
                  />
                  <path
                    d="M0 64 H360 V90 H0 Z"
                    fill="currentColor"
                    opacity={0.55}
                  />
                  <path
                    d="M176 62 h40 q-4 10 -12 10 h-16 q-8 0 -12 -10 Z"
                    fill="currentColor"
                  />
                </svg>
              </div>
              <h1 style="margin:0;font-size:1.75rem">Lake weekend</h1>
            </header>

            {me === undefined && !canWrite && (
              <p style={quiet}>You can look, but not change anything.</p>
            )}
            <Join
              why="Were you there too? Join to split the costs. The others see your name."
              people={s.people}
              profile={s.profile}
              join={joinHere}
            />
          </div>
        </cf-theme>
        {me !== undefined && (
          <section style="display:grid" aria-label="You">
            {
              /* The browser writes the text of a pressed button that has the
                  same `data-pending-group` here at once. The stored result
                  replaces it when the server has answered. */
            }
            <span
              role="status"
              data-pending-output="standing"
              style="font-size:2rem;font-weight:700;line-height:1.2"
            >
              {standing(mine)}
            </span>
            {s.people.map((other) => {
              const pay = owed(plan, me, other);
              const get = owed(plan, other, me);
              return (
                <div>
                  {pay > 0 && (
                    <div style={debt}>
                      <span style={grow}>
                        Give {nameOf(other)} {dollars(pay)}
                      </span>
                      <button
                        type="button"
                        aria-label={`I gave it to ${nameOf(other)}`}
                        data-pending-group="standing"
                        data-pending-text={standing(mine + pay)}
                        style="min-height:2.5rem;padding:0 1rem;border:0;border-radius:999px;background-color:var(--cf-theme-color-text);color:var(--cf-theme-color-background);font-family:var(--cf-theme-font-family);font-size:1rem"
                        onClick={() =>
                          recorded({ from: me, to: other, cents: pay })}
                      >
                        Done
                      </button>
                    </div>
                  )}
                  {get > 0 && (
                    <div style={debt}>
                      <span style={grow}>
                        {nameOf(other)} gives you {dollars(get)}
                      </span>
                      <button
                        type="button"
                        aria-label={`I got it from ${nameOf(other)}`}
                        data-pending-group="standing"
                        data-pending-text={standing(mine - get)}
                        style="min-height:2.5rem;padding:0 1rem;border:1px solid var(--cf-theme-color-text);border-radius:999px;background-color:transparent;color:var(--cf-theme-color-text);font-family:var(--cf-theme-font-family);font-size:1rem"
                        onClick={() =>
                          recorded({ from: other, to: me, cents: get })}
                      >
                        Got it
                      </button>
                    </div>
                  )}
                </div>
              );
            })}
          </section>
        )}

        <cf-theme theme={lake}>
          <div style="display:grid;gap:1.75rem">
            <section aria-label="Expenses">
              {s.expenses.length > SHOWN && (
                <div style={line}>
                  <span style={grow}>
                    {before + 1} to {end} of {s.expenses.length}
                  </span>
                  <cf-button
                    variant="ghost"
                    disabled={before === 0}
                    onClick={() => go({ by: -SHOWN })}
                  >
                    Earlier
                  </cf-button>
                  <cf-button
                    variant="ghost"
                    disabled={end === s.expenses.length}
                    onClick={() => go({ by: SHOWN })}
                  >
                    Later
                  </cf-button>
                </div>
              )}
              {s.expenses.slice(first).slice(0, SHOWN).map((expense) => {
                const payer = payers.get(expense);
                const absent = away.get(expense) ?? [];
                const shares = !absent.some((p) => p === me);
                // A button takes only values that everybody here may read, so
                // the labels come before the name, which can be private.
                const paidLabel = `I paid: ${expense.title}`;
                const notPaidLabel = `Not paid by me: ${expense.title}`;
                const withoutLabel = `Without me: ${expense.title}`;
                const withLabel = `With me: ${expense.title}`;
                const removeLabel = `Remove: ${expense.title}`;
                return (
                  <div style={item}>
                    <div style={line}>
                      <span style="font-size:1.5rem">{expense.icon}</span>
                      <div style={grow}>
                        <div>{expense.title}</div>
                        <div style={quiet}>
                          {splitText(
                            payer === undefined
                              ? ""
                              : payer === me
                              ? "You"
                              : nameOf(payer),
                            s.people.length - absent.length,
                            s.people.length,
                          )}
                        </div>
                      </div>
                      <span style={amountStyle}>{dollars(expense.cents)}</span>
                    </div>
                    {me !== undefined && (
                      <div style="display:flex;flex-wrap:wrap;gap:0.5rem;padding-left:2.25rem">
                        {payer === undefined && (
                          <cf-button
                            color="primary"
                            variant="outline"
                            aria-label={paidLabel}
                            onClick={() => claimed({ expense })}
                          >
                            I paid this
                          </cf-button>
                        )}
                        {payer === me && (
                          <cf-button
                            variant="ghost"
                            aria-label={notPaidLabel}
                            onClick={() => notMe({ expense })}
                          >
                            I did not pay
                          </cf-button>
                        )}
                        {shares && (
                          <cf-button
                            variant="ghost"
                            aria-label={withoutLabel}
                            onClick={() => part({ expense, part: false })}
                          >
                            Not for me
                          </cf-button>
                        )}
                        {!shares && (
                          <cf-button
                            variant="ghost"
                            aria-label={withLabel}
                            onClick={() => part({ expense, part: true })}
                          >
                            Count me in
                          </cf-button>
                        )}
                        {payer === undefined && (
                          <cf-button
                            variant="ghost"
                            aria-label={removeLabel}
                            onClick={() => removed({ expense })}
                          >
                            Remove
                          </cf-button>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
              <div style="display:flex;justify-content:space-between;padding:0.75rem 0;font-weight:700">
                <span>Total</span>
                <span style={amountStyle}>{dollars(total)}</span>
              </div>
            </section>

            {me !== undefined && s.dropped !== undefined && (
              <div role="status" style={line}>
                <cf-button variant="outline" onClick={undo}>Undo</cf-button>
                <span style={grow}>Removed: {s.dropped.title}</span>
              </div>
            )}

            {me !== undefined && (
              <form
                role="form"
                aria-label="Something else"
                onSubmit={clearForm(s)}
                style={column}
              >
                <h2 style={heading}>Something else that you paid</h2>
                <div style="display:grid;grid-template-columns:1fr 6rem;gap:0.5rem">
                  <input
                    aria-label="What for"
                    placeholder="Ice cream"
                    value={s.newTitle}
                    onInput={editTitle(s)}
                    style={field}
                  />
                  <input
                    aria-label="Amount"
                    placeholder="12.50"
                    value={s.newAmount}
                    onInput={editAmount(s)}
                    style={field}
                  />
                </div>
                <div>
                  {/* A press, or Enter in a field, also submits the form. */}
                  <button
                    type="submit"
                    style={submit}
                    onClick={() => added({})}
                  >
                    Add
                  </button>
                </div>
              </form>
            )}

            {s.people.length > 1 && (
              <section style={column}>
                <h2 style={heading}>Who stands where</h2>
                {people.map((b) => (
                  <div style="display:grid;grid-template-columns:5rem 1fr 5.5rem;align-items:center;gap:0.75rem">
                    <span style="overflow-wrap:anywhere">{b.name}</span>
                    <div style="position:relative;height:1rem;border-radius:0.25rem;background-color:var(--cf-theme-color-accent-soft)">
                      <div style={barStyle(b.cents, most)} />
                    </div>
                    <span style={`${amountStyle};text-align:right`}>
                      {signed(b.cents)}
                    </span>
                  </div>
                ))}
              </section>
            )}

            {s.transfers.length > 0 && (
              <section style={column}>
                <h2 style={heading}>Already given</h2>
                {s.transfers.map((transfer) => (
                  <div style={line}>
                    <span style={grow}>
                      {nameOf(transfer.from)} gave {nameOf(transfer.to)}{" "}
                      {dollars(transfer.cents)}
                    </span>
                    {(transfer.from === me || transfer.to === me) && (
                      <cf-button
                        variant="ghost"
                        onClick={() => back({ transfer })}
                      >
                        Take back
                      </cf-button>
                    )}
                  </div>
                ))}
              </section>
            )}
          </div>
        </cf-theme>
      </div>
    ),
  };
});
