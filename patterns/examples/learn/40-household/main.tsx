/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One page for a home. It opens with today: whose turn it is, what is for
 * dinner, what happens and what to buy.
 *
 * New here: an application made of parts that exist already. The chores of 21,
 * the dinners of 14 and the grocery list of 06 come from their own modules, with
 * their rows and their handlers. This page keeps all rows together, so one press
 * can change two parts at once, and it draws them in its own way. What does not
 * fit is replaced: 21 counts its days in UTC, and `jobs.ts` counts them on the
 * clock of the home, like the rest of this page.
 *
 * A pattern with starting rows can be installed but not imported. That is why
 * each of the three keeps its rows and handlers in a file beside `main.tsx`.
 */

import {
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { add, putAway, remove, tick } from "../06-grocery-list/list.ts";
import { add as addDinner, plan } from "../14-week-of-meals/dinners.ts";
import {
  addChore,
  chooseEvery,
  removeChore,
  setAway,
  undo,
} from "../21-family-chores/chores.ts";
import { rhythm, turnText } from "../21-family-chores/turns.ts";
import { Join, join } from "../join.tsx";
import { nameOf } from "../people.ts";
import {
  addEntry,
  byTime,
  dayIn,
  happensOn,
  moveHome,
  removeEntry,
  weekdayOf,
} from "./calendar.ts";
import { Chores } from "./chores.tsx";
import {
  Clock,
  Family,
  Front,
  greeting,
  summary,
  type Tab,
  Tabs,
} from "./front.tsx";
import { Groceries, ToBuy } from "./groceries.tsx";
import { finish, jobOf, type State as JobState } from "./jobs.ts";
import {
  cook,
  forget,
  reasons,
  shopFor,
  type State as KitchenState,
  writeNeeds,
} from "./kitchen.ts";
import { action, card, chip, grow, heading, quiet, row } from "./styles.ts";
import { Tonight } from "./tonight.tsx";
import { openDay, repeat, turnPage, Week, type WeekState } from "./week.tsx";

/**
 * `extends` puts the rows of all parts into one state. Each handler that comes
 * with a part asks only for the fields that it uses, so it works on this state
 * too. The list of people exists once, and every part that needs it reads it.
 */
interface State extends JobState, KitchenState, WeekState {
  tab: PerSession<Default<Tab, "today">>;
}

const show = handler<{ tab: Tab }, State>(({ tab }, s) => {
  s.tab = tab;
});

const COLUMN =
  "flex:1 1 19rem;min-width:0;display:grid;grid-template-columns:minmax(0,1fr);align-items:start;gap:1rem";

export default pattern((s: PatternState<State>, { viewer, time }) => {
  const now = time({ minutes: 30 });
  const today = dayIn(s.zone, now);
  const evening = weekdayOf(today);
  const role = myRole();
  const canChange = role === "owner" || role === "writer";
  const me = s.people.find((p) => p.principal === viewer);
  const isMember = canChange && me !== undefined;

  const chores = s.chores.map((chore) => {
    const { left, next, doneBy } = jobOf(
      chore,
      s.chores,
      s.turns,
      s.people,
      s.away,
      s.zone,
      today,
    );
    const person = s.people.find((p) => p.principal === next);
    const doer = s.people.find((p) => p.principal === doneBy);
    return {
      chore,
      due: left === 0,
      who: person === undefined ? "" : nameOf(person),
      mine: next === viewer,
      doneBy: doer === undefined ? "" : nameOf(doer),
      undoable: doneBy === viewer,
    };
  });

  const due = chores.filter((c) => c.due).length;

  const dinner = s.dinners.find((d) => d.evening === evening);
  const cooking = s.cooks.find((one) => one.day === today);

  const entries = s.entries.filter((entry) => happensOn(entry, today)).toSorted(
    byTime,
  );
  const why = new Map<string, string>();
  for (const one of reasons(today, s.dinners, s.recipes, s.shopped)) {
    why.set(one.name, one.text);
  }
  const toBuy = s.items.filter((item) => !item.got).length;

  // Each part keeps the tint that it has in its own example.
  const orange = { accentColor: { light: "#a8480b", dark: "#f6b26b" } };
  const green = { accentColor: { light: "#2f6b3a", dark: "#9bd6a0" } };

  // Every handler of the other examples is bound to the state of this page.
  const joinHere = join(s);
  const done = finish(s);
  const takeBack = undo(s);
  const buy = add(s);
  const tickItem = tick(s);
  const planDinner = plan(s);
  const shop = shopFor(s);
  const cookToday = cook(s);

  return {
    people: s.people,
    chores: chores.map((c) => ({
      chore: c.chore,
      title: c.chore.title,
      who: c.who,
      due: c.due,
    })),
    dinner: dinner?.name ?? "",
    dinners: s.dinners,
    items: s.items,
    groceries: s.items.map((item) => ({
      name: item.name,
      reason: why.get(item.name.toLowerCase()) ?? "",
    })),
    entries: entries.map((e) => ({ title: e.title, time: e.time })),
    join: joinHere,
    finish: done,
    undo: takeBack,
    setAway: setAway(s),
    buy,
    tick: tickItem,
    putAway: putAway(s),
    plan: planDinner,
    shopFor: shop,
    cook: cookToday,
    addEntry: addEntry(s),
    writeNeeds: writeNeeds(s),
    moveHome: moveHome(s),
    [TITLE]: "Home",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#2b5d7d", dark: "#9ccbe8" } }}>
        <div style="display:grid;grid-template-columns:minmax(0,1fr);gap:1rem;width:100%;max-width:60rem;margin:0 auto;padding:1.25rem 1rem 3rem;box-sizing:border-box">
          <Front
            today={today}
            hello={greeting(s.zone, now)}
            summary={summary(due, dinner?.name ?? "", toBuy)}
            chores={s.chores}
            turns={s.turns}
            people={s.people}
            away={s.away}
            zone={s.zone}
          />

          <Family
            people={s.people}
            chores={s.chores}
            turns={s.turns}
            away={s.away}
            zone={s.zone}
            today={today}
            cooking={cooking?.by}
          />
          {!canChange && (
            <p style={quiet}>
              You are a guest here. You can look at everything.
            </p>
          )}
          <Join
            why="Join to take turns with the chores and the cooking."
            people={s.people}
            profile={s.profile}
            join={joinHere}
          />

          <Tabs tab={s.tab} show={show(s)} />

          {s.tab === "today" && (
            <div style="display:flex;flex-wrap:wrap;align-items:flex-start;gap:1rem">
              <div style={COLUMN}>
                <cf-theme theme={orange}>
                  <section style={card}>
                    <h2 style={heading}>Whose turn is it?</h2>
                    {chores.filter((c) =>
                      c.due || c.doneBy !== ""
                    ).map((c) => (
                      <div style={row}>
                        <span
                          aria-hidden="true"
                          style="font-size:1.5rem;line-height:1"
                        >
                          {c.chore.icon}
                        </span>
                        <div style={grow}>
                          <strong>{c.chore.title}</strong>
                          <div style={quiet}>
                            {!c.due
                              ? `${c.doneBy} did it`
                              : c.who === ""
                              ? rhythm(c.chore.every)
                              : turnText(c.who, c.mine)}
                          </div>
                        </div>
                        {/* A cf-button takes no computed label beside a private name. */}
                        {c.due && isMember && (
                          <button
                            type="button"
                            aria-label={`Done: ${c.chore.title}`}
                            style={action(c.mine)}
                            onClick={() => done({ chore: c.chore })}
                          >
                            {c.mine ? "Done" : "I did it"}
                          </button>
                        )}
                        {
                          /* Left of the place of "Done", so that a double click
                            does not press both. */
                        }
                        {!c.due && c.undoable && isMember && (
                          <button
                            type="button"
                            aria-label={`Undo: ${c.chore.title}`}
                            style={`${chip(false)};margin-right:5rem`}
                            onClick={() => takeBack({ chore: c.chore })}
                          >
                            Undo
                          </button>
                        )}
                      </div>
                    ))}
                    {due === 0 && (
                      <p style="margin:0">Everything is done. 🎉</p>
                    )}
                  </section>
                </cf-theme>

                <section style={card}>
                  <h2 style={heading}>On today</h2>
                  {entries.length === 0 && (
                    <p style={quiet}>Nothing is in the calendar.</p>
                  )}
                  {entries.map((entry) => (
                    <div style="display:flex;align-items:center;gap:0.75rem">
                      <strong style="width:3.5rem">
                        {entry.time === "" ? "All day" : entry.time}
                      </strong>
                      <span style={grow}>{entry.title}</span>
                    </div>
                  ))}
                </section>
              </div>

              <div style={COLUMN}>
                <Tonight
                  today={today}
                  dinners={s.dinners}
                  recipes={s.recipes}
                  items={s.items}
                  shopped={s.shopped}
                  people={s.people}
                  cooking={cooking?.by}
                  canChange={canChange}
                  isMember={isMember}
                  plan={planDinner}
                  shopFor={shop}
                  cook={cookToday}
                />

                <cf-theme theme={green}>
                  <ToBuy items={s.items} canChange={canChange} add={buy} />
                </cf-theme>
              </div>
            </div>
          )}

          {s.tab === "week" && (
            <Week
              today={today}
              canChange={canChange}
              dinners={s.dinners}
              recipes={s.recipes}
              entries={s.entries}
              plan={planDinner}
              addDinner={addDinner(s)}
              writeNeeds={writeNeeds(s)}
              forget={forget(s)}
              addEntry={addEntry(s)}
              removeEntry={removeEntry(s)}
              ahead={s.ahead}
              openDay={s.openDay}
              weekly={s.weekly}
              turn={turnPage(s)}
              open={openDay(s)}
              repeat={repeat(s)}
            />
          )}
          {s.tab === "groceries" && (
            <cf-theme theme={green}>
              <Groceries
                items={s.items}
                dinners={s.dinners}
                recipes={s.recipes}
                shopped={s.shopped}
                today={today}
                canChange={canChange}
                add={buy}
                tick={tickItem}
                remove={remove(s)}
                putAway={putAway(s)}
                shopFor={shop}
              />
            </cf-theme>
          )}
          {s.tab === "chores" && (
            <cf-theme theme={orange}>
              <Chores
                chores={s.chores}
                turns={s.turns}
                people={s.people}
                away={s.away}
                zone={s.zone}
                today={today}
                every={s.newEvery}
                isOwner={role === "owner"}
                canChange={canChange}
                add={addChore(s)}
                remove={removeChore(s)}
                choose={chooseEvery(s)}
                setAway={setAway(s)}
              />
            </cf-theme>
          )}

          {canChange && <Clock zone={s.zone} move={moveHome(s)} />}
        </div>
      </cf-theme>
    ),
  };
});
