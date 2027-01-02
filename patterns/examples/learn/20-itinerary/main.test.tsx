/** Checks a flight over the date line and the days when clocks change. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";
import Itinerary from "./main.tsx";

export const crossesTheDateLine = test("arrives before it leaves", (t) => {
  const ada = t.owner("Ada");
  const trip = Itinerary({});
  return [
    ada.sees(trip.timeline, [
      {
        departs: "21:00",
        departsOn: "Thu, Mar 11",
        arrives: "09:10",
        arrivesOn: "Thu, Mar 11",
        departsAtHome: "",
        arrivesAtHome: "Fri 04:10",
        minutes: 430,
        notes:
          "Honolulu is 19 h behind Tokyo. By the clock you arrive 11 h 50 min before you leave.",
      },
      {
        before: "1 night in Honolulu.",
        minutes: 305,
        notes: "San Francisco is 2 h ahead of Honolulu.",
      },
      {
        // The night from March 13 to 14 is one hour shorter in California.
        departs: "22:00",
        arrives: "15:40",
        minutes: 1000,
        notes: "The clocks in Portland go forward by 1 h on the way.",
      },
      {
        before: "3 nights in Portland.",
        arrivesOn: "Thu, Mar 18",
        minutes: 640,
        notes: "Tokyo is 16 h ahead of Portland.",
      },
    ]),
  ];
});

export const drawsOverTheDateLine = test("draws over the Pacific", (t) => {
  const ada = t.owner("Ada");
  const trip = Itinerary({
    legs: [
      {
        kind: "Flight",
        from: "Auckland",
        leaves: 1799096400000,
        to: "Apia",
        lands: 1799110800000,
      },
    ],
  });
  return [
    // Apia is at 171.8 degrees west, which is 188.2 degrees east.
    ada.sees(trip.lines, "M174.8 36.8Q181.5 28.0 188.2 13.8"),
    // The way back starts at Apia, and then Auckland is further to the west.
    ada.presses(button("Remove Auckland to Apia")),
    ada.fills(control("combobox", "From"), "Apia"),
    ada.fills(control("combobox", "To"), "Auckland"),
    ada.fills(field("Departs"), "2027-02-01T10:00"),
    ada.fills(field("Arrives"), "2027-02-01T14:00"),
    // A date field sends this while somebody types over a day.
    ada.fills(field("Arrives"), ""),
    ada.presses(control("form", "Next leg")),
    ada.sees(trip.lines, "M-171.8 13.8Q-178.5 28.0 -185.2 36.8"),
  ];
});

export const clocksChange = test("reports a change of the clocks", (t) => {
  const ada = t.owner("Ada");
  const trip = Itinerary({
    legs: [
      {
        // March 27, from 10:00 to 14:00. The clocks change in the night after.
        kind: "Train",
        from: "Paris",
        leaves: 1806138000000,
        to: "Zurich",
        lands: 1806152400000,
      },
      {
        // October 30, from 12:00 to 14:15, and again the night before a change.
        kind: "Flight",
        from: "London",
        leaves: 1824894000000,
        to: "Paris",
        lands: 1824898500000,
      },
      {
        // October 31, from 12:00 to 19:00.
        kind: "Drive",
        from: "Paris",
        leaves: 1824980400000,
        to: "Zurich",
        lands: 1825005600000,
      },
    ],
  });
  return [
    ada.fills(control("combobox", "From"), "Zurich"),
    ada.fills(control("combobox", "To"), "London"),
    // This time does not exist, because the clocks go from 2 to 3.
    ada.fills(field("Departs"), "2027-03-28T02:30"),
    ada.fills(field("Arrives"), "2027-03-28T04:00"),
    ada.presses(control("form", "Next leg")),
    ada.sees(trip.timeline, [
      { minutes: 240, notes: "" },
      {
        before:
          "1 night in Zurich. The clocks in Zurich go forward by 1 h while you stay.",
        departs: "03:30",
        minutes: 90,
      },
      { before: "216 nights in London." },
      {
        before:
          "1 night in Paris. The clocks in Paris go back by 1 h while you stay.",
      },
    ]),
  ];
});

export const hourTwice = test("takes the first of two equal times", (t) => {
  const ada = t.owner("Ada");
  const trip = Itinerary({ legs: [] });
  return [
    // At 03:00 the clocks in Paris go back to 02:00.
    ada.fills(control("combobox", "From"), "Zurich"),
    ada.fills(control("combobox", "To"), "Paris"),
    ada.fills(field("Departs"), "2027-10-31T01:00"),
    ada.fills(field("Arrives"), "2027-10-31T02:30"),
    ada.presses(control("form", "Next leg")),
    ada.fills(control("combobox", "To"), "Zurich"),
    ada.fills(field("Departs"), "2027-10-31T02:50"),
    ada.fills(field("Arrives"), "2027-10-31T03:10"),
    ada.presses(control("form", "Next leg")),
    ada.sees(trip.timeline, [
      { arrives: "02:30", minutes: 90 },
      {
        before: "20 min in Paris.",
        arrives: "03:10",
        minutes: 80,
        notes: "The clocks in Zurich go back by 1 h on the way.",
      },
    ]),
  ];
});

export const warnsAboutOverlap = test("finds legs that overlap", (t) => {
  const ada = t.owner("Ada");
  const trip = Itinerary({
    legs: [
      {
        // May 1, from 10:00 to 11:40. Kathmandu is at a quarter of an hour.
        kind: "Flight",
        from: "Delhi",
        leaves: 1809145800000,
        to: "Kathmandu",
        lands: 1809150900000,
      },
      {
        // May 1, from 11:00 to 11:15.
        kind: "Bus",
        from: "Kathmandu",
        leaves: 1809148500000,
        to: "Delhi",
        lands: 1809150300000,
      },
    ],
  });
  return [
    ada.sees(trip.timeline, [
      { minutes: 85, notes: "Kathmandu is 15 min ahead of Delhi." },
      {
        before: "This leaves before you arrive. Check the times.",
        minutes: 30,
        notes: "Delhi is 15 min behind Kathmandu.",
      },
    ]),
  ];
});

export const addsALeg = test("adds a leg and finds a gap", (t) => {
  const ada = t.owner("Ada");
  const trip = Itinerary({});
  return [
    ada.presses(control("form", "Next leg")).refused("handler"),
    ada.fills(control("combobox", "To"), "Singapore"),
    ada.fills(field("Departs"), "2027-03-20T17:00"),
    // Tokyo is an hour ahead of Singapore, so this is the moment of departure.
    ada.fills(field("Arrives"), "2027-03-20T16:00"),
    ada.presses(control("form", "Next leg")).refused("handler"),
    // Two digits of a year, in both fields.
    ada.fills(field("Departs"), "0027-03-20T17:00"),
    ada.fills(field("Arrives"), "0027-03-20T23:20"),
    ada.presses(control("form", "Next leg")).refused("handler"),
    ada.fills(field("Departs"), "2027-03-20T17:00"),
    // A wrong year.
    ada.fills(field("Arrives"), "2028-03-20T23:20"),
    ada.presses(control("form", "Next leg")).refused("handler"),
    ada.fills(field("Arrives"), "2027-03-20T23:20"),
    ada.presses(control("form", "Next leg")),
    ada.sees(trip.timeline, [
      {},
      {},
      {},
      {},
      { before: "2 nights in Tokyo.", minutes: 440 },
    ]),

    // Without the train, the trip has a hole.
    ada.presses(button("Remove San Francisco to Portland")),
    ada.sees(trip.timeline, [
      {},
      {},
      { before: "There is no way planned from San Francisco to Portland." },
      {},
    ]),

    // A second quick press takes the next leg, and this one comes back.
    ada.presses(button("Remove Portland to Tokyo")),
    ada.presses(button("Undo")),
    ada.lacks(button("Undo")),
    ada.sees(trip.timeline, [
      {},
      {},
      { before: "There is no way planned from San Francisco to Portland." },
      {},
    ]),
  ];
});

export const startsEmpty = test("plans a trip from nothing", (t) => {
  const ada = t.owner("Ada");
  const trip = Itinerary({ legs: [] });
  return [
    ada.sees(trip.timeline, []),
    ada.fills(control("combobox", "From"), "Lisbon"),
    ada.fills(control("combobox", "To"), "Paris"),
    ada.fills(control("combobox", "By"), "Train"),
    ada.fills(field("Departs"), "2027-05-01T08:00"),
    ada.fills(field("Arrives"), "2027-05-02T09:30"),
    ada.presses(control("form", "Next leg")),
    ada.sees(trip.timeline, [{ departsOn: "Sat, May 1", minutes: 1470 }]),
  ];
});

export const showsAFullTrip = test("shows twelve legs and no more", (t) => {
  const ada = t.owner("Ada");
  const trip = Itinerary({
    legs: [
      {
        kind: "Flight",
        from: "Tokyo",
        leaves: 1804766400000,
        to: "Honolulu",
        lands: 1804792200000,
      },
      {
        kind: "Flight",
        from: "Honolulu",
        leaves: 1804852800000,
        to: "Tokyo",
        lands: 1804878600000,
      },
      {
        kind: "Flight",
        from: "Tokyo",
        leaves: 1804939200000,
        to: "Honolulu",
        lands: 1804965000000,
      },
      {
        kind: "Flight",
        from: "Honolulu",
        leaves: 1805025600000,
        to: "Tokyo",
        lands: 1805051400000,
      },
      {
        kind: "Flight",
        from: "Tokyo",
        leaves: 1805112000000,
        to: "Honolulu",
        lands: 1805137800000,
      },
      {
        kind: "Flight",
        from: "Honolulu",
        leaves: 1805198400000,
        to: "Tokyo",
        lands: 1805224200000,
      },
      {
        kind: "Flight",
        from: "Tokyo",
        leaves: 1805284800000,
        to: "Honolulu",
        lands: 1805310600000,
      },
      {
        kind: "Flight",
        from: "Honolulu",
        leaves: 1805371200000,
        to: "Tokyo",
        lands: 1805397000000,
      },
      {
        kind: "Flight",
        from: "Tokyo",
        leaves: 1805457600000,
        to: "Honolulu",
        lands: 1805483400000,
      },
      {
        kind: "Flight",
        from: "Honolulu",
        leaves: 1805544000000,
        to: "Tokyo",
        lands: 1805569800000,
      },
      {
        kind: "Flight",
        from: "Tokyo",
        leaves: 1805630400000,
        to: "Honolulu",
        lands: 1805656200000,
      },
      {
        kind: "Flight",
        from: "Honolulu",
        leaves: 1805716800000,
        to: "Tokyo",
        lands: 1805742600000,
      },
    ],
  });
  return [
    ada.sees(trip.timeline, [{}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}]),
    ada.fills(control("combobox", "To"), "Paris"),
    ada.fills(field("Departs"), "2027-05-01T08:00"),
    ada.fills(field("Arrives"), "2027-05-02T09:30"),
    ada.presses(control("form", "Next leg")).refused("handler"),
  ];
});
