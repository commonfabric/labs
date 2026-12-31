import { test } from "@commonfabric/pattern-language/test";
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
