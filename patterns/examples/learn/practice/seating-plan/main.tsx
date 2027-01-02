/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Seats the guests of a party. Press a place card to pick it up, and then the
 * chair where it belongs. The plan shows who sits too close to whom.
 *
 * Practice for level 6. Uses what 07, 08, 21 and 26 show. Each table is a part of
 * its own, in `table.tsx`. `plan.ts` has the guests and the rules, and
 * `actions.ts` the handlers.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import {
  addTable,
  arrange,
  changeChairs,
  choose,
  hold,
  invite,
  joinTable,
  keepApart,
  makePeace,
  nameParty,
  pressChair,
  removeTable,
  rename,
  setComing,
  standUp,
  type State,
} from "./actions.ts";
import { placeOf, summarize } from "./plan.ts";
import { RoundTable } from "./table.tsx";

const quiet = "margin:0;color:var(--cf-theme-color-text-muted)";
const section =
  "display:grid;grid-template-columns:minmax(0, 1fr);align-items:start;gap:0.75rem";
const inputStyle =
  "box-sizing:border-box;width:100%;min-width:0;padding:0.5rem 0.625rem;border:1px solid var(--cf-theme-color-border);border-radius:0.375rem;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);font-family:inherit;font-size:1rem";

/** A card in the tray. The one that the person holds has a strong border. */
function trayCardStyle(held: boolean): string {
  const border = held
    ? "3px solid var(--cf-theme-color-text)"
    : "1px solid var(--cf-theme-color-border)";
  return `flex-shrink:0;box-sizing:border-box;height:2.75rem;max-width:12rem;padding:0 0.75rem;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;border:${border};border-radius:0.25rem;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);box-shadow:0 2px 4px rgba(0,0,0,0.2);font-family:inherit;font-size:0.9375rem;cursor:pointer`;
}

export default pattern((s: PatternState<State>) => {
  const role = myRole();
  const canEdit = role === "owner" || role === "writer";
  const held = s.guests.find((guest) => guest.card === s.held);
  const waiting = s.guests.filter((guest) => guest.coming && guest.table === 0);
  const away = s.guests.filter((guest) => !guest.coming);
  const summary = summarize(s.tables, s.guests, s.apart);

  const press = pressChair(s);
  const joinOne = joinTable(s);
  const pick = hold(s);
  const stand = standUp(s);
  const come = setComing(s);
  const change = changeChairs(s);
  const takeAway = removeTable(s);
  const separate = keepApart(s);
  const peace = makePeace(s);
  return {
    summary,
    guests: s.guests,
    tables: s.tables,
    apart: s.apart,
    pressChair: press,
    joinTable: joinOne,
    setComing: come,
    keepApart: separate,
    invite: invite(s),
    addTable: addTable(s),
    changeChairs: change,
    removeTable: takeAway,
    [TITLE]: s.party,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#566020", dark: "#cdd78a" } }}>
        <div style={`${section};gap:1.5rem;padding:1.5rem 0 0`}>
          <header style="padding:0 1rem;text-align:center">
            <h1 style="margin:0;font-size:1.75rem;overflow-wrap:anywhere">
              {s.party}
            </h1>
            <p role="status" style={quiet}>{summary}</p>
          </header>

          <div style="display:flex;flex-wrap:wrap;justify-content:center;gap:1.5rem">
            {s.tables.map((table) => (
              <RoundTable
                table={table}
                guests={s.guests}
                apart={s.apart}
                held={s.held}
                canEdit={canEdit}
                arranging={s.arranging}
                pressChair={press}
                join={joinOne}
                changeChairs={change}
                remove={takeAway}
              />
            ))}
          </div>

          <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(17rem, 1fr));align-items:start;gap:1.5rem 2.5rem;box-sizing:border-box;width:100%;max-width:60rem;margin:0 auto;padding:0 1rem">
            {canEdit && held !== undefined && (
              <section style={section} aria-label="The card you hold">
                <input
                  aria-label="Name on the card"
                  value={held.name}
                  style={inputStyle}
                  onChange={(e) =>
                    rename(s)({ guest: held, name: e.value })}
                />
                <select
                  aria-label="Should not sit beside"
                  value={s.other}
                  style={inputStyle}
                  onChange={choose(s)}
                >
                  <option value="">Should not sit beside …</option>
                  {s.guests.map((guest) => (
                    <option value={String(guest.card)}>{guest.name}</option>
                  ))}
                </select>
                <div style="display:flex;gap:0.5rem">
                  {s.other !== "" && (
                    <cf-button
                      onClick={() => separate({ guest: held, other: s.other })}
                    >
                      Keep them apart
                    </cf-button>
                  )}
                  <cf-button
                    variant="outline"
                    onClick={() =>
                      come({ guest: held, coming: false })}
                  >
                    Cannot come
                  </cf-button>
                </div>
              </section>
            )}
            <section style={section} aria-label="Not side by side">
              <h2 style="margin:0;font-size:1.125rem">Not side by side</h2>
              {s.apart.length === 0 && (
                <p style={quiet}>Everybody gets along.</p>
              )}
              {s.apart.map((pair) => {
                const a = s.guests.find((guest) => guest.card === pair.a);
                const b = s.guests.find((guest) => guest.card === pair.b);
                const names = `${a?.name ?? ""} and ${b?.name ?? ""}`;
                return (
                  <div style="display:flex;align-items:center;gap:0.5rem">
                    <span style="flex:1;min-width:0;overflow-wrap:anywhere">
                      {names}
                    </span>
                    {canEdit && (
                      <cf-button
                        variant="ghost"
                        size="sm"
                        aria-label={`They get along: ${names}`}
                        onClick={() => peace({ pair })}
                      >
                        They get along
                      </cf-button>
                    )}
                  </div>
                );
              })}
            </section>
            {away.length > 0 && (
              <section style={section} aria-label="Cannot come">
                <h2 style="margin:0;font-size:1.125rem">Cannot come</h2>
                {away.map((guest) => (
                  <div style="display:flex;align-items:center;gap:0.5rem">
                    <span style="flex:1;min-width:0;overflow-wrap:anywhere">
                      {guest.name}
                    </span>
                    {canEdit && (
                      <cf-button
                        variant="ghost"
                        size="sm"
                        aria-label={`Comes after all: ${guest.name}`}
                        onClick={() => come({ guest, coming: true })}
                      >
                        Comes after all
                      </cf-button>
                    )}
                  </div>
                ))}
              </section>
            )}
            {canEdit && (
              <section style={section} aria-label="Guests and tables">
                <cf-message-input
                  aria-label="New guests"
                  placeholder="Names, with commas"
                  buttonText="Invite"
                  oncf-send={(e) => invite(s)({ names: e.message })}
                />
                {s.arranging && (
                  <cf-message-input
                    aria-label="Another table"
                    placeholder="On the terrace"
                    buttonText="Set it up"
                    oncf-send={(e) => addTable(s)({ name: e.message })}
                  />
                )}
                {s.arranging && (
                  <input
                    aria-label="What you celebrate"
                    value={s.party}
                    style={inputStyle}
                    onChange={(e) => nameParty(s)({ name: e.value })}
                  />
                )}
                <div>
                  <cf-button
                    variant={s.arranging ? "solid" : "outline"}
                    aria-pressed={s.arranging}
                    onClick={() => arrange(s)({ arranging: !s.arranging })}
                  >
                    Arrange the tables
                  </cf-button>
                </div>
              </section>
            )}
          </div>

          {/* The tray keeps its height, so a move never shifts the tables. */}
          <section
            aria-label="Guests without a chair"
            style="position:sticky;bottom:0;z-index:2;display:grid;grid-template-columns:minmax(0, 1fr);gap:0.5rem;box-sizing:border-box;padding:0.5rem 1rem 0.75rem;border-top:3px solid var(--cf-theme-color-primary);background-color:var(--cf-theme-color-surface)"
          >
            <div style="display:flex;align-items:center;gap:0.5rem;height:2.5rem">
              <span
                role="status"
                style="flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap"
              >
                {held !== undefined
                  ? `${held.name}: ${placeOf(held, s.tables)}`
                  : waiting.length === 0
                  ? "Nobody waits for a chair."
                  : canEdit
                  ? "Press a card, then a chair."
                  : "Still without a chair"}
              </span>
              {held !== undefined && held.table !== 0 && (
                <cf-button
                  size="sm"
                  variant="outline"
                  onClick={() => stand({ guest: held })}
                >
                  Off the table
                </cf-button>
              )}
              {held !== undefined && (
                <cf-button
                  size="sm"
                  onClick={() => pick({ card: 0 })}
                >
                  Let go
                </cf-button>
              )}
            </div>
            <div style="display:flex;gap:0.5rem;min-height:3.25rem;overflow-x:auto">
              {waiting.map((guest) => (
                <button
                  type="button"
                  aria-label={`Seat ${guest.name}`}
                  aria-pressed={guest.card === s.held}
                  disabled={!canEdit}
                  style={trayCardStyle(guest.card === s.held)}
                  onClick={() =>
                    pick({ card: guest.card === s.held ? 0 : guest.card })}
                >
                  {guest.name}
                </button>
              ))}
            </div>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
