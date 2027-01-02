/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * What to take on a trip, grouped by the bag it goes into. Each bag fills up as
 * its things are packed, and the page shows the contents of one bag at a time.
 * To see the contents of all groups at once, read ../practice/day-plan.
 *
 * New here: one list of rows divided into groups, progress for each group, a
 * change to all rows at once, and a text for a group without rows.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

type Bag = "Suitcase" | "Carry-on" | "Toiletries" | "Day pack";

interface Thing {
  name: string;

  /** The group of this row. */
  bag: Bag;

  packed: boolean;
}

interface State {
  trip: Default<string, "Three days in Lisbon">;

  /** One list holds the things of all bags. Nothing is in the day pack yet. */
  things: Default<Thing[], [
    { name: "Linen shirts"; bag: "Suitcase"; packed: true },
    { name: "Walking shoes"; bag: "Suitcase"; packed: true },
    { name: "Light sweater"; bag: "Suitcase"; packed: false },
    { name: "Passport"; bag: "Carry-on"; packed: true },
    { name: "Phone charger"; bag: "Carry-on"; packed: false },
    { name: "Headphones"; bag: "Carry-on"; packed: false },
    { name: "Toothbrush"; bag: "Toiletries"; packed: false },
    { name: "Sunscreen"; bag: "Toiletries"; packed: false },
  ]>;

  /** The bag that this browser tab shows. */
  open: PerSession<Default<Bag, "Suitcase">>;

  /** Whether each thing has a button that takes it off the list. */
  leaving: PerSession<Default<boolean, false>>;
}

const openBag = handler<{ bag: Bag }, State>(({ bag }, s) => {
  s.open = bag;
  s.leaving = false;
});

const add = handler<{ name: string; bag: Bag }, State>((event, s) => {
  const name = event.name.trim();
  if (name === "") throw new Error("Write what to pack.");
  s.things.push({ name, bag: event.bag, packed: false });
});

const pack = handler<{ thing: Thing; packed: boolean }, State>((event) => {
  event.thing.packed = event.packed;
});

const askWhat = handler<{ leaving: boolean }, State>(({ leaving }, s) => {
  s.leaving = leaving;
});

/**
 * The next thing moves up to where the button was. The buttons go away with the
 * thing, so the second press of a double click does not remove the next one.
 */
const leaveAtHome = handler<{ thing: Thing }, State>(({ thing }, s) => {
  s.things.remove(thing);
  s.leaving = false;
});

/** For the way home, the same things have to go into the same bags again. */
const unpackAll = handler<void, State>((_, s) => {
  for (const thing of s.things) thing.packed = false;
});

function progressText(packed: number, total: number): string {
  if (total === 0) return "Empty";
  if (packed === total) return "All in";
  return `${packed} of ${total}`;
}

function bagStyle(open: boolean): string {
  const look = open
    ? "border:2px solid var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary-subtle)"
    : "border:2px solid transparent;background-color:transparent";
  return `display:grid;justify-items:center;gap:0.25rem;min-width:0;padding:0.75rem 0.25rem;border-radius:1rem;color:inherit;font-family:inherit;cursor:pointer;${look}`;
}

export default pattern((s: PatternState<State>) => {
  const bags: Bag[] = ["Suitcase", "Carry-on", "Toiletries", "Day pack"];
  const packed = s.things.filter((thing) => thing.packed).length;
  // The group is not stored. `filter` picks its rows from the one list.
  const inside = s.things.filter((thing) => thing.bag === s.open);
  const showBag = openBag(s);
  const addThing = add(s);
  const packThing = pack(s);
  const leaveThing = leaveAtHome(s);
  const ask = askWhat(s);
  return {
    things: s.things,
    packed,
    add: addThing,
    pack: packThing,
    leaveAtHome: leaveThing,
    unpackAll: unpackAll(s),
    [TITLE]: s.trip,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#8a4b14", dark: "#f0b47a" } }}>
        <div style="display:grid;gap:1.25rem;width:100%;max-width:32rem;box-sizing:border-box;margin:0 auto;padding:1.5rem 1rem">
          <header>
            <h1 style="margin:0;font-size:1.75rem">{s.trip}</h1>
            <p role="status" style="margin:0.25rem 0 0">
              {packed} of {s.things.length} things are packed.
            </p>
          </header>
          <div style="display:grid;grid-template-columns:repeat(4, minmax(0, 1fr));gap:0.5rem">
            {bags.map((bag) => {
              const total = s.things.filter((t) =>
                t.bag === bag
              ).length;
              const done = s.things.filter((t) =>
                t.bag === bag && t.packed
              ).length;
              const progress = progressText(done, total);
              const height = total === 0 ? 0 : 44 * done / total;
              return (
                <button
                  type="button"
                  aria-label={`${bag}: ${progress}`}
                  aria-pressed={bag === s.open}
                  style={bagStyle(bag === s.open)}
                  onClick={() => showBag({ bag })}
                >
                  <svg viewBox="0 0 72 64" width="60" height="53">
                    <rect
                      x="6"
                      y={60 - height}
                      width="60"
                      height={height}
                      fill="#d08a45"
                    />
                    <path
                      d="M6 16 H66 V60 H6 Z M26 16 V5 H46 V16"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="4"
                      stroke-linejoin="round"
                    />
                  </svg>
                  <span style="font-size:0.875rem;font-weight:600">{bag}</span>
                  <span style="font-size:0.8125rem;color:var(--cf-theme-color-text-muted)">
                    {progress}
                  </span>
                </button>
              );
            })}
          </div>
          <section
            aria-label={s.open}
            style="display:grid;gap:0.5rem;padding:1rem;border:1px solid var(--cf-theme-color-border);border-radius:1rem;background-color:var(--cf-theme-color-surface)"
          >
            <div style="display:flex;align-items:center;justify-content:space-between;min-height:2.25rem">
              <h2 style="margin:0;font-size:1.125rem">{s.open}</h2>
              {inside.length > 0 && (
                <cf-button
                  variant="ghost"
                  color="neutral"
                  aria-label={s.leaving
                    ? "Keep all"
                    : "Leave something at home"}
                  onClick={() => ask({ leaving: !s.leaving })}
                >
                  {s.leaving ? "Keep all" : "Leave something at home"}
                </cf-button>
              )}
            </div>
            {inside.map((thing) => (
              <div style="display:flex;align-items:center;justify-content:space-between;min-height:2.5rem">
                <cf-checkbox
                  role="checkbox"
                  aria-label={thing.name}
                  checked={thing.packed}
                  onClick={() => packThing({ thing, packed: !thing.packed })}
                >
                  {thing.name}
                </cf-checkbox>
                {s.leaving && (
                  <cf-button
                    variant="outline"
                    color="neutral"
                    aria-label={`Leave ${thing.name} at home`}
                    onClick={() => leaveThing({ thing })}
                  >
                    Leave it
                  </cf-button>
                )}
              </div>
            ))}
            {inside.length === 0 && (
              <p style="margin:0;padding:1rem 0;color:var(--cf-theme-color-text-muted)">
                Nothing goes in here yet. What do you want at hand?
              </p>
            )}
            <cf-message-input
              aria-label="One more thing"
              placeholder="One more thing"
              buttonText="Add"
              oncf-send={(e) => addThing({ name: e.message, bag: s.open })}
            />
          </section>
          {packed > 0 && (
            <cf-button variant="ghost" onClick={unpackAll(s)}>
              Unpack everything for the way home
            </cf-button>
          )}
        </div>
      </cf-theme>
    ),
  };
});
