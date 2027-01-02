/**
 * Reads the meters for some days, right and wrong.
 *
 * The clock of a test starts on November 14, 2023, which is day 19675.
 */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import { Full } from "./full.fixture.tsx";
import MeterReadings from "./main.tsx";

export const starts = test("shows an example until the first reading", (t) => {
  const ada = t.owner("Ada");
  const page = MeterReadings({});
  return [
    ada.sees(page.isExample, true),
    ada.sees(page.comparison, "16% less than in the same weeks last year."),
    ada.fills(field("Number on the meter"), "4821,3"),
    ada.sees(page.drums, "048213"),
    ada.sees(page.verdict, "This is the first reading."),
    ada.presses(button("Save")),
    ada.sees(page.isExample, false),
    ada.sees(page.readings, [{
      kind: "Electricity",
      day: 19675,
      value: 4821300,
    }]),
    ada.sees(page.perDay, "no use yet"),
    ada.sees(page.bill, undefined),
  ];
});

export const second =
  test("gives the use per day after the second reading", (t) => {
    const ada = t.owner("Ada");
    const page = MeterReadings({});
    return [
      ada.fills(field("Number on the meter"), "4821.3"),
      ada.presses(button("Save")),
      wait({ days: 20 }),
      ada.sees(
        page.verdict,
        "Type the number. The drums show it as the meter does.",
      ),
      ada.fills(field("Number on the meter"), "5021.3"),
      ada.sees(
        page.verdict,
        "200.0 kWh since Nov 14, 2023, or 10.0 kWh a day.",
      ),
      ada.presses(button("Save")),
      ada.sees(page.perDay, "10.0 kWh a day"),
      ada.sees(
        page.comparison,
        "The same weeks last year are not known yet.",
      ),
    ];
  });

export const wrongDigits = test("finds a typing error", (t) => {
  const ada = t.owner("Ada");
  const page = MeterReadings({
    readings: [
      { kind: "Electricity", day: 19585, value: 4221300 },
      { kind: "Electricity", day: 19645, value: 4821300 },
    ],
  });
  return [
    // Lower than the last one.
    ada.fills(field("Number on the meter"), "4721.3"),
    ada.sees(
      page.verdict,
      "That is less than the 4,821.3 on Oct 15, 2023. Check the digits. Is the meter new?",
    ),
    ada.presses(button("Save")).refused("handler"),
    // A digit too many.
    ada.fills(field("Number on the meter"), "512130"),
    ada.sees(
      page.verdict,
      "This meter has 5 black digits. Put a point before the red ones.",
    ),
    ada.presses(button("Save")).refused("handler"),
    ada.fills(field("Number on the meter"), "512130.0"),
    ada.sees(
      page.verdict,
      "This meter has 5 black digits. Is there one too many?",
    ),
    ada.fills(field("Number on the meter"), "5121.35"),
    ada.sees(page.verdict, "This meter has 1 red digit."),
    ada.fills(field("Number on the meter"), "about 5121"),
    ada.sees(page.verdict, "Type only digits and one point."),
    ada.presses(button("Save")).refused("handler"),
    ada.lacks(button("It is right, save it")),
    // A program can say that it is sure, and the number stays wrong.
    ada.sends(page.save, { sure: true }).refused("handler"),
    ada.sees(page.readings, (rows) => rows.length === 2),
  ];
});

export const odd = test("asks about a number that is much too high", (t) => {
  const ada = t.owner("Ada");
  const page = MeterReadings({
    readings: [
      { kind: "Electricity", day: 19585, value: 4221300 },
      { kind: "Electricity", day: 19645, value: 4821300 },
    ],
  });
  return [
    ada.fills(field("Number on the meter"), "6621.3"),
    ada.sees(
      page.verdict,
      "1,800.0 kWh since Oct 15, 2023, or 60.0 kWh a day. That is 6 times as much as usual. Check the digits.",
    ),
    // The Enter key does not answer the question.
    ada.sends(page.save, { sure: false }).refused("handler"),
    ada.sees(page.readings, (rows) => rows.length === 2),
    ada.presses(button("It is right, save it")),
    ada.sees(page.perDay, "60.0 kWh a day"),
    ada.lacks(button("It is right, save it")),
  ];
});

export const newMeter = test("goes on with a new meter at zero", (t) => {
  const ada = t.owner("Ada");
  const page = MeterReadings({
    readings: [
      { kind: "Electricity", day: 19585, value: 4221300 },
      { kind: "Electricity", day: 19645, value: 4821300 },
    ],
  });
  return [
    ada.fills(field("Number on the meter"), "12.5"),
    ada.presses(button("Save")).refused("handler"),
    ada.presses(control("checkbox", "This is a new meter")),
    ada.sees(
      page.verdict,
      "The use since Oct 15, 2023 stays unknown, because the old meter has no last number.",
    ),
    ada.fills(field("Last number of the old meter"), "4800"),
    ada.sees(
      page.verdict,
      "The old meter showed 4,821.3 on Oct 15, 2023. It cannot end with less.",
    ),
    ada.presses(button("Save")).refused("handler"),
    ada.fills(field("Last number of the old meter"), "5000"),
    // 178.7 on the old meter and 12.5 on the new one.
    ada.sees(
      page.verdict,
      "191.2 kWh since Oct 15, 2023, or 6.4 kWh a day.",
    ),
    ada.presses(button("Save")),
    ada.sees(page.perDay, "6.4 kWh a day"),
    wait({ days: 10 }),
    ada.fills(field("Number on the meter"), "112.5"),
    ada.presses(button("Save")),
    ada.sees(page.perDay, "10.0 kWh a day"),
    // Without the first reading of the new meter, 112.5 would be too low.
    ada.presses(button("Open Nov 14, 2023")),
    ada.presses(button("Remove this reading")).refused("handler"),
    ada.sees(page.readings, (rows) => rows.length === 4),
  ];
});

export const unknownEnd =
  test("leaves out the days before a new meter if its end is unknown", (t) => {
    const ada = t.owner("Ada");
    const page = MeterReadings({
      readings: [
        { kind: "Electricity", day: 19585, value: 4221300 },
        { kind: "Electricity", day: 19645, value: 4821300 },
      ],
    });
    return [
      ada.presses(control("checkbox", "This is a new meter")),
      ada.fills(field("Number on the meter"), "12.5"),
      ada.presses(button("Save")),
      ada.sees(page.perDay, "no use yet"),
      // The reading before it still has its use.
      ada.sees(page.bill, (euros) => euros !== undefined),
      // A new meter has only one first reading.
      ada.fills(field("Read on"), "2023-11-01"),
      ada.fills(field("Number on the meter"), "5"),
      ada.presses(control("checkbox", "This is a new meter")),
      ada.sees(
        page.verdict,
        "The new meter begins on Nov 14, 2023 already. Remove that reading first.",
      ),
      ada.presses(button("Save")).refused("handler"),
    ];
  });

export const forgotten = test("adds a reading that somebody forgot", (t) => {
  const ada = t.owner("Ada");
  const page = MeterReadings({
    readings: [
      { kind: "Electricity", day: 19585, value: 4221300 },
      { kind: "Electricity", day: 19675, value: 5121300 },
    ],
  });
  return [
    // The day after the number, as some people do.
    ada.sees(page.perDay, "10.0 kWh a day"),
    ada.presses(button("Open Nov 14, 2023")),
    ada.fills(field("Number on the meter"), "5200"),
    ada.fills(field("Read on"), "2023-10-15"),
    ada.sees(
      page.verdict,
      "That is more than the 5,121.3 after it, on Nov 14, 2023.",
    ),
    ada.presses(button("Save")).refused("handler"),
    ada.fills(field("Number on the meter"), "4521.3"),
    ada.presses(button("Save")),
    // 300 in the first 60 days, and 600 in the last 30.
    ada.sees(page.perDay, "20.0 kWh a day"),
    ada.sees(page.readings, (rows) => rows.length === 3),
    ada.presses(button("Go to today")),
    ada.sees(page.drums, "051213"),
    ada.lacks(button("Go to today")),
    // Before all others.
    ada.fills(field("Read on"), "2023-01-01"),
    ada.fills(field("Number on the meter"), "1000"),
    ada.sees(page.verdict, "This is the first reading."),
    ada.fills(field("Read on"), "2023-11-16"),
    ada.sees(page.verdict, "This day is still to come."),
    ada.presses(button("Save")).refused("handler"),
    // The field sends this while somebody types the year 2023, and keeps it.
    ada.fills(field("Read on"), "0202-11-14"),
    ada.sees(field("Read on").value, "0202-11-14"),
    ada.sees(page.verdict, "Write all four digits of the year."),
    ada.presses(button("Save")).refused("handler"),
  ];
});

export const tooLow =
  test("asks about a forgotten number that is too low", (t) => {
    const ada = t.owner("Ada");
    const page = MeterReadings({
      readings: [
        { kind: "Electricity", day: 19248, value: 1000000 },
        { kind: "Electricity", day: 19448, value: 3000000 },
        { kind: "Electricity", day: 19670, value: 5220000 },
      ],
    });
    return [
      ada.fills(field("Read on"), "2023-11-04"),
      // 5100 was meant.
      ada.fills(field("Number on the meter"), "3100"),
      ada.sees(
        page.verdict,
        "100.0 kWh since Apr 1, 2023, or 0.5 kWh a day. That leaves 424.0 kWh a day until Nov 9, 2023. Check the digits.",
      ),
      ada.sends(page.save, { sure: false }).refused("handler"),
      ada.fills(field("Number on the meter"), "5100"),
      ada.sees(
        page.verdict,
        "2,100.0 kWh since Apr 1, 2023, or 9.7 kWh a day.",
      ),
      ada.presses(button("Save")),
      ada.sees(page.perDay, "24.0 kWh a day"),
    ];
  });

export const yearly =
  test("does not take a year's average for some weeks", (t) => {
    const ada = t.owner("Ada");
    const page = MeterReadings({
      readings: [
        // 10 m³ a day in a whole year, and 25 in four cold weeks.
        { kind: "Gas", day: 19282, value: 1000000 },
        { kind: "Gas", day: 19647, value: 4650000 },
        { kind: "Gas", day: 19675, value: 5350000 },
        // 516 days without a reading, which last year has a part of.
        { kind: "Electricity", day: 18947, value: 1000000 },
        { kind: "Electricity", day: 19159, value: 3000000 },
        { kind: "Electricity", day: 19675, value: 8220000 },
        // One reading a year can be compared with the year before.
        { kind: "Water", day: 18945, value: 1000 },
        { kind: "Water", day: 19310, value: 74000 },
        { kind: "Water", day: 19675, value: 110500 },
      ],
    });
    return [
      ada.sees(page.comparison, "The same weeks last year are not known yet."),
      ada.presses(button("Gas")),
      ada.sees(page.perDay, "25.0 m³ a day"),
      ada.sees(page.comparison, "The same weeks last year are not known yet."),
      ada.presses(button("Water")),
      ada.sees(page.comparison, "50% less than in the same weeks last year."),
    ];
  });

export const corrects = test("corrects, removes and brings back", (t) => {
  const ada = t.owner("Ada");
  const page = MeterReadings({
    readings: [{ kind: "Electricity", day: 19645, value: 4821300 }],
  });
  return [
    ada.fills(field("Number on the meter"), "5121.3"),
    ada.presses(button("Save")),
    ada.fills(field("Number on the meter"), "5021.3"),
    ada.presses(button("Correct this reading")),
    ada.sees(page.readings, [{ value: 4821300 }, { value: 5021300 }]),
    ada.presses(button("Remove this reading")),
    ada.sees(page.readings, [{ value: 4821300 }]),
    ada.lacks(button("Remove this reading")),
    ada.presses(button("Save")),
    ada.sees(page.readings, [{ value: 4821300 }, { value: 5021300 }]),
  ];
});

export const bill = test("estimates the bill with last year's use", (t) => {
  const ada = t.owner("Ada");
  const page = MeterReadings({
    readings: [
      // 10 kWh a day from April 2022 to April 2023, and then 12.
      { kind: "Electricity", day: 19083, value: 1000000 },
      { kind: "Electricity", day: 19448, value: 4650000 },
      { kind: "Electricity", day: 19675, value: 7374000 },
      { kind: "Gas", day: 19675, value: 1000 },
    ],
  });
  return [
    ada.sees(page.comparison, "20% more than in the same weeks last year."),
    ada.sees(page.nextBill, "Apr 1, 2024"),
    // 2,724 kWh are read. 137 days follow with 10 and 2 days with 12. So these
    // are 4,118 kWh for €0.34, and 12 months for €12.
    ada.sees(page.bill, 1544),
    ada.sends(
      page.setPrice,
      ({ read }) => ({ meter: read(page.meters)[0], value: "0,50" }),
    ),
    ada.sees(page.bill, 2203),
    ada.sends(
      page.setFee,
      ({ read }) => ({ meter: read(page.meters)[0], value: "0" }),
    ),
    ada.sees(page.bill, 2059),
    ada.sends(
      page.setPrice,
      ({ read }) => ({ meter: read(page.meters)[0], value: "cheap" }),
    ).refused("handler"),
    ada.sends(
      page.setBilled,
      ({ read }) => ({ meter: read(page.meters)[0], value: "2023-11-01" }),
    ),
    ada.sends(
      page.setMonths,
      ({ read }) => ({ meter: read(page.meters)[0], value: "1" }),
    ),
    ada.sees(page.nextBill, "Dec 1, 2023"),
    // Six days before the day of the month on which a bill begins.
    ada.sends(
      page.setBilled,
      ({ read }) => ({ meter: read(page.meters)[0], value: "2023-01-20" }),
    ),
    ada.sees(page.nextBill, "Nov 20, 2023"),
    ada.presses(button("Gas")),
    ada.sees(page.bill, undefined),
  ];
});

export const meters = test("keeps the three meters apart", (t) => {
  const ada = t.owner("Ada");
  const page = MeterReadings({});
  return [
    ada.fills(field("Number on the meter"), "4821.3"),
    ada.presses(button("Save")),
    ada.presses(button("Water")),
    ada.sees(page.drums, "00000000"),
    ada.fills(field("Number on the meter"), "212.045"),
    ada.sees(page.drums, "00212045"),
    ada.presses(button("Save")),
    wait({ days: 10 }),
    ada.fills(field("Number on the meter"), "215.045"),
    ada.presses(button("Save")),
    ada.sees(page.perDay, "300 liters a day"),
    ada.presses(button("Electricity")),
    ada.sees(page.perDay, "no use yet"),
  ];
});

export const together = test("lets two people read, and one only look", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.reader("Cleo");
  const page = MeterReadings({
    readings: [{ kind: "Electricity", day: 19645, value: 4821300 }],
  });
  return [
    ada.fills(field("Number on the meter"), "5121.3"),
    // What Ada types is only on her page.
    ben.sees(page.drums, "048213"),
    ben.fills(field("Number on the meter"), "5021.3"),
    ben.presses(button("Save")),
    ada.sees(page.perDay, "6.7 kWh a day"),
    // Both read on the same day, so this corrects Ben's number.
    ada.presses(button("Correct this reading")),
    ben.sees(page.perDay, "10.0 kWh a day"),
    cleo.sees(page.perDay, "10.0 kWh a day"),
    cleo.fills(field("Number on the meter"), "5300"),
    cleo.presses(button("Correct this reading")).refused("role"),
    cleo.sends(page.remove, ({ read }) => ({ reading: read(page.readings)[0] }))
      .refused("role"),
    ada.sees(page.readings, (rows) => rows.length === 2),
  ];
});

export const pages = test("turns to the older readings", (t) => {
  const ada = t.owner("Ada");
  const page = MeterReadings({
    readings: [
      { kind: "Electricity", day: 19605, value: 1000000 },
      { kind: "Electricity", day: 19615, value: 1100000 },
      { kind: "Electricity", day: 19625, value: 1200000 },
      { kind: "Electricity", day: 19635, value: 1300000 },
      { kind: "Electricity", day: 19645, value: 1400000 },
      { kind: "Electricity", day: 19655, value: 1500000 },
    ],
  });
  return [
    ada.lacks(button("Open Sep 5, 2023")),
    // A second press before the page has changed.
    ada.sends(page.turn, { by: 5 }),
    ada.sends(page.turn, { by: 5 }),
    ada.presses(button("Open Sep 5, 2023")),
    ada.sees(page.drums, "010000"),
    ada.presses(button("Gas")),
    ada.presses(button("Electricity")),
    ada.lacks(button("Open Sep 5, 2023")),
  ];
});

export const digits = test("takes the digits of another meter", (t) => {
  const ada = t.owner("Ada");
  const page = MeterReadings({
    readings: [{ kind: "Electricity", day: 19645, value: 14821300 }],
  });
  return [
    ada.fills(field("Black digits"), "6"),
    ada.fills(field("Red digits"), "0"),
    ada.sees(page.drums, "014821"),
    ada.fills(field("Number on the meter"), "114,921.0"),
    ada.sees(page.verdict, "Type only digits and one point."),
    ada.fills(field("Number on the meter"), "14921.0"),
    ada.sees(
      page.verdict,
      "This meter has no red digits. Leave out the point.",
    ),
    // 14,821 has five digits.
    ada.sends(
      page.setDigits,
      ({ read }) => ({ meter: read(page.meters)[0], whole: "4" }),
    ).refused("handler"),
    ada.sends(
      page.setDigits,
      ({ read }) => ({ meter: read(page.meters)[0], whole: "99" }),
    ).refused("handler"),
    // A period without a month would never end.
    ada.sends(
      page.setMonths,
      ({ read }) => ({ meter: read(page.meters)[0], value: "0" }),
    ).refused("handler"),
  ];
});

export const full = test("keeps the page small enough to open", (t) => {
  const ada = t.owner("Ada");
  const page = Full({});
  return [
    ada.sends(page.fill, { count: 499 }),
    ada.sends(page.typeNumber, { value: "600" }),
    ada.sends(page.save, { sure: false }),
    ada.sees(page.count, 500),
    // A correction still works.
    ada.sends(page.typeNumber, { value: "601" }),
    ada.sends(page.save, { sure: false }),
    wait({ days: 1 }),
    ada.sends(page.typeNumber, { value: "602" }),
    ada.sends(page.save, { sure: false }).refused("handler"),
    ada.sees(page.count, 500),
  ];
});
