/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Follows the shared ballot through its rendered text and controls. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import { LunchPoll } from "./main.tsx";
import { ProfileFixture as Profile } from "./profile.fixture.tsx";

/** The principal identifies a voter, so an equal display name adds a person. */
export const roster =
  test("lists namesakes as two people in every view", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const profile = Profile({});
    const poll = LunchPoll({ profile });
    return [
      ada.sees(control("button", "", poll).all.textContent, ["Join poll"]),
      ada.sends(profile.rename, { displayName: "Alex" }),
      // The bound profile belongs to Ada, so Ben's gesture carries no name.
      ben.presses(button("Join poll", poll)).refused("handler"),
      ben.sees(poll.joined, false),
      ada.presses(button("Join poll", poll)),
      ben.sees(control("li", "", poll).all.textContent, ["Nickname: Alex"]),
      ben.sees(control("button", "", poll).all.textContent, ["Join poll"]),
      ben.sends(poll.join, { name: "Alex" }),
      ada.sees(control("li", "", poll).all.textContent, [
        "Nickname: Alex",
        "Nickname: Alex",
      ]),
      ben.sees(control("li", "", poll).all.textContent, [
        "Nickname: Alex",
        "Nickname: Alex",
      ]),
      ben.lacks(button("Join poll", poll)),
      ada.sees(
        poll.people,
        (people) => people[0].principal !== people[1].principal,
      ),
    ];
  });

/** A refused title stays in the editor for a correction. */
export const titles =
  test("keeps a refused option title and clears an accepted one", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const poll = LunchPoll({});
    return [
      ada.sends(poll.join, { name: "Ada" }),
      ada.fills(field("Option title", poll), "  "),
      ada.sends(poll.addOption, { detail: { value: "  " } }).refused(
        "handler",
      ),
      ada.sees(control("h2", "", poll).count, 0),
      ada.sees(field("Option title", poll).value, "  "),
      ada.fills(field("Option title", poll), " Tea "),
      ada.sends(poll.addOption, { detail: { value: " Tea " } }),
      ada.sees(field("Option title", poll).value, ""),
      ada.fills(field("Option title", poll), "Tea"),
      ada.sends(poll.addOption, { detail: { value: "Tea" } }).refused(
        "handler",
      ),
      ada.sees(field("Option title", poll).value, "Tea"),
      ben.sees(control("h2", "", poll).all.textContent, ["Tea"]),
    ];
  });

/** `Clear vote` previews the tally without the viewer's own vote. */
export const votes = test("tallies and ranks each voter separately", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const poll = LunchPoll({});
  return [
    ada.sends(poll.join, { name: "Ada" }),
    ada.sends(poll.addOption, { detail: { value: "Tea" } }),
    ben.lacks(button("Clear vote", poll)),
    ben.sends(
      poll.cast,
      ({ read }) => ({ option: read(poll.options)[0], color: "green" }),
    ).refused("handler"),
    ben.sees(poll.votes, []),
    ada.sends(
      poll.cast,
      ({ read }) => ({ option: read(poll.options)[0], color: "green" }),
    ),
    ben.sees(control("li", "", poll).all.textContent, [
      "Nickname: Ada",
      "Tea: 1 green, 0 yellow, 0 red",
    ]),
    ben.sends(poll.join, { name: "Ben" }),
    ben.sends(
      poll.cast,
      ({ read }) => ({ option: read(poll.options)[0], color: "yellow" }),
    ),
    ada.sends(poll.addOption, { detail: { value: "Soup" } }),
    ben.sends(
      poll.cast,
      ({ read }) => ({ option: read(poll.options)[1], color: "red" }),
    ),
    ada.sees(control("li", "", poll).all.textContent, [
      "Nickname: Ada",
      "Nickname: Ben",
      "Tea: 1 green, 1 yellow, 0 red",
      "Soup: 0 green, 0 yellow, 1 red",
    ]),
    ben.sees(control("li", "", poll).all.textContent, [
      "Nickname: Ada",
      "Nickname: Ben",
      "Tea: 1 green, 1 yellow, 0 red",
      "Soup: 0 green, 0 yellow, 1 red",
    ]),
    ada.sees(button("Clear vote", poll).all["data-pending-text"], [
      "Tea: 0 green, 1 yellow, 0 red",
      "Soup: 0 green, 0 yellow, 1 red",
    ]),
    ben.sees(button("Clear vote", poll).all["data-pending-text"], [
      "Tea: 1 green, 0 yellow, 0 red",
      "Soup: 0 green, 0 yellow, 0 red",
    ]),
    ben.sends(
      poll.clear,
      ({ read }) => ({ option: read(poll.options)[0] }),
    ),
    ada.sees(control("li", "", poll).all.textContent, [
      "Nickname: Ada",
      "Nickname: Ben",
      "Tea: 1 green, 0 yellow, 0 red",
      "Soup: 0 green, 0 yellow, 1 red",
    ]),
    // Casting the current color withdraws it. Another color replaces it.
    ada.sends(
      poll.cast,
      ({ read }) => ({ option: read(poll.options)[0], color: "green" }),
    ),
    ada.sees(poll.tallies, [{ green: 0, yellow: 0, red: 0 }, { red: 1 }]),
    ada.sends(
      poll.cast,
      ({ read }) => ({ option: read(poll.options)[0], color: "yellow" }),
    ),
    ada.sees(poll.tallies, [{ green: 0, yellow: 1, red: 0 }, { red: 1 }]),
    ada.sends(
      poll.cast,
      ({ read }) => ({ option: read(poll.options)[0], color: "red" }),
    ),
    ada.sees(poll.tallies, [{ green: 0, yellow: 0, red: 1 }, { red: 1 }]),
  ];
});

/** Fewer red votes win, then more green votes, then the earlier option. */
export const winner =
  test("names the top choice by its fewest red and most green votes", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const poll = LunchPoll({});
    return [
      ada.sends(poll.join, { name: "Ada" }),
      ben.sends(poll.join, { name: "Ben" }),
      ada.sends(poll.addOption, { detail: { value: "Tea" } }),
      ada.sends(poll.addOption, { detail: { value: "Soup" } }),
      ada.sees(control("p", "", poll).count, 0),
      ada.sends(
        poll.cast,
        ({ read }) => ({ option: read(poll.options)[0], color: "green" }),
      ),
      ada.sends(
        poll.cast,
        ({ read }) => ({ option: read(poll.options)[1], color: "green" }),
      ),
      ben.sees(control("p", "", poll).textContent, "Top choice: Tea"),
      ben.sends(
        poll.cast,
        ({ read }) => ({ option: read(poll.options)[0], color: "red" }),
      ),
      ada.sees(control("p", "", poll).textContent, "Top choice: Soup"),
      ada.sees(control("li", "", poll).all.textContent, [
        "Nickname: Ada",
        "Nickname: Ben",
        "Soup: 1 green, 0 yellow, 0 red",
        "Tea: 1 green, 0 yellow, 1 red",
      ]),
    ];
  });

/** The editor holds the host's chosen option beside the new-option draft. */
export const editor =
  test("opens one option for its host and closes it without a change", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const poll = LunchPoll({});
    return [
      ada.sends(poll.join, { name: "Ada" }),
      ben.sends(poll.join, { name: "Ben" }),
      ada.sends(poll.addOption, { detail: { value: "Miso" } }),
      ada.fills(field("Option title", poll), "Rice"),
      ada.lacks(field("Edit option title", poll)),
      ben.lacks(button("Manage option", poll)),
      ada.presses(button("Manage option", poll)),
      ada.sees(field("Edit option title", poll).value, "Miso"),
      ada.sees(button("Confirm removal · Miso", poll).count, 1),
      ben.lacks(field("Edit option title", poll)),
      ben.lacks(button("Confirm removal · Miso", poll)),
      ben.sees(control("h2", "", poll).all.textContent, ["Miso"]),
      ada.presses(button("Cancel edit", poll)),
      ada.lacks(field("Edit option title", poll)),
      ada.lacks(button("Confirm removal · Miso", poll)),
      ada.sees(field("Option title", poll).value, "Rice"),
      ben.sees(control("h2", "", poll).all.textContent, ["Miso"]),
    ];
  });

/** Removing the option under edit also closes its editor. */
export const removal =
  test("removes an option with its votes and leaves the other ballot", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const poll = LunchPoll({});
    return [
      ada.sends(poll.join, { name: "Ada" }),
      ben.sends(poll.join, { name: "Ben" }),
      ada.sends(poll.addOption, { detail: { value: "Miso" } }),
      ada.presses(button("Manage option", poll)),
      ada.sends(poll.addOption, { detail: { value: "Tea" } }),
      ben.sends(
        poll.cast,
        ({ read }) => ({ option: read(poll.options)[0], color: "green" }),
      ),
      ben.sends(
        poll.cast,
        ({ read }) => ({ option: read(poll.options)[1], color: "red" }),
      ),
      ada.fills(field("Option title", poll), "Rice"),
      ben.sends(
        poll.removeOption,
        ({ read }) => ({ option: read(poll.options)[0] }),
      ).refused("handler"),
      ada.sees(button("Cancel edit", poll).count, 1),
      ada.sends(
        poll.removeOption,
        ({ read }) => ({ option: read(poll.options)[0] }),
      ),
      ada.lacks(button("Cancel edit", poll)),
      ada.sees(field("Option title", poll).value, "Rice"),
      ben.sees(control("h2", "", poll).all.textContent, ["Tea"]),
      ben.sees(control("li", "", poll).all.textContent, [
        "Nickname: Ada",
        "Nickname: Ben",
        "Tea: 0 green, 0 yellow, 1 red",
      ]),
      ada.sees(poll.votes, (rows) => rows.length === 1),
    ];
  });

/** A visit keeps the name and votes it was logged with. */
export const visits =
  test("keeps a visit after its option is removed until the host drops it", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const poll = LunchPoll({});
    return [
      ada.sends(poll.join, { name: "Ada" }),
      ben.sends(poll.join, { name: "Ben" }),
      ada.sends(poll.addOption, { detail: { value: "Miso" } }),
      ben.sends(
        poll.cast,
        ({ read }) => ({ option: read(poll.options)[0], color: "green" }),
      ),
      ben.lacks(button("Log visit", poll)),
      ben.sends(poll.logVisit, { title: "Miso" }).refused("handler"),
      ben.sees(control("strong", "", poll).count, 0),
      ada.presses(button("Log visit", poll)),
      ben.sees(control("strong", "", poll).textContent, "Visited Miso"),
      ben.sees(poll.visits, [{
        title: "Miso",
        votes: [{ name: "Ben", option: "Miso", color: "green" }],
      }]),
      ada.sends(
        poll.removeOption,
        ({ read }) => ({ option: read(poll.options)[0] }),
      ),
      ben.sees(control("strong", "", poll).textContent, "Visited Miso"),
      ben.lacks(button("Remove visit", poll)),
      ben.sends(
        poll.removeVisit,
        ({ read }) => ({ visit: read(poll.visits)[0] }),
      ).refused("handler"),
      ada.presses(button("Remove visit", poll)),
      ben.sees(control("strong", "", poll).count, 0),
    ];
  });

/** The confirmation shows only in the session that opened it. */
export const reset =
  test("clears every vote on a reset that only the host can make", (t) => {
    const ada = t.owner("Ada");
    const tab = ada.session("Second tab");
    const ben = t.writer("Ben");
    const poll = LunchPoll({});
    return [
      ada.sends(poll.join, { name: "Ada" }),
      ben.sends(poll.join, { name: "Ben" }),
      ada.sends(poll.addOption, { detail: { value: "Tea" } }),
      ada.sends(
        poll.cast,
        ({ read }) => ({ option: read(poll.options)[0], color: "green" }),
      ),
      ben.sends(
        poll.cast,
        ({ read }) => ({ option: read(poll.options)[0], color: "red" }),
      ),
      ada.presses(button("Reset votes", poll)),
      ada.sees(button("Confirm reset", poll).count, 1),
      tab.lacks(button("Confirm reset", poll)),
      ben.lacks(button("Confirm reset", poll)),
      ada.presses(button("Cancel reset", poll)),
      ada.lacks(button("Confirm reset", poll)),
      ada.sees(control("li", "", poll).all.textContent, [
        "Nickname: Ada",
        "Nickname: Ben",
        "Tea: 1 green, 0 yellow, 1 red",
      ]),
      ben.sends(poll.reset, undefined).refused("handler"),
      tab.sends(poll.reset, undefined),
      ada.sees(control("p", "", poll).count, 0),
      ben.sees(control("p", "", poll).count, 0),
      ben.sees(control("li", "", poll).all.textContent, [
        "Nickname: Ada",
        "Nickname: Ben",
        "Tea: 0 green, 0 yellow, 0 red",
      ]),
    ];
  });

/** Only the recorded host has the controls and the authority behind them. */
export const transfer =
  test("moves the host controls to the participant who claims them", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const poll = LunchPoll({});
    return [
      ada.sends(poll.join, { name: "Ada" }),
      ada.sends(poll.addOption, { detail: { value: "Tea" } }),
      ben.sees(control("button", "", poll).all.textContent, ["Join poll"]),
      ben.sends(poll.join, { name: "Ben" }),
      ben.lacks(field("Option title", poll)),
      ben.lacks(button("Reset votes", poll)),
      ben.sends(poll.addOption, { detail: { value: "Rice" } }).refused(
        "handler",
      ),
      ben.presses(button("Claim host", poll)),
      ben.sees(button("Reset votes", poll).count, 1),
      ada.lacks(button("Reset votes", poll)),
      ada.lacks(field("Option title", poll)),
      ada.sends(poll.addOption, { detail: { value: "Soup" } }).refused(
        "handler",
      ),
      ben.sees(field("Option title", poll).count, 1),
      ben.sends(poll.addOption, { detail: { value: "Rice" } }),
      ada.sees(control("h2", "", poll).all.textContent, ["Tea", "Rice"]),
    ];
  });
