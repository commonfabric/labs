/** What people can do in the room, and what the repair person can read. */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import Oven from "./main.tsx";
import { ProfileFixture } from "./profile.fixture.tsx";

export const furnish = test("an owner fills an empty room once", (t) => {
  const ama = t.owner("Ama");
  const imre = t.writer("Imre");
  const room = Oven({ bakers: [ama], repairers: [imre] });
  return [
    imre.sends(room.furnishShared, { pins: [] }).refused("policy"),
    ama.sends(room.comeIn, undefined),
    ama.sends(room.furnishShared, {
      pins: [{
        x: 0.4,
        y: 0.3,
        text: "It says 230.",
        by: "Halina",
        days: 74,
        confirmations: 26,
        confirmedBy: "Jurek",
        confirmedDays: 1,
        doubt: "",
        doubtedBy: "",
        changedDays: 74,
        notes: [{ who: "Jurek", did: "found it true", words: "", days: 1 }],
      }],
    }),
    ama.sends(room.furnishBakers, {
      pins: [{
        x: 0.36,
        y: 0.45,
        text: "The spoon keeps the door shut.",
        by: "Soraya",
        days: 30,
        confirmations: 0,
        confirmedBy: "Soraya",
        confirmedDays: 30,
        doubt: "",
        doubtedBy: "",
        changedDays: 30,
        notes: [],
      }],
      lines: [{ text: "The back door is stuck.", by: "Jurek", days: 1 }],
    }),
    imre.sees(room.sharedPins, [{ text: "It says 230.", by: "Halina" }]),
    imre.sees(room.sharedNotes, [{ who: "Jurek", did: "found it true" }]),
    ama.presses(
      button(
        "Ovens. New. May no longer be true. The spoon keeps the door shut.",
      ),
    ),
    ama.sees(room.whiteboard, [{ text: "The back door is stuck." }]),
    ama.sends(room.furnishShared, { pins: [] }).refused("handler"),
  ];
});

export const pressing = test("a press marks the place of a new pin", (t) => {
  const ama = t.owner("Ama");
  const imre = t.writer("Imre");
  const room = Oven({ bakers: [ama], repairers: [imre] });
  return [
    ama.sends(room.comeIn, undefined),
    ama.sends(room.press, { x: 0.25, y: 0.75 }),
    ama.fills(field("What is it?"), "The mop is in the wrong bucket."),
    ama.presses(button("The repair person too")),
    ama.presses(button("Pin it")),
    imre.sees(room.sharedPins, [{
      x: 0.25,
      y: 0.75,
      by: "Someone",
      text: "The mop is in the wrong bucket.",
    }]),
    ama.sends(room.press, { x: 7, y: -1 }),
    ama.fills(field("What is it?"), "Outside."),
    ama.presses(button("Only bakers read it")),
    ama.presses(button("Pin it")),
    ama.sees(room.bakerPins, [{ x: 1, y: 0, text: "Outside." }]),
  ];
});

export const sliding = test("the keyboard can place a pin too", (t) => {
  const ama = t.owner("Ama");
  const imre = t.writer("Imre");
  const room = Oven({ bakers: [ama], repairers: [imre] });
  return [
    ama.sends(room.comeIn, undefined),
    ama.presses(button("Leave a pin")),
    ama.fills(field("Left or right"), "60"),
    ama.fills(field("Up or down"), "20"),
    ama.fills(field("What is it?"), "Here."),
    ama.presses(button("Pin it")),
    ama.sees(room.bakerPins, [{ x: 0.6, y: 0.2 }]),
  ];
});

export const trusting = test("bakers confirm, doubt and move a pin", (t) => {
  const ama = t.owner("Ama");
  const tadeo = t.writer("Tadeo");
  const imre = t.writer("Imre");
  const room = Oven({ bakers: [ama, tadeo], repairers: [imre] });
  return [
    ama.sends(room.comeIn, undefined),
    tadeo.sends(room.comeIn, undefined),
    imre.sends(room.comeIn, undefined),
    ama.sends(room.addSharedPin, {
      x: 0.4,
      y: 0.3,
      text: "It says 230. It is 210.",
    }),
    tadeo.presses(button("Ovens. New. It says 230. It is 210.")),
    tadeo.presses(button("Still true")),
    ama.sees(room.sharedPins, [{ confirmations: 1, confirmedBy: "Someone" }]),
    imre.presses(button("Ovens. New. It says 230. It is 210.")),
    imre.presses(button("Not sure")),
    imre.fills(field("What did you see?"), "It said 212 today."),
    imre.presses(button("Say so")),
    ama.sees(room.sharedPins, [{
      doubt: "It said 212 today.",
      doubtedBy: "Someone",
    }]),
    ama.sees(room.sharedNotes, [
      { who: "Someone", did: "found it true" },
      { who: "Someone", did: "is not sure", words: "It said 212 today." },
    ]),
  ];
});

export const moving = test("an open pin moves to the pressed place", (t) => {
  const ama = t.owner("Ama");
  const imre = t.writer("Imre");
  const room = Oven({ bakers: [ama], repairers: [imre] });
  return [
    ama.sends(room.comeIn, undefined),
    imre.sends(room.comeIn, undefined),
    ama.sends(room.addBakerPin, { x: 0.4, y: 0.3, text: "The spoon." }),
    ama.presses(button("Ovens. The spoon.")),
    ama.presses(button("Move it")),
    ama.sends(room.press, { x: 0.7, y: 0.6 }),
    ama.presses(button("Put it here")),
    ama.sees(room.bakerPins, [{ x: 0.7, y: 0.6 }]),
    ama.presses(button("Take my pin down")),
    ama.sees(room.bakerPins, []),
  ];
});

export const aging = test("a pin nobody checks loses trust", (t) => {
  const ama = t.owner("Ama");
  const imre = t.writer("Imre");
  const room = Oven({ bakers: [ama], repairers: [imre] });
  return [
    ama.sends(room.comeIn, undefined),
    ama.sends(room.addBakerPin, { x: 0.4, y: 0.3, text: "The spoon." }),
    ama.lacks(button("Ovens. May no longer be true. The spoon.")),
    wait({ days: 22 }),
    ama.presses(button("Ovens. May no longer be true. The spoon.")),
    ama.presses(button("Still true")),
    ama.lacks(button("Ovens. May no longer be true. The spoon.")),
  ];
});

export const leaving = test("news are the changes since someone left", (t) => {
  const ama = t.owner("Ama");
  const tadeo = t.writer("Tadeo");
  const imre = t.writer("Imre");
  const room = Oven({ bakers: [ama, tadeo], repairers: [imre] });
  return [
    ama.sends(room.comeIn, undefined),
    tadeo.sends(room.comeIn, undefined),
    ama.sends(room.addSharedPin, { x: 0.4, y: 0.3, text: "Old." }),
    tadeo.presses(button("Ovens: Old.")),
    wait({ hours: 1 }),
    tadeo.presses(button("My shift is over")),
    tadeo.fills(field("One line for the next shift?"), "Renate is fed."),
    tadeo.presses(button("Write it and go")),
    ama.sees(room.whiteboard, [{ by: "Someone", text: "Renate is fed." }]),
    tadeo.lacks(button("Ovens: Old.")),
    wait({ hours: 1 }),
    ama.sends(room.addSharedPin, { x: 0.9, y: 0.6, text: "Slippery." }),
    tadeo.presses(button("Mixer: Slippery.")),
    ama.lacks(button("Mixer: Slippery.")),
  ];
});

export const reading = test("the repair person reads only shared pins", (t) => {
  const ama = t.owner("Ama");
  const imre = t.writer("Imre");
  const zoe = t.writer("Zoe");
  const room = Oven({ bakers: [ama], repairers: [imre] });
  return [
    ama.sends(room.comeIn, undefined),
    imre.sends(room.comeIn, undefined),
    zoe.sends(room.comeIn, undefined),
    ama.sends(room.addSharedPin, { x: 0.4, y: 0.3, text: "It says 230." }),
    ama.sends(room.addBakerPin, { x: 0.4, y: 0.4, text: "The spoon." }),
    imre.presses(button("Ovens. New. It says 230.")),
    imre.lacks(button("Ovens. New. The spoon.")),
    imre.lacks(button("Only bakers read it")),
    imre.lacks(
      control("img", "A wooden spoon holds the door of oven 2 shut."),
    ),
    imre.sends(room.addBakerPin, { x: 0, y: 0, text: "Hi." }).refused(
      "handler",
    ),
    imre.sends(room.leaveWithLine, { text: "Hi." }).refused("handler"),
    imre.sends(room.showDrawing, undefined).refused("handler"),
    imre.lacks(button("Show the drawing")),
    zoe.lacks(button("Leave a pin")),
    zoe.presses(button("Step closer")),
    zoe.sends(room.addSharedPin, { x: 0, y: 0, text: "Hi." }).refused(
      "handler",
    ),
  ];
});

export const turning =
  test("both kinds of pins open one after another", (t) => {
    const ama = t.owner("Ama");
    const imre = t.writer("Imre");
    const room = Oven({ bakers: [ama], repairers: [imre] });
    return [
      ama.sends(room.comeIn, undefined),
      ama.sends(room.addBakerPin, { x: 0.4, y: 0.3, text: "The spoon." }),
      ama.sends(room.addSharedPin, { x: 0.5, y: 0.3, text: "The fan." }),
      ama.presses(button("Ovens. The spoon.")),
      ama.presses(button("Proofer. The fan.")),
      ama.presses(button("Mixer")),
      ama.presses(button("Step closer")),
      ama.presses(button("Ovens. The spoon.")),
      ama.presses(button("Back to the room")),
      ama.presses(button("Proofer. The fan.")),
      ama.presses(button("Step back")),
      ama.presses(button("Leave a pin")),
      ama.fills(field("What is it?"), "New."),
      ama.presses(button("Pin it")),
      ama.presses(button("Ovens. New.")),
    ];
  });

export const working = test("a tab goes on after it wrote something", (t) => {
  const ama = t.owner("Ama");
  const imre = t.writer("Imre");
  const room = Oven({ bakers: [ama], repairers: [imre] });
  return [
    ama.sends(room.comeIn, undefined),
    imre.sends(room.comeIn, undefined),
    ama.sends(room.addSharedPin, { x: 0.5, y: 0.3, text: "The fan." }),
    ama.sends(room.press, { x: 0.3, y: 0.8 }),
    ama.fills(field("What is it?"), "Tile."),
    ama.presses(button("Pin it")),
    ama.presses(button("Proofer. The fan.")),
    ama.presses(button("Not sure")),
    ama.fills(field("What did you see?"), "Quiet today."),
    ama.presses(button("Say so")),
    ama.presses(button("Move it")),
    ama.fills(field("Left or right"), "52"),
    ama.presses(button("Put it here")),
    ama.sees(room.sharedPins, [{ x: 0.52, doubt: "Quiet today." }]),
    ama.presses(button("Back to the room")),
    ama.presses(button("Leave a pin")),
    ama.fills(field("What is it?"), "Broom."),
    ama.presses(button("Pin it")),
    ama.sees(room.bakerPins, (pins) => pins.length === 2),
  ];
});

export const early =
  test("a press before the sheet has loaded puts no pin", (t) => {
    const ama = t.owner("Ama");
    const room = Oven({ bakers: [ama], repairers: [ama] });
    return [
      ama.sends(room.comeIn, undefined),
      ama.presses(button("Put a pin in the picture")),
      ama.lacks(button("Put a pin in the picture")),
      ama.sees(room.bakerPins, []),
      ama.sends(room.press, { x: 0.25, y: 0.75 }),
      ama.fills(field("What is it?"), "The mop is in the wrong bucket."),
      ama.presses(button("Pin it")),
      ama.sees(room.bakerPins, [{ x: 0.25, y: 0.75 }]),
    ];
  });

export const naming = test("people appear with their profile's name", (t) => {
  const ama = t.owner("Ama");
  const tadeo = t.writer("Tadeo");
  const imre = t.writer("Imre");
  const card = ProfileFixture({});
  const room = Oven({ bakers: [ama, tadeo], repairers: [imre], profile: card });
  return [
    ama.sends(card.rename, { displayName: " Ama Boateng " }),
    ama.sends(room.comeIn, undefined),
    tadeo.sends(room.comeIn, undefined),
    ama.sends(room.giveJob, ({ read }) => ({
      who: read(room.people)[1].principal,
      job: "morning shift",
    })),
    tadeo.sends(room.giveJob, ({ read }) => ({
      who: read(room.people)[1].principal,
      job: "boss",
    })).refused("policy"),
    ama.sees(room.people, [{ job: "" }, { job: "morning shift" }]),
    ama.sends(room.addSharedPin, { x: 0.4, y: 0.3, text: "It says 230." }),
    imre.sees(room.sharedPins, ({ read }) => [{
      by: "Ama Boateng",
      author: read(room.people)[0].principal,
    }]),

    // This home offers the profile of Ama, which does not name Tadeo.
    tadeo.presses(button("Ovens. New. It says 230.", room)),
    tadeo.presses(button("Still true", room)),
    imre.sees(room.sharedNotes, ({ read }) => [{
      who: "Someone (morning shift)",
      author: read(room.people)[1].principal,
      did: "found it true",
    }]),

    // A new name shows on what is written from then on.
    ama.sends(card.rename, { displayName: "Ama Owusu" }),
    ama.sends(room.leaveWithLine, { text: "Renate is fed." }),
    tadeo.sees(room.whiteboard, ({ read }) => [{
      by: "Ama Owusu",
      author: read(room.people)[0].principal,
    }]),
    imre.sees(room.sharedPins, [{ by: "Ama Boateng" }]),
  ];
});
