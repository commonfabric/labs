/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Follows the owner's private panels through their controls. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import { Home } from "./main.tsx";

/** A new session starts with empty drafts and reads the saved journal. */
export const journal =
  test("records a thought once and keeps it across sessions", (t) => {
    const owner = t.owner("Owner");
    const reopened = owner.session("Reopened");
    const visitor = t.writer("Visitor");
    const home = Home({ owner });
    return [
      owner.presses(control("tab", "Self", home)),
      owner.sees(control("p", "", home).count, 0),
      owner.fills(field("Journal entry", home), "Quiet morning"),
      owner.presses(button("Add entry", home)),
      owner.sees(field("Journal entry", home).value, ""),
      owner.presses(button("Add entry", home)),
      owner.fills(field("Journal entry", home), "  "),
      owner.presses(button("Add entry", home)),
      owner.sees(field("Journal entry", home).value, "  "),
      owner.sees(control("p", "", home).textContent, "Quiet morning"),
      reopened.lacks(field("Journal entry", home)),
      reopened.presses(control("tab", "Self", home)),
      reopened.sees(field("Journal entry", home).value, ""),
      reopened.sees(control("p", "", home).textContent, "Quiet morning"),
      reopened.presses(control("tab", "Agent runs", home)),
      reopened.sees(control("p", "", home).textContent, "No agent runs yet."),
      visitor.sees(control("p", "", home).textContent, "Home unavailable"),
    ];
  });

/** A local label names a space that has no address yet. */
export const labels =
  test("adds a trimmed local label once and removes it", (t) => {
    const owner = t.owner("Owner");
    const home = Home({
      owner,
      directory: [{ label: "Private" }],
    });
    return [
      owner.fills(field("Space label", home), "  "),
      owner.presses(field("Space label", home)),
      owner.sees(button("Remove space", home).count, 0),
      owner.fills(field("Space label", home), " Local "),
      owner.presses(field("Space label", home)),
      owner.sees(field("Space label", home).value, ""),
      owner.presses(field("Space label", home)),
      owner.sees(button("Remove space", home).count, 1),
      owner.sees(control("span", "", home).all.textContent, [
        "Private",
        "Local · Local label",
        "Pattern URL for new spaces. Leave empty for system default.",
      ]),
      owner.presses(button("Remove space", home)),
      owner.sees(control("span", "", home).all.textContent, [
        "Private",
        "Pattern URL for new spaces. Leave empty for system default.",
      ]),
    ];
  });

/** A piece belongs to the space that was open when it was created. */
export const pieces = test("creates notes and tasks in the open space", (t) => {
  const owner = t.owner("Owner");
  const home = Home({
    owner,
    spaces: [
      { did: "workspace", name: "Office", membershipId: "", role: "" },
      { did: "second", name: "School", membershipId: "", role: "" },
    ],
  });
  return [
    owner.presses(button("Office", home)),
    owner.sees(control("p", "", home).all.textContent, [
      "No pieces yet.",
      "No pieces saved for sharing.",
      "Press Enter to add a local label. Creating a space requires the host.",
    ]),
    owner.presses(button("New note", home)),
    owner.sees(control("cf-card", "", home).count, 0),
    owner.fills(field("Piece title", home), " Plan "),
    owner.presses(button("New note", home)),
    owner.sees(field("Piece title", home).value, ""),
    owner.presses(button("New note", home)),
    owner.sees(control("cf-card", "", home).count, 1),
    owner.lacks(button("Complete", home)),
    owner.fills(field("Piece title", home), "Buy tea"),
    owner.presses(button("New task", home)),
    owner.sees(control("cf-card", "", home).count, 2),
    owner.presses(button("Complete", home)),
    owner.lacks(button("Complete", home)),
    owner.presses(button("Reopen", home)),
    owner.sees(button("Complete", home).count, 1),
    owner.presses(button("Close", home)),
    owner.lacks(field("Piece title", home)),
    owner.presses(button("School", home)),
    owner.sees(control("cf-card", "", home).count, 0),
    owner.sees(control("p", "", home).all.textContent, [
      "No pieces yet.",
      "No pieces saved for sharing.",
      "Press Enter to add a local label. Creating a space requires the host.",
    ]),
  ];
});

/** A favorite follows its piece's title and keeps its own tag and place. */
export const favorites =
  test("lists a favorite once with its trimmed tag", (t) => {
    const owner = t.owner("Owner");
    const home = Home({
      owner,
      spaces: [{
        did: "workspace",
        name: "Office",
        membershipId: "",
        role: "",
      }],
      pieces: [{
        did: "workspace",
        title: "Plan",
        summary: "Draft",
        task: false,
        done: false,
      }],
    });
    return [
      owner.presses(button("Office", home)),
      owner.presses(button("Favorite", home)),
      owner.presses(button("Favorite", home)),
      owner.presses(control("tab", "Favorites", home)),
      owner.sees(control("article", "", home).count, 1),
      owner.fills(field("Tag", home), " Work "),
      owner.presses(button("Set tag", home)),
      owner.sees(control("article", "", home).count, 1),
      owner.sees(control("p", "", home).textContent, "Draft"),
      owner.presses(button("Remove", home)),
      owner.sees(control("article", "", home).count, 0),
    ];
  });

/** The setting follows the person, and a draft follows the session. */
export const settings =
  test("keeps the default pattern address across sessions", (t) => {
    const owner = t.owner("Owner");
    const second = owner.session("Second");
    const home = Home({ owner });
    return [
      owner.fills(field("Default App Pattern URL", home), "/app"),
      owner.fills(field("Space label", home), "Draft"),
      second.sees(field("Default App Pattern URL", home).value, "/app"),
      second.sees(field("Space label", home).value, ""),
      second.fills(field("Default App Pattern URL", home), ""),
      owner.sees(field("Default App Pattern URL", home).value, ""),
    ];
  });

/** Each membership state has a different number of rows. */
export const catalog =
  test("filters social spaces by membership, kind and text", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Home({
      owner,
      shared: [
        {
          title: "Studio",
          did: "social-0",
          host: "South",
          kind: "chat",
          membership: "saved",
          revision: 1,
          receipt: "",
        },
        {
          title: "Class",
          did: "social-1",
          host: "North",
          kind: "loom",
          membership: "saved",
          revision: 1,
          receipt: "",
        },
        {
          title: "Team",
          did: "social-2",
          host: "South",
          kind: "chat",
          membership: "saved",
          revision: 1,
          receipt: "",
        },
        {
          title: "Old",
          did: "social-3",
          host: "South",
          kind: "chat",
          membership: "deleted",
          revision: 1,
          receipt: "",
        },
        {
          title: "Future",
          did: "social-4",
          host: "South",
          kind: "chat",
          membership: "future",
          revision: 1,
          receipt: "",
        },
        {
          title: "Book club",
          did: "social-5",
          host: "South",
          kind: "chat",
          membership: "offered",
          revision: 1,
          receipt: "",
        },
      ],
    });
    return [
      visitor.sees(control("p", "", home).textContent, "Home unavailable"),
      visitor.sees(control("article", "", home).count, 0),
      owner.presses(control("tab", "Chats", home)),
      owner.sees(control("strong", "", home).all.textContent, [
        "space",
        "Studio",
        "Team",
      ]),
      owner.sees(control("code", "", home).all.textContent, [
        "social-0",
        "social-2",
      ]),
      owner.presses(control("tab", "Social spaces", home)),
      owner.sees(control("article", "", home).count, 3),
      owner.sees(button("Archive", home).count, 3),
      owner.presses(button("Looms", home)),
      owner.sees(control("article", "", home).count, 1),
      owner.fills(field("Find a social space", home), "  noRTh "),
      owner.sees(control("article", "", home).count, 1),
      owner.presses(button("All types", home)),
      owner.sees(control("article", "", home).count, 1),
      owner.presses(button("Archive", home)),
      owner.sees(control("article", "", home).count, 0),
      owner.fills(field("Find a social space", home), ""),
      owner.sees(control("article", "", home).count, 2),
      owner.fills(field("Find a social space", home), "social-2"),
      owner.sees(control("article", "", home).count, 1),
      owner.fills(field("Find a social space", home), "absent"),
      owner.sees(control("article", "", home).count, 0),
      owner.fills(field("Find a social space", home), ""),
      owner.presses(button("Archived", home)),
      owner.sees(button("Restore", home).count, 1),
      owner.presses(button("Deleted", home)),
      owner.sees(control("article", "", home).count, 1),
      owner.lacks(button("Restore", home)),
      owner.lacks(button("Archive", home)),
      owner.presses(button("Other states", home)),
      owner.sees(control("article", "", home).count, 2),
      owner.lacks(button("Archive", home)),
    ];
  });
