/** What is stored, and the handlers that change it. */

import {
  type Default,
  handler,
  type PerSession,
} from "@commonfabric/pattern-language";
import { type Crop, type StartingCrops, type Step } from "./crops.ts";
import { dateOf, firstDay, FROST_WEEK, gardenYear } from "./garden.ts";

export interface State {
  /** The last frost returns every year, so only its month and day are kept. */
  frostMonth: Default<number, 4>;
  frostDay: Default<number, 20>;
  crops: Default<Crop[], StartingCrops>;
  selected: PerSession<Crop | undefined>;

  // What this tab has typed into the form.
  name: PerSession<Default<string, "">>;
  weeks: PerSession<Default<string, "2">>;
  side: PerSession<Default<string, "before">>;
  ripe: PerSession<Default<string, "10">>;
  pots: PerSession<Default<boolean, false>>;
}

/** A press sends the change, so that each of several quick presses counts. */
export const moveFrost = handler<{ weeks: number }, State>(({ weeks }, s) => {
  // Any year without a February 29 does, because the year is not kept.
  const frost = new Temporal.PlainDate(2026, s.frostMonth, s.frostDay)
    .add({ weeks });
  s.frostMonth = frost.month;
  s.frostDay = frost.day;
});

/** The seasons of the other half of the earth are six months away. */
export const setHalf = handler<{ month: number }, State>(({ month }, s) => {
  s.frostMonth = month;
  // August 31 has no counterpart in February.
  s.frostDay = Math.min(28, s.frostDay);
});

/**
 * The day is that of UTC. In the evening in America, it is the next day already,
 * which matters little for a plan of weeks.
 */
export const finish = handler<{ crop: Crop; step: Step }, State>(
  ({ crop, step }, _, { utcDay }) => {
    // The harvest does not change when the plant got into the soil.
    if (step !== "harvested") crop.since = dateOf(utcDay);
    crop.step = step;
  },
);

/** For a crop that came into the garden before the page knew about it. */
export const growsAlready = handler<{ crop: Crop }, State>(
  ({ crop }, s, { utcDay }) => {
    const garden = gardenYear(s.frostMonth, s.frostDay, dateOf(utcDay));
    // The plan is the best guess for the day.
    crop.since = firstDay(garden, crop.plant ?? crop.sow);
    crop.step = crop.plant === undefined ? "sown" : "planted";
  },
);

export const takeBack = handler<{ crop: Crop; step: Step | undefined }, State>(
  ({ crop, step }) => {
    crop.step = step;
  },
);

export const select = handler<{ crop: Crop | undefined }, State>(
  ({ crop }, s) => {
    s.selected = crop;
  },
);

export const grow = handler<{ crop: Crop; growing: boolean }, State>(
  ({ crop, growing }, s) => {
    crop.growing = growing;
    s.selected = undefined;
  },
);

export const forget = handler<{ crop: Crop }, State>(({ crop }, s) => {
  s.crops.remove(crop);
});

export const typeName = handler<{ value: string }, State>((e, s) => {
  s.name = e.value;
});
export const typeWeeks = handler<{ value: string }, State>((e, s) => {
  s.weeks = e.value;
});
export const chooseSide = handler<{ side: string }, State>((e, s) => {
  s.side = e.side;
});
export const typeRipe = handler<{ value: string }, State>((e, s) => {
  s.ripe = e.value;
});
export const choosePots = handler<{ checked: boolean }, State>((e, s) => {
  s.pots = e.checked;
});

/** The garden weeks of a crop, from the numbers that a seed packet gives. */
function weeksOf(
  s: { weeks: string; side: string; ripe: string; pots: boolean },
): { plant: number; sow: number; pick: number } {
  const weeks = Number(s.weeks);
  const ripe = Number(s.ripe);
  if (s.weeks === "" || !Number.isInteger(weeks) || weeks < 0 || weeks > 16) {
    throw new Error("Sow up to 16 weeks before or after the last frost.");
  }
  if (!Number.isInteger(ripe) || ripe < 2 || ripe > 30) {
    throw new Error("A crop here is ripe 2 to 30 weeks after sowing.");
  }
  const sow = FROST_WEEK + (s.side === "before" ? -weeks : weeks);
  // Plants from the house go out two weeks after the last frost, or when they
  // have had three weeks in their pots.
  const plant = Math.max(FROST_WEEK + 2, sow + 3);
  const pick = sow + ripe;
  if (pick > 49) throw new Error("This is ripe after the garden year.");
  if (s.pots && pick <= plant) {
    throw new Error("This is ripe before it can leave the house.");
  }
  return { plant, sow, pick };
}

/**
 * The button sends no values. What the page shows can lack the last letter if
 * somebody presses right after typing it, and the fields in `s` have it.
 */
export const add = handler<void, State>((_, s) => {
  const name = s.name.trim();
  if (name === "") throw new Error("Write what you want to grow.");
  // The page computes with each crop, and its work has a limit.
  if (s.crops.length >= 40) throw new Error("The beds hold 40 crops.");
  const { plant, sow, pick } = weeksOf(s);
  s.crops.push({
    name,
    color: "#d9a441",
    plant: s.pots ? plant : undefined,
    sow,
    sowEnd: sow + 3,
    pick,
    pickEnd: pick + 4,
    growing: true,
  });
});

/**
 * Empties the name after a press on the button of the form. `add` runs on the
 * server, so its answer would come so late that it meets what the person types
 * next. This handler runs in the browser at once.
 */
export const clearForm = handler<void, State>((_, s) => {
  // The name stays after an error in the numbers.
  weeksOf(s);
  s.name = "";
});
