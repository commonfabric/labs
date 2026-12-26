import { button, test } from "@commonfabric/pattern-language/test";

import Plant from "./main.tsx";
import Rows from "./rows.fixture.tsx";

export const shows = test("relatives see what the owner decided", (t) => {
  const tom = t.owner("Tom");
  const nadia = t.writer("Nadia");
  const plant = Plant({ path: "5", started: "201909" });
  return [
    // Nobody but the owner decides, and a town is needed.
    nadia.sends(plant.settle, { level: 2, person: "Nadia" }).refused("role"),
    tom.sends(plant.settle, { level: 1, person: "Tom" }).refused("handler"),
    tom.sends(plant.writeTown, { detail: { value: " Hackney " } }),
    nadia.sees(plant.towns, 0),
    tom.sends(plant.settle, { level: 1, person: "Tom" }),
    nadia.sees(plant.name, ""),
    nadia.sees(plant.towns, 1),
    tom.sends(plant.settle, { level: 2, person: "Tom" }),
    nadia.sees(plant.name, "Tom"),
    // Nothing is left when the owner changes their mind.
    tom.sends(plant.settle, { level: 0, person: "Tom" }),
    nadia.sees(plant.name, ""),
    nadia.sees(plant.towns, 0),
    // A person without a profile writes a name.
    tom.sends(plant.settle, { level: 2, person: "" }).refused("handler"),
    tom.sends(plant.writeName, { detail: { value: "T." } }),
    tom.sends(plant.settle, { level: 2, person: "" }),
    nadia.sees(plant.name, "T."),
  ];
});

export const limits = test("values that do not exist are refused", (t) => {
  const ada = t.owner("Ada");
  const first = Plant({ started: "198703" });
  const second = Plant({ path: "5", started: "201909" });
  const last = Plant({ path: "111111111111", started: "202612" });
  return [
    ada.sends(first.choosePot, { pot: 5 }).refused("handler"),
    ada.sends(first.choosePot, { pot: 1.5 }).refused("handler"),
    ada.sends(first.choosePot, { pot: 4 }),
    ada.sends(first.writeTown, { detail: { value: "Peckham" } }),
    ada.sends(first.settle, { level: 3, person: "Ada" }).refused("handler"),
    ada.sends(first.settle, { level: -1, person: "Ada" }).refused("handler"),
    ada.sends(first.settle, { level: 0.5, person: "Ada" }).refused("handler"),
    // The first plant has no mother.
    ada.sends(first.adopt, { target: first }).refused("handler"),
    ada.sends(first.link, { place: 0, on: "201909" }).refused("handler"),
    ada.sends(first.link, { place: 9, on: "201909" }).refused("handler"),
    ada.sends(first.link, { place: 1.5, on: "201909" }).refused("handler"),
    // A page can be linked only as the cutting that it is.
    ada.sends(first.link, { place: 4, on: "201909", target: second })
      .refused("handler"),
    ada.sends(first.link, { place: 5, on: "201909", target: first })
      .refused("handler"),
    ada.sends(first.link, { place: 8, on: "201909" }),
    ada.sends(first.cut, { message: "Tom" }).refused("handler"),
    // A path has room for twelve cuttings.
    ada.sends(last.cut, { message: "Tom" }).refused("handler"),
    ada.sends(last.link, { place: 1, on: "202612" }).refused("handler"),
  ];
});

/**
 * The test runner refuses an export that reads through more than one other
 * instance, so this family has two pages.
 */
export const linked = test("one family across two pages", (t) => {
  const ada = t.owner("Ada");
  const nadia = t.writer("Nadia");
  const first = Plant({ started: "198703" });
  const second = Plant({ path: "5", started: "201909" });
  const third = Plant({ path: "52", started: "202612" });
  return [
    // A plant can be linked only with the one it was cut from.
    ada.sends(third.adopt, { target: first }).refused("handler"),
    nadia.sends(second.adopt, { target: first }).refused("role"),
    ada.sends(second.adopt, { target: first }),
    nadia.sees(second.relatives, 1),
    // The first plant hears of the others when its own page is linked.
    nadia.sees(first.relatives, 0),
    ada.sends(first.link, { place: 5, on: "201909", target: second }),
    nadia.sees(first.relatives, 1),
    ada.sends(first.writeTown, { detail: { value: "Peckham" } }),
    ada.sends(first.settle, { level: 1, person: "Ada" }),
    nadia.sees(second.towns, 1),
    ada.sends(second.writeTown, { detail: { value: "Dalston" } }),
    ada.sends(second.settle, { level: 1, person: "Ada" }),
    nadia.sees(first.towns, 2),
    ada.sends(second.mourn, { dead: true }),
    nadia.sees(first.relatives, 0),
    nadia.sees(first.towns, 1),
    // A cutting without a page is not counted.
    ada.sends(first.cut, { message: "Nadia" }),
    nadia.sees(second.relatives, 1),
  ];
});

export const asks = test("a visitor asks for a cutting and gets one", (t) => {
  const tom = t.owner("Tom");
  const nadia = t.writer("Nadia");
  const sam = t.writer("Sam");
  const plant = Plant({ path: "5", started: "201909" });
  const slip = Plant({ path: "51", started: "202001" });
  const other = Plant({ path: "61", started: "202001" });
  return [
    nadia.sends(plant.ask, { person: "Nadia" }).refused("handler"),
    nadia.lacks(button("Tell the family that I give cuttings", plant)),
    tom.presses(button("Tell the family that I give cuttings", plant)),
    nadia.sends(plant.writeWords, { detail: { value: "A north window." } }),
    // A visitor without a profile writes a name.
    nadia.sends(plant.ask, { person: "" }).refused("handler"),
    nadia.sends(plant.writeName, { detail: { value: "Nadia" } }),
    nadia.sends(plant.ask, { person: "" }),
    nadia.sends(plant.ask, { person: "Nadia" }).refused("handler"),
    nadia.sends(plant.cut, { message: "me" }).refused("role"),
    // Only the owner can read who asked, and what they wrote.
    sam.sees(plant.letters, []),
    nadia.sees(plant.letters, []),
    tom.sees(plant.letters, [{ name: "Nadia", words: "A north window." }]),
    tom.sends(
      plant.cutFor,
      ({ read }) => ({ letter: read(plant.letters)[0] }),
    ),
    tom.sends(
      plant.cutFor,
      ({ read }) => ({ letter: read(plant.letters)[0] }),
    ).refused("handler"),
    // Whoever has made a page for a cutting is not offered another one.
    tom.sends(plant.prepare, { seed: "seed", ids: "1,2,3,4,5" }),
    nadia.sends(plant.take, { place: 1 }),
    nadia.presses(button("It is another one", plant)),
    // The page belongs to the family once the owner recognizes it.
    nadia.sends(plant.rooted, { root: "", subjects: [], target: other })
      .refused("handler"),
    nadia.sends(plant.rooted, { root: "", subjects: [], target: slip }),
    nadia.sends(plant.take, { place: 1 }),
    nadia.lacks(button("It is another one", plant)),
    nadia.sends(plant.rooted, { root: "", subjects: [], target: slip })
      .refused("handler"),
    nadia.sees(plant.claims, []),
    nadia.sees(plant.relatives, 0),
    tom.sends(
      plant.recognize,
      ({ read }) => ({ claim: read(plant.claims)[0] }),
    ),
    tom.sends(
      plant.recognize,
      ({ read }) => ({ claim: read(plant.claims)[0] }),
    ).refused("handler"),
    nadia.sees(plant.relatives, 1),
    sam.sends(plant.rooted, { root: "", subjects: [], target: slip })
      .refused("handler"),
  ];
});

export const again = test("a visitor can ask for another cutting", (t) => {
  const tom = t.owner("Tom");
  const nadia = t.writer("Nadia");
  const plant = Plant({ path: "5", started: "201909" });
  const slip = Plant({ path: "51", started: "202001" });
  return [
    tom.sends(plant.offer, { gives: true }),
    nadia.sends(plant.ask, { person: "Nadia" }),
    nadia.lacks(button("Ask for a cutting", plant)),
    tom.sends(
      plant.cutFor,
      ({ read }) => ({ letter: read(plant.letters)[0] }),
    ),
    // The cutting is there, but Nadia has not made its page.
    nadia.lacks(button("Ask for a cutting", plant)),
    nadia.sends(plant.rooted, { root: "", subjects: [], target: slip }),
    nadia.sends(plant.writeName, { detail: { value: "Nadia" } }),
    nadia.presses(button("Ask for a cutting", plant)),
    nadia.lacks(button("Ask for a cutting", plant)),
  ];
});

export const failed = test("a visitor whose cutting did not root", (t) => {
  const tom = t.owner("Tom");
  const nadia = t.writer("Nadia");
  const sam = t.writer("Sam");
  const plant = Rows({ path: "5", started: "201909" });
  return [
    tom.sends(plant.offer, { gives: true }),
    nadia.sends(plant.ask, { person: "Nadia" }),
    sam.sends(plant.ask, { person: "Sam" }),
    tom.sends(
      plant.cutFor,
      ({ read }) => ({ letter: read(plant.letters)[0] }),
    ),
    tom.sends(plant.uncut, ({ read }) => ({ cut: read(plant.cuts)[0] })),
    // Only the request of that visitor is gone.
    tom.sees(plant.cuts, []),
    tom.sees(plant.asks, [{ answered: false }]),
    sam.sends(plant.ask, { person: "Sam" }).refused("handler"),
    nadia.sends(plant.ask, { person: "Nadia" }),
  ];
});

export const troubles = test("insects and the end of a plant", (t) => {
  const tom = t.owner("Tom");
  const nadia = t.writer("Nadia");
  const plant = Plant({ path: "5", started: "201909" });
  return [
    tom.sends(plant.warn, { pest: "", months: 3 }).refused("handler"),
    tom.sends(plant.suspect, { pest: "thrips" }),
    nadia.sends(plant.warn, { pest: "thrips", months: 3 }).refused("role"),
    tom.sends(plant.warn, { pest: "thrips", months: 3 }),
    nadia.sends(plant.mourn, { dead: true }).refused("role"),
    tom.sends(plant.mourn, { dead: true }),
    tom.sends(plant.cut, { message: "Nadia" }).refused("handler"),
    tom.lacks(button("Tell the family that I give cuttings", plant)),
  ];
});
