/** Neighbors borrow, wait in line, come back late and take their tools home. */

import { button, field, test, wait } from "@commonfabric/pattern-language/test";

import Profile from "../../testing/profile.tsx";
import ToolLibrary from "./main.tsx";

export const line = test("the second of two people is next in line", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const shed = ToolLibrary({});
  return [
    ada.lacks(button("Borrow: Cordless drill")),
    ada.sends(shed.join, { name: "Ada" }),
    ben.sends(shed.join, { name: "Ben" }),
    ben.sends(shed.borrow, ({ read }) => ({ tool: read(shed.tools)[0].tool })),
    // Ada's page still showed a free drill when she pressed.
    ada.sends(shed.borrow, ({ read }) => ({ tool: read(shed.tools)[0].tool })),
    // Both press a second time. That changes nothing.
    ben.sends(shed.borrow, ({ read }) => ({ tool: read(shed.tools)[0].tool })),
    ada.sends(shed.borrow, ({ read }) => ({ tool: read(shed.tools)[0].tool })),
    ada.sees(
      shed.tools,
      (all) =>
        all[0].holder === "Ben" && all[0].left === 3 &&
        all[0].waiting === "Ada",
    ),
    // Borrowing again does not make a loan longer.
    wait({ days: 1 }),
    ben.sends(shed.borrow, ({ read }) => ({ tool: read(shed.tools)[0].tool })),
    ada.sees(shed.tools, (all) => all[0].left === 2),
    ada.sends(
      shed.bringBack,
      ({ read }) => ({ loan: read(shed.loans)[0] }),
    ).refused("handler"),
    ben.presses(button("It is back: Cordless drill")),
    ben.lacks(button("Borrow: Cordless drill")),
    wait({ days: 1 }),
    ada.presses(button("I have it now: Cordless drill")),
    // Her three days begin when she takes it.
    ben.sees(shed.tools, (all) => all[0].holder === "Ada" && all[0].left === 3),
    ada.presses(button("It is back: Cordless drill")),
    ben.sees(button("Borrow: Cordless drill").count, 1),
  ];
});

export const waits = test("somebody can leave the line", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const shed = ToolLibrary({});
  return [
    ada.sends(shed.join, { name: "Ada" }),
    ben.sends(shed.join, { name: "Ben" }),
    cleo.sends(shed.join, { name: "Cleo" }),
    ada.presses(button("Borrow: Spade")),
    ben.presses(button("Get in line: Spade")),
    cleo.presses(button("Get in line: Spade")),
    cleo.sees(shed.tools, (all) => all[3].waiting === "Ben, Cleo"),
    cleo.sees(shed.tools, (all) => all[3].ahead === 1),
    ada.presses(button("It is back: Spade")),
    // It is Ben's turn, and Cleo cannot pass him.
    cleo.lacks(button("I have it now: Spade")),
    cleo.sends(shed.borrow, ({ read }) => ({ tool: read(shed.tools)[3].tool })),
    ada.sees(shed.tools, (all) => all[3].holder === ""),
    ben.presses(button("Leave the line: Spade")),
    cleo.presses(button("I have it now: Spade")),
    ada.sees(shed.tools, (all) => all[3].holder === "Cleo"),
  ];
});

export const late = test("a tool comes back late", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const shed = ToolLibrary({});
  return [
    ada.sends(shed.join, { name: "Ada" }),
    ben.sends(shed.join, { name: "Ben" }),
    cleo.sends(shed.join, { name: "Cleo" }),
    ben.presses(button("Borrow: Wheelbarrow")),
    ada.presses(button("Get in line: Wheelbarrow")),
    ada.sees(shed.tools, (all) => all[5].turn === "Your turn in about 2 days"),
    wait({ days: 2 }),
    ada.sees(shed.tools, (all) => all[5].left === 0),
    wait({ days: 3 }),
    ada.sees(shed.tools, (all) => all[5].left === -3),
    cleo.presses(button("Get in line: Wheelbarrow")),
    ada.sees(
      shed.tools,
      (all) => all[5].turn === "You are next, when it is back",
    ),
    cleo.sees(shed.tools, (all) => all[5].turn === "Your turn in about 2 days"),
    ben.presses(button("It is back: Wheelbarrow")),
    ada.presses(button("I have it now: Wheelbarrow")),
    ben.sees(shed.tools, (all) => all[5].holder === "Ada" && all[5].left === 2),
  ];
});

export const home = test("an owner takes a tool home while it is lent", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const shed = ToolLibrary({});
  return [
    ada.sends(shed.join, { name: "Ada" }),
    ben.sends(shed.join, { name: "Ben" }),
    cleo.sends(shed.join, { name: "Cleo" }),
    cleo.fills(field("Another tool"), "Belt sander"),
    cleo.presses(field("Another tool")),
    ada.sees(shed.shown, (names) => names.length === 9),
    ben.presses(button("Borrow: Belt sander")),
    ada.presses(button("Get in line: Belt sander")),
    cleo.sends(shed.bringBack, ({ read }) => ({ loan: read(shed.loans)[1] }))
      .refused("handler"),
    ben.sends(
      shed.takeHome,
      ({ read }) => ({ tool: read(shed.tools)[8].tool, home: true }),
    ).refused("handler"),
    cleo.presses(button("Take home: Belt sander")),
    // Ben still has it. Ada no longer waits, and nobody new can.
    ben.sees(
      shed.tools,
      (all) => all[8].holder === "Ben" && all[8].waiting === "",
    ),
    ada.lacks(button("Get in line: Belt sander")),
    ada.sends(shed.borrow, ({ read }) => ({ tool: read(shed.tools)[8].tool }))
      .refused("handler"),
    cleo.lacks(button("Remove: Belt sander")),
    cleo.sends(shed.remove, ({ read }) => ({ tool: read(shed.tools)[8].tool }))
      .refused("handler"),
    // Ben puts it on her doorstep, and Cleo says so.
    cleo.presses(button("It is back: Belt sander")),
    ada.sees(shed.shown, (names) => names.length === 8),
    cleo.presses(button("Lend again: Belt sander")),
    ada.sees(button("Borrow: Belt sander").count, 1),
    cleo.sends(shed.remove, ({ read }) => ({ tool: read(shed.tools)[8].tool }))
      .refused("handler"),
    cleo.presses(button("Take home: Belt sander")),
    cleo.presses(button("Remove: Belt sander")),
    ada.sees(shed.tools, (all) => all.length === 8),
  ];
});

export const owners = test("only the owner changes a tool", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const grandpa = t.reader("Grandpa");
  const shed = ToolLibrary({});
  return [
    ada.sends(shed.join, { name: "Ada" }),
    ben.sends(
      shed.claim,
      ({ read }) => ({ tool: read(shed.tools)[1].tool, mine: true }),
    ).refused("handler"),
    ben.sends(shed.join, { name: "Ben" }),
    ben.presses(button("Mine: Tall ladder")),
    ada.lacks(button("Mine: Tall ladder")),
    ada.sends(
      shed.claim,
      ({ read }) => ({ tool: read(shed.tools)[1].tool, mine: false }),
    ).refused("handler"),
    ada.sends(
      shed.setDays,
      ({ read }) => ({ tool: read(shed.tools)[1].tool, days: "9" }),
    ).refused("handler"),
    ben.sends(
      shed.setDays,
      ({ read }) => ({ tool: read(shed.tools)[1].tool, days: "-2" }),
    ).refused("handler"),
    ben.fills(field("Days: Tall ladder"), "5"),
    ada.presses(button("Borrow: Tall ladder")),
    ben.sees(shed.tools, (all) => all[1].left === 5),
    ben.presses(button("Not mine: Tall ladder")),
    ada.sees(button("Mine: Tall ladder").count, 1),
    grandpa.sees(shed.tools, (all) => all[1].holder === "Ada"),
    grandpa.lacks(button("Borrow: Hand saw")),
    grandpa.sends(shed.join, { name: "Grandpa" }).refused("role"),
  ];
});

export const profiles = test("a neighbor appears as in their profile", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const profile = Profile({});
  const shed = ToolLibrary({ profile });
  return [
    ada.sends(profile.rename, { displayName: "Ada" }),
    ada.sends(shed.join, {}),
    ada.presses(button("Borrow: Hand saw", shed)),
    ada.sends(profile.rename, { displayName: "Ada L." }),
    ben.sees(shed.tools, (all) => all[2].holder === "Ada L."),
  ];
});
