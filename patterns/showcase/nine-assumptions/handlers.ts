/** What people can do. */

import {
  handler,
  type PatternState,
  type Principal,
  principalOf,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import { dayWords, isoDay, weekWords } from "./calendar.ts";
import { loaves, marked, reading } from "./chart.ts";
import type { Assumption, Bench, Forecast, Spot, State } from "./schemas.ts";
import { expected, type Outlook, reach, sumOf } from "./sum.ts";
import { takeOf } from "./till.ts";
import { rewritten, shown } from "./words.ts";

/** The name in the sender's profile. The profile has to be the sender's. */
function signature(
  s: PatternState<Pick<State, "profile">>,
  issuer: Principal,
): string {
  const card = s.profile?.profile;
  if (
    card === undefined ||
    principalOf(card.principal, "represents-principal") !== issuer
  ) {
    throw new Error("Make a profile on your home page first.");
  }
  return card.displayName.trim().slice(0, 40);
}

/**
 * Opens the shop with the assistant's forecast and the first six weeks from
 * the till. `day` is the Monday of the opening. Whoever opens it knows the
 * prices on the board, and looks after the growth too.
 */
export const openShop = handler<
  RequiresOwner<{ day: number }>,
  Pick<State, "opened" | "assumptions" | "weeks" | "forecasts" | "profile">
>(({ day }, s, { issuer }) => {
  if (s.assumptions.length > 0) throw new Error("The shop is open already.");
  const name = signature(s, issuer);
  s.opened = day;
  for (
    const one of [
      {
        slot: 1,
        title: "Commuters who buy bread with their coffee",
        place: "Seen at the counter.",
        value: 40,
        spread: 6,
        close: 3,
        low: 0,
        high: 100,
        unit: 1,
        cents: false,
        before: "",
        after: "%",
        own: false,
        sure: false,
      },
      {
        slot: 2,
        title: "People who walk past the shop on a weekday",
        place: "Seen at the door, with a clicker.",
        value: 2300,
        spread: 220,
        close: 75,
        low: 1000,
        high: 6000,
        unit: 50,
        cents: false,
        before: "",
        after: "",
        own: false,
        sure: false,
      },
      {
        slot: 3,
        title: "How many of them come in",
        place: "Seen at the door, and on the till.",
        value: 9,
        spread: 1,
        close: 0.5,
        low: 2,
        high: 22,
        unit: 0.5,
        cents: false,
        before: "",
        after: " in 100",
        own: false,
        sure: false,
      },
      {
        slot: 4,
        title: "What a coffee costs",
        place: "On the price board.",
        value: 3.1,
        spread: 0,
        close: 0,
        low: 2,
        high: 5,
        unit: 0.05,
        cents: true,
        before: "€",
        after: "",
        own: true,
        sure: true,
      },
      {
        slot: 5,
        title: "What a loaf costs",
        place: "On the price board, as an average.",
        value: 4.6,
        spread: 0.1,
        close: 0.1,
        low: 2,
        high: 8,
        unit: 0.05,
        cents: true,
        before: "€",
        after: "",
        own: true,
        sure: true,
      },
      {
        slot: 6,
        title: "A weekend day, compared with a weekday",
        place: "Seen by whoever works on Saturdays.",
        value: 35,
        spread: 8,
        close: 3,
        low: 0,
        high: 120,
        unit: 1,
        cents: false,
        before: "+",
        after: "%",
        own: false,
        sure: false,
      },
      {
        slot: 7,
        title: "How much sales grow from week to week",
        place: "Seen on the till, after a few weeks.",
        value: 3,
        spread: 1,
        close: 0.5,
        low: -5,
        high: 15,
        unit: 0.5,
        cents: false,
        before: "",
        after: "%",
        own: true,
        sure: false,
      },
      {
        slot: 8,
        title: "Flour, coffee, rent and power for a week",
        place: "On the bills.",
        value: 5000,
        spread: 200,
        close: 100,
        low: 3000,
        high: 8000,
        unit: 50,
        cents: false,
        before: "€",
        after: "",
        own: false,
        sure: false,
      },
    ]
  ) {
    s.assumptions.push({
      slot: one.slot,
      title: one.title,
      place: one.place,
      value: one.value,
      text: shown(one, one.value),
      spread: one.spread,
      close: one.close,
      low: one.low,
      high: one.high,
      unit: one.unit,
      cents: one.cents,
      before: one.before,
      after: one.after,
      holder: one.own ? issuer : undefined,
      holderName: one.own ? name : "",
      checked: one.sure ? dayWords(day) : "",
      countedText: "",
      noted: 0,
      countedOn: "",
    });
  }
  for (
    const one of [
      {
        number: 1,
        total: 7942,
        note: "Opening offer: a roll with each coffee.",
      },
      {
        number: 2,
        total: 8118,
        note: "Opening offer: a roll with each coffee.",
      },
      { number: 3, total: 8233, note: "Last week of the opening offer." },
      { number: 4, total: 7051, note: "" },
      { number: 5, total: 7124, note: "" },
      { number: 6, total: 7213, note: "" },
      { number: 7, total: 0, note: "" },
      { number: 8, total: 0, note: "" },
      { number: 9, total: 0, note: "" },
      { number: 10, total: 0, note: "" },
      { number: 11, total: 0, note: "" },
      { number: 12, total: 0, note: "" },
    ]
  ) {
    s.weeks.push({
      number: one.number,
      dates: weekWords(day, one.number),
      total: one.total,
      days: one.total > 0 ? 7 : 0,
      note: one.note,
    });
  }
  const first = sumOf(
    s.assumptions.map((a) => ({
      slot: a.slot,
      value: a.value,
      spread: a.spread,
    })),
  ).outlook;
  s.forecasts.push({
    day: dayWords(day),
    by: "The assistant",
    change: "First forecast, before the opening",
    start: first.start,
    growth: first.growth,
    near: first.near,
    drift: first.drift,
  });
});

/** Puts the sender on the list of people who work here. */
export const comeIn = handler<void, Pick<State, "people" | "profile">>(
  (_, s, { issuer }) => {
    const name = signature(s, issuer);
    const known = s.people.find((one) => one.principal === issuer);
    if (known === undefined) s.people.push({ principal: issuer, name });
    else known.name = name;
  },
);

/** The sender can see whether this one is true. */
export const take = handler<
  { assumption: Assumption },
  Pick<State, "profile">
>(({ assumption }, s, { issuer }) => {
  if (assumption.holder !== undefined) {
    throw new Error("Somebody looks after this one already.");
  }
  assumption.holderName = signature(s, issuer);
  assumption.holder = issuer;
});

/** Writes down what the holder counted. The forecast does not use it yet. */
export const count = handler<
  { assumption: Assumption; value: number },
  Pick<State, "people">
>(({ assumption, value }, _, { issuer, utcDay }) => {
  if (assumption.holder !== issuer) {
    throw new Error("Only the person who can see it changes it.");
  }
  assumption.counted = value;
  assumption.countedText = shown(assumption, value);
  assumption.countedOn = dayWords(utcDay);
  assumption.noted += 1;
});

/** Changes an assumption for everybody and keeps the forecast before it. */
export const settle = handler<
  { assumption: Assumption; value: number },
  Pick<State, "assumptions" | "forecasts">
>(({ assumption, value }, s, { issuer, utcDay }) => {
  if (assumption.holder !== issuer) {
    throw new Error("Only the person who can see it changes it.");
  }
  const before = assumption.text;
  assumption.value = value;
  assumption.text = shown(assumption, value);
  assumption.spread = assumption.close;
  assumption.checked = dayWords(utcDay);
  assumption.counted = undefined;
  const now = sumOf(
    s.assumptions.map((a) => ({
      slot: a.slot,
      value: a.value,
      spread: a.spread,
    })),
  ).outlook;
  s.forecasts.push({
    day: dayWords(utcDay),
    by: assumption.holderName,
    change: `${assumption.title}: ${before} → ${assumption.text}`,
    start: now.start,
    growth: now.growth,
    near: now.near,
    drift: now.drift,
  });
});

/** Writes the wages of a week. Only the owners can, and only they can read. */
export const setPay = handler<{ value: number }, Pick<State, "owners" | "pay">>(
  ({ value }, s, { issuer }) => {
    if (!s.owners.includes(issuer)) {
      throw new Error("Only the owners write down the wages.");
    }
    if (!(value > 0 && Number.isFinite(value))) {
      throw new Error("Write an amount in euros.");
    }
    const one = s.pay.at(0);
    if (one === undefined) s.pay.push({ value });
    else one.value = value;
  },
);

/** Adds the days that the till exported. A week that is there is replaced. */
export const paste = handler<
  { text: string },
  Pick<State, "opened" | "weeks" | "lines">
>(({ text }, s) => {
  const takes = text.split("\n").slice(0, 120).map((line) => takeOf(line))
    .filter((one) => one.day >= s.opened && one.day < s.opened + 84)
    .map((one) => ({
      week: Math.floor((one.day - s.opened) / 7) + 1,
      amount: one.amount,
    }));
  if (takes.length === 0) {
    throw new Error("No line has a date, the receipts and an amount.");
  }
  for (const week of s.weeks) {
    const days = takes.filter((one) => one.week === week.number);
    if (days.length > 0) {
      week.total = days.reduce((sum, one) => sum + one.amount, 0);
      week.days = days.length;
    }
  }
  s.lines = "";
});

// Below is what one tab looks at. These handlers read no stored state, so the
// browser runs them without waiting for the server.

/** The forecast with another value for the assumption on the bench. */
function tried(bench: Bench, value: number): Outlook {
  const more = value - bench.value;
  return {
    start: bench.start + bench.slope * more,
    growth: bench.growth + bench.tilt * more,
    near: bench.near,
    drift: bench.drift,
  };
}

/** What the page says about a week while this tab tries something. */
function about(spot: Spot, outlook: Outlook): string {
  const middle = expected(outlook, spot.week);
  const half = middle * reach(outlook, spot.week);
  return reading(
    spot.week,
    spot.dates,
    spot.total,
    spot.days,
    middle - half,
    middle + half,
  );
}

/** Moves the chart to a value and says what it would mean. */
function draw(
  s: PatternState<
    Pick<
      State,
      "slot" | "look" | "status" | "tryReading" | "tryText" | "tryValue"
    >
  >,
  bench: Bench,
  spot: Spot,
  value: number,
): void {
  const outlook = tried(bench, value);
  const text = shown(bench, value);
  s.tryValue = value;
  s.tryText = text;
  s.status = value === bench.value
    ? "Move the slider. Only you see what it does."
    : `${text} instead of ${bench.text}. Only you see this.`;
  s.tryReading = about(spot, outlook);
  const v = `v${bench.version}`;
  const axis = { floor: bench.floor, span: bench.span };
  s.look = `${loaves(outlook, axis, bench.version)}--n${v}:${
    bench.lift * (value - bench.value)
  }%;--calm${v}:none;--try${v}:block;--seen${v}:1;--old${v}:0;--o${s.slot}${v}:block;--c${s.slot}${v}:none`;
}

export const look = handler<
  { spot: Spot },
  Pick<State, "week" | "mark" | "spot" | "bench" | "tryValue" | "tryReading">
>(({ spot }, s) => {
  s.week = spot.week;
  s.mark = marked(spot.week);
  s.spot = spot;
  if (s.bench !== undefined) {
    s.tryReading = about(spot, tried(s.bench, s.tryValue));
  }
});

export const tryOut = handler<
  { slot: number; position: string; bench: Bench; spot: Spot },
  Pick<
    State,
    | "slot"
    | "position"
    | "bench"
    | "spot"
    | "tryValue"
    | "look"
    | "status"
    | "tryReading"
    | "tryText"
  >
>(({ slot, position, bench, spot }, s) => {
  s.slot = slot;
  // The same position again would leave the slider where it was dropped.
  s.position = s.position === position ? rewritten(position) : position;
  s.bench = bench;
  s.spot = spot;
  draw(s, bench, spot, bench.value);
});

export const slide = handler<
  { value: string },
  Pick<
    State,
    | "slot"
    | "bench"
    | "spot"
    | "tryValue"
    | "look"
    | "status"
    | "tryReading"
    | "tryText"
  >
>(({ value }, s) => {
  if (s.bench !== undefined && s.spot !== undefined) {
    draw(s, s.bench, s.spot, Number(value));
  }
});

export const stopTrying = handler<
  void,
  Pick<State, "slot" | "look" | "status">
>(
  (_, s) => {
    s.slot = 0;
    s.look = "";
    s.status = "";
  },
);

export const compare = handler<{ forecast: Forecast }, Pick<State, "against">>(
  ({ forecast }, s) => {
    s.against = forecast;
  },
);

export const setLines = handler<{ value: string }, Pick<State, "lines">>(
  ({ value }, s) => {
    s.lines = value;
  },
);

export const setPayDraft = handler<{ value: string }, Pick<State, "payDraft">>(
  ({ value }, s) => {
    s.payDraft = value;
  },
);

/** Puts an invented export of week 6 into the field, to read before use. */
export const example = handler<void, Pick<State, "opened" | "lines">>(
  (_, s) => {
    s.lines = [
      { day: 35, receipts: 171, amount: "911.40" },
      { day: 36, receipts: 169, amount: "902.10" },
      { day: 37, receipts: 176, amount: "948.75" },
      { day: 38, receipts: 180, amount: "969.30" },
      { day: 39, receipts: 188, amount: "1012.55" },
      { day: 40, receipts: 231, amount: "1287.20" },
      { day: 41, receipts: 224, amount: "1246.70" },
    ].map((one) =>
      `${isoDay(s.opened + one.day)};${one.receipts};${one.amount}`
    ).join("\n");
  },
);
