/** Renders the first option and ranks lunch choices by vetoes and approvals. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Subject from "./main.tsx";

/** The host changes and clears votes, then removes an option and resets. */
export const voting =
  test("renders missing and present values through the complete vote sequence", (t) => {
    const owner = t.owner("Ada");
    const subject = Subject({});
    return [
      owner.sees(subject.name, "Cozy lunch poll"),
      owner.sees(subject.question, "Where should we eat?"),
      owner.fills(control("heading", "Where should we eat?"), ""),
      owner.sees(subject.userCount, 0),
      owner.sees(subject.isJoined, false),
      owner.fills(control("status", "minimal nullable: null"), ""),
      owner.presses(button("Join")),
      owner.sees(subject.userCount, 0),
      owner.sees(subject.myName, ""),
      owner.sends(subject.joinAs, { name: " Ada " }),
      owner.sees(subject.userCount, 1),
      owner.sees(subject.users, [{ name: "Ada", color: "#2f8a64" }]),
      owner.sees(subject.myName, "Ada"),
      owner.sees(subject.adminName, "Ada"),
      owner.sees(subject.isJoined, true),
      owner.sees(subject.isAdmin, true),
      owner.sends(subject.joinAs, { name: "Bo" }),
      owner.sees(subject.userCount, 1),
      owner.sees(subject.users, [{ name: "Ada", color: "#2f8a64" }]),
      owner.sees(subject.myName, "Ada"),
      owner.sees(subject.adminName, "Ada"),
      owner.sees(subject.isJoined, true),
      owner.sees(subject.isAdmin, true),
      owner.sends(subject.addOption, { title: "  " }),
      owner.sends(subject.addOption, { title: "Sushi" }),
      owner.sends(subject.addOption, { title: "Tacos" }),
      owner.sees(subject.optionCount, 2),
      owner.sees(subject.options, [{ title: "Sushi", addedByName: "Ada" }, {
        title: "Tacos",
        addedByName: "Ada",
      }]),
      owner.fills(control("status", "minimal nullable: Sushi"), ""),
      owner.fills(control("note", "#2 Tacos added by Ada"), ""),
      owner.presses(button("Love Sushi")),
      owner.sees(subject.voteCount, 1),
      owner.sees(subject.votes, [{ voteType: "green" }]),
      owner.sees(subject.options, [{
        green:
          "background-color: #22c55e; color: white; font-weight: bold; border: 2px solid #16a34a;",
        yellow: "opacity: 0.4;",
      }, { green: "" }]),
      owner.presses(button("Love Sushi")),
      owner.sees(subject.voteCount, 0),
      owner.sees(subject.options, [{ green: "" }, { title: "Tacos" }]),
      owner.lacks(button("Clear Sushi")),
      owner.presses(button("Maybe Sushi")),
      owner.sees(subject.votes, [{ voteType: "yellow" }]),
      owner.presses(button("Veto Sushi")),
      owner.presses(button("Love Tacos")),
      owner.sees(subject.voteCount, 2),
      owner.sees(subject.votes, [{ voteType: "red" }, { voteType: "green" }]),
      owner.sees(
        subject.votes,
        (
          { read },
        ) => [{ optionId: read(subject.options)[0].id }, {
          optionId: read(subject.options)[1].id,
        }],
      ),
      owner.sees(subject.options, [{
        red:
          "background-color: #ef4444; color: white; font-weight: bold; border: 2px solid #dc2626;",
      }, { title: "Tacos" }]),
      owner.fills(control("note", "#1 Tacos added by Ada"), ""),
      owner.fills(control("note", "#2 Sushi added by Ada"), ""),
      owner.presses(button("Clear Sushi")),
      owner.sees(subject.voteCount, 1),
      owner.sees(subject.votes, [{ voteType: "green" }]),
      owner.sees(subject.options, [{ red: "" }, { title: "Tacos" }]),
      owner.presses(button("Veto Sushi")),
      owner.sees(subject.voteCount, 2),
      owner.sees(subject.options, [{
        red:
          "background-color: #ef4444; color: white; font-weight: bold; border: 2px solid #dc2626;",
      }, { title: "Tacos" }]),
      owner.sends(subject.removeOption, { optionId: "missing" }),
      owner.presses(button("Remove Sushi")),
      owner.sees(subject.optionCount, 1),
      owner.sees(subject.options, [{ title: "Tacos" }]),
      owner.sees(subject.voteCount, 1),
      owner.sees(
        subject.votes,
        ({ read }) => [{ optionId: read(subject.options)[0].id }],
      ),
      owner.lacks(button("Love Sushi")),
      owner.fills(control("status", "minimal nullable: Tacos"), ""),
      owner.presses(button("Reset votes")),
      owner.sees(subject.voteCount, 0),
      owner.sees(subject.optionCount, 1),
    ];
  });
/** The anonymous vote catches accidental clearing by an unjoined user. */
export const guest =
  test("guards voting before join and management after guest join", (t) => {
    const owner = t.owner("Bo");
    const subject = Subject({
      users: [{ name: "Ada", color: "#2f8a64", joinedAt: 0 }],
      adminName: "Ada",
      options: [{ id: "o1", title: "Sushi", addedByName: "Ada" }],
      votes: [{ voterName: "Ada", optionId: "o1", voteType: "green" }, {
        voterName: "",
        optionId: "o1",
        voteType: "yellow",
      }],
    });
    return [
      owner.lacks(button("Love Sushi")),
      owner.sends(subject.castVote, { optionId: "o1", voteType: "green" }),
      owner.sends(subject.clearMyVote, { optionId: "o1" }),
      owner.sees(subject.voteCount, 2),
      owner.sees(subject.isJoined, false),
      owner.sends(subject.joinAs, { name: "Ada" }),
      owner.sees(subject.isJoined, false),
      owner.sends(subject.joinAs, { name: "Bo" }),
      owner.sees(subject.userCount, 2),
      owner.sees(subject.users, [{ name: "Ada" }, {
        name: "Bo",
        color: "#c2573a",
      }]),
      owner.sees(subject.myName, "Bo"),
      owner.sees(subject.adminName, "Ada"),
      owner.sees(subject.isJoined, true),
      owner.sees(subject.isAdmin, false),
      owner.sends(subject.addOption, { title: "Pizza" }),
      owner.sends(subject.removeOption, { optionId: "o1" }),
      owner.sends(subject.resetVotes, {}),
      owner.sees(subject.optionCount, 1),
      owner.sees(subject.voteCount, 2),
      owner.fills(control("status", "minimal nullable: Sushi"), ""),
      owner.lacks(button("Remove Sushi")),
    ];
  });

/** Enter both drafts through their rendered fields and check the reader boundary. */
export const forms =
  test("submits drafts and refuses a reader's reset", (t) => {
    const owner = t.owner("Ada");
    const reader = t.reader("Rae");
    const subject = Subject({});
    return [
      owner.fills(field("Your name"), " Ada "),
      owner.presses(button("Join")),
      owner.sees(subject.isAdmin, true),
      owner.sees(subject.myName, "Ada"),
      owner.fills(field("Option"), " Soup "),
      owner.presses(button("Add")),
      owner.sees(subject.options, [{ title: "Soup", addedByName: "Ada" }]),
      owner.presses(button("Love Soup")),
      reader.sees(subject.voteCount, 1),
      reader.sends(subject.resetVotes, {}).refused("policy"),
      owner.sees(subject.voteCount, 1),
    ];
  });
