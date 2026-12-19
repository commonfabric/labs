/** Exercises the shell callback after proposal review and across tabs. */

import { test, wait } from "@commonfabric/pattern-language/test";

import { Delivery } from "./starts.fixture.tsx";

/** A direct chat draft supplies no grants when a group is created. */
export const group = test("creates a group for its creator alone", (t) => {
  const ada = t.owner("Ada");
  const bea = t.writer("Bea");
  const other = ada.session("Second tab");
  const manager = Delivery({
    proposals: [{ session: 0, title: "Garden", direct: false, recipient: bea }],
  });
  return [
    ada.sends(manager.prepareNext, undefined),
    ada.sends(
      manager.created,
      ({ read }) => ({
        root: "cf://localhost/a/~root",
        subjects: [{ role: "writer", subject: read(manager.recipient) }],
      }),
    ).refused("handler"),
    ada.sees(manager.requests, []),
    ada.sends(manager.created, {
      root: "cf://localhost/a/~root",
      subjects: [],
    }),
    ada.sees(manager.rooms, [{ title: "Garden", direct: false }]),
    ada.sees(manager.requests, [{ root: "cf://localhost/a/~root" }]),
    ada.sees(manager.startOutcomes, [{ root: "cf://localhost/a/~root" }]),
    other.sees(manager.startOutcomes, []),
  ];
});

/** Successful starts in different tabs share a retry record only. */
export const sessions =
  test("keeps each tab's starts in its own order", (t) => {
    const ada = t.owner("Ada");
    const other = ada.session("Laptop");
    const bea = t.owner("Bea");
    const manager = Delivery({
      proposals: [{ session: 0, title: "Garden", direct: false }],
    });
    return [
      ada.sends(manager.prepareNext, undefined),
      ada.sends(manager.created, {
        root: "cf://localhost/one/~root",
        subjects: [],
      }),
      other.sends(manager.prepareNext, undefined),
      other.sends(manager.created, {
        root: "cf://localhost/two/~root",
        subjects: [],
      }),
      ada.sees(manager.requests, [{ root: "cf://localhost/one/~root" }, {
        root: "cf://localhost/two/~root",
      }]),
      ada.sees(manager.startOutcomes, [{ root: "cf://localhost/one/~root" }]),
      other.sees(manager.startOutcomes, [{ root: "cf://localhost/two/~root" }]),
      ada.sees(manager.selected, "cf://localhost/one/~root"),
      other.sees(manager.selected, "cf://localhost/two/~root"),
      bea.sees(manager.requests, []),
      bea.sees(manager.startOutcomes, []),
      other.sends(manager.created, {
        root: "cf://localhost/one/~root",
        subjects: [],
      }),
      other.sees(manager.startOutcomes, [{ root: "cf://localhost/two/~root" }]),
      ada.sees(manager.startOutcomes, [{ root: "cf://localhost/one/~root" }]),
      ada.sees(manager.requests, [{ root: "cf://localhost/one/~root" }, {
        root: "cf://localhost/two/~root",
      }]),
    ];
  });

/** The first completion dates a request, including across retries. */
export const age =
  test("prunes only requests older than five days on a completion", (t) => {
    const ada = t.owner("Ada");
    const manager = Delivery({
      proposals: [{ session: 0, title: "Garden", direct: false }],
    });
    return [
      ada.sends(manager.prepareNext, undefined),
      ada.sends(manager.created, {
        root: "cf://localhost/one/~root",
        subjects: [],
      }),
      wait({ days: 5 }),
      ada.sends(manager.created, {
        root: "cf://localhost/one/~root",
        subjects: [],
      }),
      ada.sends(manager.prepareNext, undefined),
      ada.sends(manager.created, {
        root: "cf://localhost/two/~root",
        subjects: [],
      }),
      ada.sees(manager.requests, [{ root: "cf://localhost/one/~root" }, {
        root: "cf://localhost/two/~root",
      }]),
      wait({ seconds: 1 }),
      ada.sends(manager.prepareNext, undefined),
      ada.sends(manager.created, {
        root: "cf://localhost/three/~root",
        subjects: [],
      }),
      ada.sees(manager.requests, [{ root: "cf://localhost/two/~root" }, {
        root: "cf://localhost/three/~root",
      }]),
    ];
  });

/** Tie-breaking follows commit order even when the clock stays fixed. */
export const cap =
  test("keeps the latest 100 requests and 16 session outcomes", (t) => {
    const ada = t.owner("Ada");
    const manager = Delivery({});
    return [
      ada.sends(manager.batch, {
        roots: ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"],
      }),
      ada.sends(manager.batch, {
        roots: ["10", "11", "12", "13", "14", "15", "16", "17", "18", "19"],
      }),
      ada.sends(manager.batch, {
        roots: ["20", "21", "22", "23", "24", "25", "26", "27", "28", "29"],
      }),
      ada.sends(manager.batch, {
        roots: ["30", "31", "32", "33", "34", "35", "36", "37", "38", "39"],
      }),
      ada.sends(manager.batch, {
        roots: ["40", "41", "42", "43", "44", "45", "46", "47", "48", "49"],
      }),
      ada.sends(manager.batch, {
        roots: ["50", "51", "52", "53", "54", "55", "56", "57", "58", "59"],
      }),
      ada.sends(manager.batch, {
        roots: ["60", "61", "62", "63", "64", "65", "66", "67", "68", "69"],
      }),
      ada.sends(manager.batch, {
        roots: ["70", "71", "72", "73", "74", "75", "76", "77", "78", "79"],
      }),
      ada.sends(manager.batch, {
        roots: ["80", "81", "82", "83", "84", "85", "86", "87", "88", "89"],
      }),
      ada.sends(manager.batch, {
        roots: ["90", "91", "92", "93", "94", "95", "96", "97", "98", "99"],
      }),
      ada.sends(manager.batch, { roots: ["100"] }),
      ada.sees(
        manager.requests,
        (rows) =>
          rows.length === 100 && rows[0].root === "1" &&
          rows[99].root === "100",
      ),
      ada.sees(
        manager.startOutcomes,
        (rows) =>
          rows.length === 16 && rows[0].root === "100" &&
          rows[15].root === "85",
      ),
    ];
  });

/** Only a direct chat may start with a grant, to its reviewed writer. */
export const direct = test("requires the reviewed direct chat grant", (t) => {
  const ada = t.owner("Ada");
  const bea = t.writer("Bea");
  const manager = Delivery({
    proposals: [{
      session: 0,
      title: "Direct chat",
      direct: true,
      recipient: bea,
    }],
  });
  return [
    ada.sends(manager.prepareNext, undefined),
    ada.sends(manager.created, {
      root: "cf://localhost/direct/~root",
      subjects: [],
    }).refused(
      "handler",
    ),
    ada.sends(manager.created, ({ read }) => ({
      root: "cf://localhost/direct/~root",
      subjects: [{ role: "owner", subject: read(manager.recipient) }],
    })).refused("handler"),
    ada.sees(manager.requests, []),
    ada.sends(manager.created, ({ read }) => ({
      root: "cf://localhost/direct/~root",
      subjects: [{ role: "writer", subject: read(manager.recipient) }],
    })),
    ada.sees(manager.requests, [{ root: "cf://localhost/direct/~root" }]),
  ];
});
