/** Supplies the weather in place of a service, and checks what hangs on the line. */

import { button, mock, test, wait } from "@commonfabric/pattern-language/test";
import WhatToWear from "./main.tsx";

export const followsForecast = test("waits, then follows the forecast", (t) => {
  const ada = t.owner("Ada");
  const page = WhatToWear({});
  return [
    // `time` is a field that the page does not declare. A real answer has many.
    mock("weather", {
      ok:
        '{"current":{"time":"09:00","apparent_temperature":6.4},"daily":{"precipitation_probability_max":[85]}}',
    }),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.waiting, false),
    ada.sees(page.degrees, 6),
    ada.sees(page.rain, true),
    ada.sees(page.today, [
      "Umbrella",
      "Flannel shirt",
      "Raincoat",
      "Jeans",
      "Rubber boots",
    ]),
  ];
});

export const worksWithoutService =
  test("asks the person if nobody answers", (t) => {
    const ada = t.owner("Ada");
    const page = WhatToWear({});
    return [
      mock("weather", { error: "Timeout" }),
      ada.sees(page.waiting, true),
      wait(1),
      ada.sees(page.problem, "Timeout"),
      ada.sees(page.today, [
        "Flannel shirt",
        "Denim jacket",
        "Jeans",
        "Sneakers",
      ]),
      ada.presses(button("freezing")),
      ada.sees(page.problem, undefined),
      ada.sees(page.today, [
        "Wool hat",
        "Thermal shirt",
        "Down coat",
        "Lined trousers",
        "Winter boots",
      ]),
      ada.presses(button("cold")),
      ada.presses(button("and raining")),
      ada.sees(page.rain, true),
      // The event says what is true now, so the same answer twice changes nothing.
      ada.sends(page.setRain, { rain: true }),
      ada.sees(page.rain, true),
    ];
  });

export const asksAgain = test("asks again after a quarter of an hour", (t) => {
  const ada = t.owner("Ada");
  const page = WhatToWear({});
  return [
    mock("weather", { ok: "We are closed today." }),
    mock("weather", {
      ok:
        '{"current":{"apparent_temperature":28},"daily":{"precipitation_probability_max":[0]}}',
    }),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.problem, "Decode"),
    wait({ minutes: 15 }),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.problem, undefined),
    ada.sees(page.degrees, 28),
  ];
});

export const washes =
  test("takes the next shirt while one is in the wash", (t) => {
    const ada = t.owner("Ada");
    const page = WhatToWear({});
    return [
      ada.presses(button("warm")),
      ada.sees(page.today, ["White T-shirt", "Linen shorts", "Sneakers"]),
      ada.presses(button("Wash White T-shirt")),
      ada.sees(page.today, ["Green T-shirt", "Linen shorts", "Sneakers"]),
      ada.presses(button("White T-shirt is clean")),
      ada.sees(page.today, ["White T-shirt", "Linen shorts", "Sneakers"]),
    ];
  });

export const twoPeople =
  test("keeps a town and a feeling for each person", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const page = WhatToWear({});
    return [
      mock("weather", {
        ok:
          '{"current":{"apparent_temperature":17},"daily":{"precipitation_probability_max":[10]}}',
      }),
      mock("weather", {
        ok:
          '{"current":{"apparent_temperature":-4},"daily":{"precipitation_probability_max":[20]}}',
      }),
      ada.sees(page.waiting, true),
      wait(1),
      ada.sees(page.degrees, 17),
      ben.presses(button("Oslo")),
      ben.sees(page.waiting, true),
      wait(1),
      ben.sees(page.degrees, -4),
      ada.sees(page.degrees, 17),
      ada.presses(button("hot")),
      ada.sees(page.degrees, 30),
      ben.sees(page.degrees, -4),
      // Choosing a town goes back to its forecast.
      ada.presses(button("Lisbon")),
      ada.sees(page.degrees, 17),
    ];
  });

export const addsTown = test("adds a town by its coordinates", (t) => {
  const ada = t.owner("Ada");
  const page = WhatToWear({});
  return [
    ada.sends(page.addTown, { text: "Porto" }).refused("handler"),
    // Latitude and longitude in the wrong order, and a number with two points.
    ada.sends(page.addTown, { text: "Seattle -122.33 47.61" })
      .refused("handler"),
    ada.sends(page.addTown, { text: "Porto 41.1.5 -8.61" }).refused("handler"),
    ada.sends(page.addTown, { text: "Porto 41.15 -8.61" }),
    ada.presses(button("Porto")),
    ada.sees(page.waiting, true),
  ];
});

export const removesTowns =
  test("goes back to the first town when a chosen one is removed", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const page = WhatToWear({
      towns: [
        { name: "Lisbon", latitude: "38.72", longitude: "-9.14" },
        { name: "Oslo", latitude: "59.91", longitude: "10.75" },
      ],
    });
    return [
      ada.presses(button("Oslo")),
      ben.presses(button("Oslo")),
      ben.sees(page.town, "Oslo"),
      ada.presses(button("Remove Oslo")),
      ada.sees(page.town, "Lisbon"),
      ben.sees(page.town, "Lisbon"),
      // Nobody has chosen Lisbon, so a second quick press removes nothing.
      ada.lacks(button("Remove Lisbon")),
      ada.presses(button("Lisbon")),
      ada.presses(button("Remove Lisbon")),
      // Without a town the page asks nobody and still shows clothes.
      ben.sees(page.town, undefined),
      ben.sees(page.waiting, false),
      ben.sees(page.problem, undefined),
      ben.sees(page.degrees, 15),
      ben.sends(page.addTown, { text: "Porto 41.15 -8.61" }),
      ada.sees(page.town, "Porto"),
      ada.sees(page.waiting, true),
    ];
  });

export const givesAway = test("wears nothing that was given away", (t) => {
  const ada = t.owner("Ada");
  const page = WhatToWear({
    clothes: [
      { name: "Old hat", kind: "hat", color: "red", gone: true },
      { name: "Jeans", kind: "trousers", color: "blue" },
    ],
  });
  return [
    ada.presses(button("freezing")),
    ada.sees(page.today, ["Jeans"]),
  ];
});
