import { test, wait } from "@commonfabric/pattern-language/test";
import { PatternIndex } from "./main.ts";

/** A sender lists a publication, and readers get the fields a reader verifies. */
export const shares = test("a sender lists a publication", (t) => {
  const ada = t.owner("Ada");
  const pat = t.sender("Pat");
  const rae = t.reader("Rae");
  const eve = t.stranger("Eve");
  const index = PatternIndex({});
  return [
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: " Tally counter ",
      description: "Counts up by a chosen step.",
      tags: ["counting", "example"],
      parents: [{
        space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
        lineage:
          "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
        publisher: "did:peer:3zQmc5nADByahzVUbApQBCAQph4Rv2rQU4yjNXRrsq5e5jNJ",
        number: 2,
      }],
    }),
    rae.sees(index.publications, [{
      history: [],
      lineage:
        "abababababababababababababababababababababababababababababababab",
      name: "Tally counter",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      tags: ["counting", "example"],
    }]),
    ada.sees(index.cards, [{
      name: "Tally counter",
      number: 1,
      description: "Counts up by a chosen step.",
      featured: false,
      parents: [{
        lineage:
          "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
        number: 2,
      }],
    }]),
    rae.sees(index.matches, [{ name: "Tally counter" }]).given("tall"),
    rae.sees(index.matches, [{ name: "Tally counter" }]).given("count"),
    rae.sees(index.matches, [{ name: "Tally counter" }]).given("chosen step"),
    rae.sees(index.matches, []).given("zebra"),
    eve.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "efefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefef",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "Uninvited",
    }).refused("not-found"),
  ];
});

/** A later release replaces the statement and keeps the whole history. */
export const releases = test("a later release continues the history", (t) => {
  const ada = t.owner("Ada");
  const pat = t.sender("Pat");
  const mal = t.sender("Mal");
  const index = PatternIndex({});
  return [
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "Tally counter",
    }),
    mal.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "Free money",
    }).refused("handler"),
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "bb",
      name: "Tally counter",
    }).refused("handler"),
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "bb",
      history: ["cc"],
      name: "Tally counter",
    }).refused("handler"),
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "bb",
      history: ["aa"],
      name: "Tally",
      tags: ["counting"],
    }),
    ada.sees(index.publications, [{
      history: ["aa"],
      name: "Tally",
      release: "bb",
      tags: ["counting"],
    }]),
    ada.sees(index.cards, [{ name: "Tally", number: 2 }]),
    // The same release again changes only the card.
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "bb",
      name: "Tally two",
    }),
    ada.sees(index.publications, [{
      history: ["aa"],
      name: "Tally two",
      release: "bb",
      tags: [],
    }]),
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmc5nADByahzVUbApQBCAQph4Rv2rQU4yjNXRrsq5e5jNJ",
      release: "bb",
      name: "Tally two",
    }).refused("handler"),
    mal.sends(index.unshare, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
    }).refused("handler"),
    pat.sends(index.unshare, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
    }),
    ada.sees(index.publications, []),
  ];
});

/** A listing that no reader could verify is refused whole. */
export const malformed = test("a malformed listing is refused", (t) => {
  const ada = t.owner("Ada");
  const pat = t.sender("Pat");
  const index = PatternIndex({});
  return [
    pat.sends(index.share, {
      space: "cf://elsewhere/did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZU",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "Tally counter",
    }).refused("handler"),
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "ABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABAB",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "Tally counter",
    }).refused("handler"),
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "abc",
      name: "Tally counter",
    }).refused("handler"),
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "  ",
    }).refused("handler"),
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "Tally counter",
      tags: ["Has Spaces"],
    }).refused("handler"),
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:11111111",
      release: "aa",
      name: "Tally counter",
    }).refused("handler"),
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "Tally counter",
      parents: [{
        space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
        lineage: "cd",
        publisher: "did:peer:3zQmc5nADByahzVUbApQBCAQph4Rv2rQU4yjNXRrsq5e5jNJ",
        number: 1,
      }],
    }).refused("handler"),
    ada.sees(index.publications, []),
  ];
});

/** Only an owner hides or features, and a hidden listing leaves every list. */
export const curates = test("an owner hides and features a listing", (t) => {
  const ada = t.owner("Ada");
  const wes = t.writer("Wes");
  const pat = t.sender("Pat");
  const index = PatternIndex({});
  return [
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "Tally counter",
    }),
    pat.sends(index.share, {
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      publisher: "did:peer:3zQmc5nADByahzVUbApQBCAQph4Rv2rQU4yjNXRrsq5e5jNJ",
      release: "dd",
      name: "Reading list",
    }),
    wes.sends(index.curate, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      hidden: true,
    }).refused("role"),
    ada.sends(index.curate, {
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      featured: true,
    }),
    wes.sees(index.cards, [
      { name: "Reading list", featured: true },
      { name: "Tally counter", featured: false },
    ]),
    wes.sees(index.publications, [
      { name: "Tally counter" },
      { name: "Reading list" },
    ]),
    ada.sends(index.curate, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      hidden: true,
      reason: "Holds a phone number.",
    }),
    wes.sees(index.publications, [{ name: "Reading list" }]),
    wes.sees(index.cards, [{ name: "Reading list" }]),
    wes.sees(index.matches, []).given("tally"),
    wes.sees(index.status, [{
      number: 1,
      hidden: true,
      reason: "Holds a phone number.",
      featured: false,
    }]).given({
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
    }),
    ada.sends(index.curate, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      hidden: false,
    }),
    wes.sees(index.publications, [
      { name: "Tally counter" },
      { name: "Reading list" },
    ]),
    wes.sees(index.status, [{ hidden: false, reason: "" }]).given({
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
    }),
    ada.sends(index.curate, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      hidden: true,
    }),
    // Withdrawing and sharing again would undo the hide.
    pat.sends(index.unshare, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
    }).refused("handler"),
    ada.sends(index.curate, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      remove: true,
    }),
    wes.sees(index.status, []).given({
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
    }),
    wes.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "Tally, shared again",
    }),
    wes.sees(index.cards, [
      { name: "Reading list", featured: true },
      { name: "Tally, shared again" },
    ]),
  ];
});

/** A sender counts once for a listing, whatever it sends and how often. */
export const signals = test("a sender signals once for a listing", (t) => {
  const ada = t.owner("Ada");
  const pat = t.sender("Pat");
  const rae = t.reader("Rae");
  const sam = t.sender("Sam");
  const eve = t.stranger("Eve");
  const index = PatternIndex({});
  return [
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "Tally counter",
      tags: ["counting"],
    }),
    pat.sends(index.share, {
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      publisher: "did:peer:3zQmc5nADByahzVUbApQBCAQph4Rv2rQU4yjNXRrsq5e5jNJ",
      release: "dd",
      name: "Reading list",
    }),
    ada.sees(index.cards, [
      { name: "Tally counter", seeded: 0, kept: 0 },
      { name: "Reading list", seeded: 0, kept: 0 },
    ]),
    rae.sends(index.signal, {
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      kind: "seeded",
    }),
    rae.sends(index.signal, {
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      kind: "seeded",
    }),
    ada.sees(index.cards, [
      { name: "Tally counter", seeded: 0, kept: 0 },
      { name: "Reading list", seeded: 1, kept: 0 },
    ]),
    // Dropping what the sender never kept changes nothing.
    sam.sends(index.signal, {
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      kind: "dropped",
    }),
    wait({ days: 3 }),
    rae.sends(index.signal, {
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      kind: "kept",
    }),
    sam.sends(index.signal, {
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      kind: "kept",
    }),
    sam.sends(index.signal, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      kind: "seeded",
    }),
    ada.sees(index.cards, [
      { name: "Tally counter", seeded: 1, kept: 0 },
      { name: "Reading list", seeded: 2, kept: 2 },
    ]),
    rae.sees(index.favorites, [
      { name: "Reading list", seeded: 2, kept: 2 },
      { name: "Tally counter", seeded: 1, kept: 0 },
    ]),
    rae.sees(index.matches, [{ name: "Reading list", seeded: 2, kept: 2 }])
      .given("reading"),
    // Another build from a listing leaves what its sender kept.
    rae.sends(index.signal, {
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      kind: "seeded",
    }),
    ada.sees(index.cards, [
      { name: "Tally counter" },
      { name: "Reading list", seeded: 2, kept: 2 },
    ]),
    rae.sends(index.signal, {
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      kind: "dropped",
    }),
    rae.sends(index.signal, {
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      kind: "dropped",
    }),
    ada.sees(index.cards, [
      { name: "Tally counter", seeded: 1, kept: 0 },
      { name: "Reading list", seeded: 2, kept: 1 },
    ]),
    eve.sends(index.signal, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      kind: "kept",
    }).refused("not-found"),
    // Signals leave the fields that a reader verifies as they were.
    rae.sees(index.publications, [{
      history: [],
      lineage:
        "abababababababababababababababababababababababababababababababab",
      name: "Tally counter",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      tags: ["counting"],
    }, {
      history: [],
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      name: "Reading list",
      publisher: "did:peer:3zQmc5nADByahzVUbApQBCAQph4Rv2rQU4yjNXRrsq5e5jNJ",
      release: "dd",
      space: "did:peer:3zQmYz6oqcjoosUJkUmy384ucqVjdKEnNN3mzQ6uHKCYAXd8",
      tags: [],
    }]),
  ];
});

/** A signal needs a listing that readers can see. */
export const unlisted = test("a signal for no listing is refused", (t) => {
  const ada = t.owner("Ada");
  const pat = t.sender("Pat");
  const rae = t.reader("Rae");
  const index = PatternIndex({});
  return [
    pat.sends(index.share, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
      release: "aa",
      name: "Tally counter",
    }),
    rae.sends(index.signal, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
      kind: "seeded",
    }).refused("handler"),
    rae.sends(index.signal, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      kind: "kept",
    }),
    ada.sends(index.curate, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      hidden: true,
    }),
    pat.sends(index.signal, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      kind: "seeded",
    }).refused("handler"),
    rae.sends(index.signal, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      kind: "dropped",
    }).refused("handler"),
    ada.sees(index.cards, []),
    // A hidden listing keeps its signals.
    ada.sends(index.curate, {
      space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
      lineage:
        "abababababababababababababababababababababababababababababababab",
      hidden: false,
    }),
    ada.sees(index.cards, [{ name: "Tally counter", seeded: 1, kept: 1 }]),
  ];
});

/** A full index takes no new sender, and a known one still changes its row. */
export const brimful =
  test("the index holds a bounded number of signals", (t) => {
    const ada = t.owner("Ada");
    const pat = t.sender("Pat");
    const rae = t.reader("Rae");
    const index = PatternIndex({ signaled: 9999 });
    return [
      pat.sends(index.share, {
        space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
        lineage:
          "abababababababababababababababababababababababababababababababab",
        publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
        release: "aa",
        name: "Tally counter",
      }),
      rae.sends(index.signal, {
        space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
        lineage:
          "abababababababababababababababababababababababababababababababab",
        kind: "seeded",
      }),
      pat.sends(index.signal, {
        space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
        lineage:
          "abababababababababababababababababababababababababababababababab",
        kind: "seeded",
      }).refused("handler"),
      rae.sends(index.signal, {
        space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
        lineage:
          "abababababababababababababababababababababababababababababababab",
        kind: "kept",
      }),
      ada.sees(index.cards, [{ name: "Tally counter", seeded: 1, kept: 1 }]),
      // A withdrawn listing takes its signals along, which makes room again.
      pat.sends(index.unshare, {
        space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
        lineage:
          "abababababababababababababababababababababababababababababababab",
      }),
      pat.sends(index.share, {
        space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
        lineage:
          "abababababababababababababababababababababababababababababababab",
        publisher: "did:peer:3zQmcPMtJC1Up2wzLYvakZDfaNLizQ1YT5QpVabfibAZVhjv",
        release: "aa",
        name: "Tally counter",
      }),
      ada.sees(index.cards, [{ name: "Tally counter", seeded: 0, kept: 0 }]),
      pat.sends(index.signal, {
        space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
        lineage:
          "abababababababababababababababababababababababababababababababab",
        kind: "seeded",
      }),
      rae.sends(index.signal, {
        space: "did:peer:3zQmbe8ZxHf3BJwTV2uyswJFnuDxjJGp2d84naZUYTvNJNMZ",
        lineage:
          "abababababababababababababababababababababababababababababababab",
        kind: "kept",
      }).refused("handler"),
      ada.sees(index.cards, [{ name: "Tally counter", seeded: 1, kept: 0 }]),
    ];
  });
