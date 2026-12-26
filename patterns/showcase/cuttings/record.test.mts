import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  adviceOf,
  ancestors,
  bare,
  bloomsOf,
  find,
  givers,
  type Leaf,
  levelOf,
  living,
  MOST,
  nameOf,
  pathOf,
  potOf,
  record,
  relation,
  rows,
  sound,
  steps,
  townOf,
  towns,
  warnedBy,
} from "./record.ts";
import { firstOf, layout } from "./plate.ts";

/** A plant with a page whose owner shows everything. */
function plant(path: string, more: Partial<Leaf> = {}): string {
  return record({
    path,
    started: "200001",
    ended: "",
    since: "",
    level: 2,
    gives: false,
    pot: 1,
    blooms: false,
    page: true,
    pest: "",
    name: `Owner ${path}`,
    town: "",
    advice: "",
    ...more,
  });
}

/** The paths in the text, in order. */
function paths(text: string): string[] {
  return rows(text).map(pathOf);
}

describe("record", () => {
  it("keeps every field at its place", () => {
    const [r] = rows(plant("52", { town: "Hackney", advice: "Rain water." }));
    expect(pathOf(r)).toBe("52");
    expect(nameOf(r)).toBe("Owner 52");
    expect(townOf(r)).toBe("Hackney");
    expect(adviceOf(r)).toBe("Rain water.");
  });

  it("cannot be split or lengthened by what an owner writes", () => {
    const text = plant("5", {
      name: `Tom\n${plant("6")}`,
      advice: "x".repeat(500),
    });
    expect(paths(text)).toEqual(["5"]);
    expect(rows(text)[0].length).toBe(rows(bare("5", "200001"))[0].length);
  });
});

describe("record with a level or a pot that does not exist", () => {
  for (const wrong of [10, -1, 1.5, NaN]) {
    it(`writes 0 for ${wrong} and keeps the other fields at their places`, () => {
      const [r] = rows(plant("5", { level: wrong, pot: wrong, blooms: true }));
      expect(levelOf(r)).toBe(0);
      expect(potOf(r)).toBe(0);
      expect(bloomsOf(r)).toBe(true);
      expect(nameOf(r)).toBe("Owner 5");
      expect(paths(sound(`${r}\n`, "5"))).toEqual(["5"]);
    });
  }
});

describe("sound", () => {
  it("drops plants that do not belong to the branch", () => {
    const text = plant("5") + plant("51") + plant("6") + plant("") +
      "not a record\n";
    expect(paths(sound(text, "5"))).toEqual(["5", "51"]);
  });
});

describe("ancestors", () => {
  it("lists the line from the first plant to the mother", () => {
    const text = plant("52") + plant("") + plant("6") + plant("5");
    expect(paths(ancestors(text, "521"))).toEqual(["", "5", "52"]);
  });
});

describe("living and towns", () => {
  it("count living plants with a page, and each town once", () => {
    const text = plant("", { town: "Peckham" }) +
      plant("1", { town: "Leeds" }) + plant("2", { town: "Leeds" }) +
      plant("3", { town: "Cork", ended: "201001" }) + bare("4", "202001");
    expect(living(text)).toBe(3);
    expect(towns(text)).toBe(2);
  });
});

describe("towns", () => {
  it("counts a town that is a part of another one's name", () => {
    const text = plant("", { town: "A|B" }) + plant("1", { town: "B" });
    expect(towns(text)).toBe(2);
  });
});

describe("relation", () => {
  const cases: [string, string, string, number][] = [
    ["52", "52", "this plant", 0],
    ["52", "5", "mother", 1],
    ["52", "", "grandmother", 2],
    ["521", "", "great-grandmother", 3],
    ["5", "52", "daughter", 1],
    ["5", "521", "granddaughter", 2],
    ["52", "51", "sister", 2],
    ["52", "6", "aunt", 3],
    ["521", "6", "great-aunt", 4],
    ["6", "52", "niece", 3],
    ["52", "61", "cousin", 4],
    ["521", "61", "cousin once removed", 5],
    ["521", "611", "second cousin", 6],
  ];
  for (const [mine, other, name, far] of cases) {
    it(`seen from "${mine}", "${other}" is: ${name}`, () => {
      expect(relation(mine, other)).toBe(name);
      expect(steps(mine, other)).toBe(far);
    });
  }
});

describe("warnedBy", () => {
  const line = plant("", { started: "198703" }) +
    plant("5", { started: "201909", since: "202605", pest: "thrips" });

  it("warns about cuttings that were taken since then", () => {
    const text = line + plant("52", { started: "202605" });
    expect(pathOf(warnedBy(text, "52"))).toBe("5");
  });

  it("does not warn about older cuttings", () => {
    const text = line + plant("52", { started: "202604" });
    expect(warnedBy(text, "52")).toBe("");
  });

  it("does not warn the plant itself", () => {
    expect(warnedBy(line, "5")).toBe("");
  });
});

describe("givers", () => {
  it("lists the nearest first and leaves out the dead and the hidden", () => {
    const text = plant("", { gives: true }) + plant("5", { gives: true }) +
      plant("6", { gives: true }) + plant("51", { gives: true, level: 0 }) +
      plant("53", { gives: true, ended: "202001" }) +
      plant("52", { gives: true });
    expect(paths(givers(text, "52"))).toEqual(["5", "", "6"]);
  });
});

describe("layout", () => {
  const text = plant("", { started: "198703" }) + plant("1") + plant("5") +
    plant("51") + plant("52") + plant("6");

  it("puts each plant into a lane of its own, the own branch at the left", () => {
    const drawn = rows(layout(text, "52"));
    const lanes = drawn.map((r) => Number(r.slice(212, 214)));
    expect(new Set(lanes).size).toBe(6);
    const at = (path: string) =>
      Number(find(layout(text, "52"), path).slice(212, 214));
    expect(at("5")).toBeLessThan(at(""));
    expect(at("52")).toBeLessThan(at("5"));
    expect(at("6")).toBeGreaterThan(at(""));
  });

  it("shows the whole line to the own plant in a family that is too large", () => {
    const large = plant("", { started: "198703" }) + plant("1") +
      "12345678".split("").flatMap((a) =>
        ["", ..."12345678"].map((b) => plant(`1${a}${b}`))
      ).join("") + plant("5") + plant("52");
    const shown = paths(layout(large, "52"));
    expect(shown.length).toBe(MOST);
    expect(shown).toEqual(expect.arrayContaining(["", "5", "52"]));
  });

  it("says in every record when the first plant was bought", () => {
    expect(new Set(rows(layout(text, "52")).map(firstOf))).toEqual(
      new Set(["198703"]),
    );
  });
});
