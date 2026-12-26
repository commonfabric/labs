import { button, field, test } from "@commonfabric/pattern-language/test";
import Shop from "./main.tsx";
import Profile from "./profile.fixture.tsx";

export const corrects = test("Lena corrects the forecast", (t) => {
  const samina = t.owner("Samina");
  const lena = t.writer("Lena");
  const card = Profile({});
  const shop = Shop({ owners: [samina], profile: card });
  return [
    // Without a profile, nobody opens the shop or looks after anything.
    samina.sends(shop.openShop, { day: 20766 }).refused("handler"),
    samina.sends(card.rename, { displayName: "Samina" }),
    samina.sends(shop.openShop, { day: 20766 }),
    samina.sees(
      shop.weeks,
      (all) => all.length === 12 && all[5].dates === "14 to 20 December",
    ),
    lena.sends(shop.take, ({ read }) => ({
      assumption: read(shop.assumptions)[0],
    })).refused("handler"),
    lena.sends(card.rename, { displayName: "Lena" }),
    lena.presses(button("Sign in as Lena", shop)),
    lena.sends(shop.take, ({ read }) => ({
      assumption: read(shop.assumptions)[0],
    })),
    // Only Lena can see this one, so only Lena changes it.
    samina.sends(shop.count, ({ read }) => ({
      assumption: read(shop.assumptions)[0],
      value: 90,
    })).refused("handler"),
    samina.sends(shop.settle, ({ read }) => ({
      assumption: read(shop.assumptions)[0],
      value: 90,
    })).refused("handler"),
    lena.sends(shop.count, ({ read }) => ({
      assumption: read(shop.assumptions)[0],
      value: 22,
    })),
    samina.lacks(button("Use 22%", shop)),
    lena.presses(button("Use 22%", shop)),
    samina.sees(shop.assumptions, (all) => all[0].value === 22),
    samina.sees(
      shop.forecasts,
      (all) =>
        all.length === 2 &&
        all[1].by === "Lena" &&
        all[1].change ===
          "Commuters who buy bread with their coffee: 40% → 22%",
    ),
  ];
});

export const tries = test("a trial is for one person until it is used", (t) => {
  const samina = t.owner("Samina");
  const lena = t.writer("Lena");
  const card = Profile({});
  const shop = Shop({ owners: [samina], profile: card });
  return [
    samina.sends(card.rename, { displayName: "Samina" }),
    samina.sends(shop.openShop, { day: 20766 }),
    lena.sends(card.rename, { displayName: "Lena" }),
    lena.sends(shop.take, ({ read }) => ({
      assumption: read(shop.assumptions)[0],
    })),
    lena.presses(
      button("What if? Commuters who buy bread with their coffee", shop),
    ),
    lena.fills(field("Commuters who buy bread with their coffee", shop), "30"),
    samina.lacks(button("Use 30% for everybody", shop)),
    samina.sees(shop.assumptions, (all) => all[0].value === 40),
    lena.presses(button("Use 30% for everybody", shop)),
    samina.sees(
      shop.assumptions,
      (all) => all[0].value === 30 && all[0].text === "30%",
    ),
  ];
});

export const wages = test("only the owners read the wages", (t) => {
  const samina = t.owner("Samina");
  const lena = t.writer("Lena");
  const card = Profile({});
  const shop = Shop({ owners: [samina], profile: card });
  return [
    samina.sends(card.rename, { displayName: "Samina" }),
    samina.sends(shop.openShop, { day: 20766 }),
    lena.sends(shop.setPay, { value: 1 }).refused("handler"),
    samina.fills(field("Wages for a week, in euros", shop), "1e999"),
    samina.presses(button("Write it down", shop)).refused("handler"),
    samina.fills(field("Wages for a week, in euros", shop), "3150"),
    samina.presses(button("Write it down", shop)),
    samina.sees(shop.wages, (all) => all.length === 1 && all[0].value === 3150),
    lena.lacks(field("Wages for a week, in euros", shop)),
    // The page still works for Lena after the wages are there.
    lena.presses(button("Show me an example", shop)),
  ];
});

export const till = test("the till's export replaces a week", (t) => {
  const samina = t.owner("Samina");
  const lena = t.writer("Lena");
  const card = Profile({});
  const shop = Shop({ owners: [samina], profile: card });
  return [
    samina.sends(card.rename, { displayName: "Samina" }),
    samina.sends(shop.openShop, { day: 20766 }),
    samina.sees(shop.weeks, (all) => all[5].total === 7213),
    lena.presses(button("Show me an example", shop)),
    lena.presses(button("Read it in", shop)),
    samina.sees(
      shop.weeks,
      (all) => all[5].total === 7278 && all[5].days === 7,
    ),
    lena.sends(shop.paste, {
      text: "2026-12-21;148;1032,50\nTotal;148;1032.50",
    }),
    samina.sees(
      shop.weeks,
      (all) => all[6].total === 1032.5 && all[6].days === 1,
    ),
    // A day on which the shop was closed is a day of the week too.
    lena.sends(shop.paste, {
      text:
        "2026-12-21;148;1000\n2026-12-22;148;1000\n2026-12-23;148;1000\n2026-12-24;148;1000\n2026-12-25;0;0.00\n2026-12-26;148;1000\n2026-12-27;148;1000",
    }),
    samina.sees(
      shop.weeks,
      (all) => all[6].total === 6000 && all[6].days === 7,
    ),
    lena.sends(shop.paste, { text: "hello" }).refused("handler"),
  ];
});
