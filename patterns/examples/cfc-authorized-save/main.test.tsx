/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** A reviewed press commits only the current snapshot. */

import {
  button,
  control,
  controlTest,
  field,
} from "@commonfabric/pattern-language/test";

import AuthorizedSave from "./main.tsx";

/** A draft stays editable after each save. */
export const snapshots = controlTest("a draft edit never autosaves", (t) => {
  const alice = t.owner("Alice");
  const page = AuthorizedSave({});
  return [
    alice.sees(page.savedTitle, ""),
    alice.sees(page.name, "Authorized Save (empty)"),
    alice.sees(control("status", "Saved title").textContent, ""),
    alice.fills(field("Draft title"), "First title"),
    alice.sees(page.draftTitle, "First title"),
    alice.sees(
      button("Trusted save title")["data-ui-action"],
      "TrustedSaveTitle",
    ),
    alice.reviews(
      button("Trusted save title"),
      "TrustedSaveTitle",
      "TrustedSaveSurface",
      ["TrustedSaveSurface"],
    ),
    alice.sees(page.savedTitle, "First title"),
    alice.sees(page.name, "Authorized Save (First title)"),
    alice.sees(control("status", "Saved title").textContent, "First title"),
    alice.fills(field("Draft title"), "Second title"),
    alice.sees(page.draftTitle, "Second title"),
    alice.sees(page.savedTitle, "First title"),
    alice.sees(page.name, "Authorized Save (First title)"),
    alice.sees(control("status", "Saved title").textContent, "First title"),
    alice.reviews(
      button("Trusted save title"),
      "TrustedSaveTitle",
      "TrustedSaveSurface",
      ["TrustedSaveSurface"],
    ),
    alice.sees(page.savedTitle, "Second title"),
    alice.sees(page.name, "Authorized Save (Second title)"),
    alice.sees(control("status", "Saved title").textContent, "Second title"),
  ];
});

/** The shortcut cannot borrow a review from another button. */
export const untrusted = controlTest(
  "unsigned and mismatched saves leave the draft intact",
  (t) => {
    const alice = t.owner("Alice");
    const page = AuthorizedSave({});
    return [
      alice.fills(field("Draft title"), "Typed draft"),
      alice.sends(page.save, {}).refused("policy"),
      alice.sees(page.draftTitle, "Typed draft"),
      alice.sees(page.savedTitle, ""),
      alice.sees(page.name, "Authorized Save (empty)"),
      alice.sees(control("status", "Saved title").textContent, ""),
      alice.presses(button("Host save title")).refused("policy"),
      alice.sees(page.draftTitle, "Typed draft"),
      alice.sees(page.savedTitle, ""),
      alice.sees(page.name, "Authorized Save (empty)"),
      alice.sees(control("status", "Saved title").textContent, ""),
      alice.presses(button("Trusted save title")).refused("policy"),
      alice.reviews(
        button("Host save title"),
        "TrustedSaveTitle",
        "TrustedSaveSurface",
        ["TrustedSaveSurface"],
      ).refused("evidence"),
      alice.reviews(
        button("Trusted save title"),
        "Other",
        "TrustedSaveSurface",
        ["TrustedSaveSurface"],
      ).refused("evidence"),
      alice.reviews(button("Trusted save title"), "TrustedSaveTitle", "Other", [
        "TrustedSaveSurface",
      ]).refused("evidence"),
      alice.reviews(
        button("Trusted save title"),
        "TrustedSaveTitle",
        "TrustedSaveSurface",
        ["Other"],
      ).refused("evidence"),
      alice.sees(page.draftTitle, "Typed draft"),
      alice.sees(page.savedTitle, ""),
      alice.sees(page.name, "Authorized Save (empty)"),
      alice.sees(control("status", "Saved title").textContent, ""),
      alice.reviews(
        button("Trusted save title"),
        "TrustedSaveTitle",
        "TrustedSaveSurface",
        ["TrustedSaveSurface"],
      ),
      alice.sees(page.savedTitle, "Typed draft"),
      alice.sees(page.name, "Authorized Save (Typed draft)"),
      alice.sees(control("status", "Saved title").textContent, "Typed draft"),
    ];
  },
);
