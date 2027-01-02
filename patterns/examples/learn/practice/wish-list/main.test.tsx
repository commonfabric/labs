/**
 * What a guest sees, and that the person who wishes sees nothing of it. `cf test`
 * cannot expect that `cf read` is refused, so `peek.fixture.tsx` is a page
 * that tries to copy the promises to where everybody reads.
 */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Profile from "../../testing/profile.tsx";
import WishList from "./main.tsx";
import Peek from "./peek.fixture.tsx";

export const alone = test("a guest who comes later sees what is taken", (t) => {
  const ada = t.owner("Ada");
  const mia = t.writer("Mia");
  const ben = t.writer("Ben");
  const list = WishList({ givers: [] });
  return [
    mia.sends(list.join, { name: "Mia" }),
    mia.presses(button("🎂 It is my birthday")),
    mia.fills(field("The wish"), "A kite"),
    mia.presses(button("Put it on the list")),
    ben.sends(list.join, { name: "Ben" }),
    ben.presses(button("🎁 I give a present")),
    ben.sees(
      control("status", "Who gives A kite").textContent,
      "Nobody gives this yet.",
    ),
    ben.presses(button("I give A kite")),
    ben.sees(
      control("status", "Who gives A kite").textContent,
      "You give this.",
    ),
    ada.sends(list.join, { name: "Ada" }),
    ada.lacks(control("status", "Who gives A kite")),
    ada.presses(button("🎁 I give a present")),
    ada.lacks(control("status", "Who gives A kite")),
    ben.presses(button("Let Ada in")),
    ada.sees(
      control("status", "Who gives A kite").textContent,
      "Ben gives this.",
    ),
    // There is nothing to press for Ada, so nobody buys it twice.
    ada.lacks(button("I give A kite")),
    ada.lacks(button("I share A kite")),
    ben.presses(button("I do not give A kite")),
    ada.presses(button("I give A kite")),
    ben.sees(
      control("status", "Who gives A kite").textContent,
      "Ada gives this.",
    ),
  ];
});

export const together = test("three guests share a bicycle", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const list = WishList({
    people: [
      { principal: ada, name: "Ada" },
      { principal: ben, name: "Ben" },
      { principal: cleo, name: "Cleo" },
    ],
    wishes: [{
      title: "A bicycle",
      note: "",
      sticker: "🚲",
      hearts: 3,
      by: ada,
      crossed: false,
    }],
    givers: [],
  });
  return [
    ada.presses(button("🎁 I give a present")),
    ben.presses(button("🎁 I give a present")),
    ada.presses(button("Let Ben in")),
    ada.presses(button("I share A bicycle")),
    ada.sees(
      control("status", "Who gives A bicycle").textContent,
      "You give this and want to share it. Nobody has joined you yet.",
    ),
    ben.sees(
      control("status", "Who gives A bicycle").textContent,
      "Ada gives this and wants to share it.",
    ),
    ben.presses(button("I share A bicycle")),
    // The second press of a double click changes nothing.
    ben.presses(button("I share A bicycle")),
    cleo.presses(button("🎁 I give a present")),
    ben.presses(button("Let Cleo in")),
    cleo.sees(
      control("status", "Who gives A bicycle").textContent,
      "Ada and Ben give this together.",
    ),
    cleo.presses(button("I share A bicycle")),
    ada.sees(
      control("status", "Who gives A bicycle").textContent,
      "You share this with Ben and Cleo.",
    ),
    ada.sees(list.givers, (g) => g.length === 3),
  ];
});

export const surprise = test("the page of Mia stays as it is", (t) => {
  const mia = t.owner("Mia");
  const ben = t.writer("Ben");
  const list = WishList({
    people: [
      { principal: mia, name: "Mia" },
      { principal: ben, name: "Ben" },
    ],
    wisher: mia,
    wishes: [{
      title: "A kite",
      note: "Red",
      sticker: "🎁",
      hearts: 1,
      by: mia,
      crossed: false,
    }],
    givers: [],
  });
  return [
    ben.presses(button("🎁 I give a present")),
    mia.sees(
      control("group", "A kite").textContent,
      "🎁A kite💗RedCross it out",
    ),
    mia.sends(list.promise, ({ read }) => ({
      wish: read(list.wishes)[0],
      how: "alone",
    })).refused("handler"),
    ben.presses(button("I give A kite")),
    mia.sees(
      control("group", "A kite").textContent,
      "🎁A kite💗RedCross it out",
    ),
    // The same press gets the same refusal.
    mia.sends(list.promise, ({ read }) => ({
      wish: read(list.wishes)[0],
      how: "alone",
    })).refused("handler"),
    mia.lacks(control("status", "Who gives A kite")),
    // Mia owns the space here, and Ben can read what that means.
    ben.sees(control("note", "Owner").count, 1),
    mia.lacks(control("note", "Owner")),
  ];
});

export const label =
  test("a changed page cannot tell Mia what is taken", (t) => {
    const mia = t.owner("Mia");
    const ben = t.writer("Ben");
    const peek = Peek({
      people: [
        { principal: mia, name: "Mia" },
        { principal: ben, name: "Ben" },
      ],
      wisher: mia,
      wishes: [{
        title: "A kite",
        note: "",
        sticker: "🎁",
        hearts: 1,
        by: mia,
        crossed: false,
      }],
      givers: [ben],
    });
    return [
      ben.sends(peek.promise, ({ read }) => ({
        wish: read(peek.wishes)[0],
        how: "alone",
      })),
      // Ben may read the promises, and still cannot copy them for everybody.
      ben.sends(peek.tell, undefined).refused("policy"),
      mia.sees(peek.wishes, (wishes) => wishes[0].note === ""),
    ];
  });

export const sides = test("nobody who wishes becomes a guest", (t) => {
  const ada = t.owner("Ada");
  const mia = t.writer("Mia");
  const ben = t.writer("Ben");
  const list = WishList({
    people: [
      { principal: ada, name: "Ada" },
      { principal: mia, name: "Mia" },
      { principal: ben, name: "Ben" },
    ],
    givers: [],
  });
  return [
    // Ben pressed the wrong button and can take it back.
    ben.presses(button("🎂 It is my birthday")),
    mia.sends(list.itIsMyBirthday, undefined).refused("handler"),
    ben.presses(button("It is not my birthday")),
    // So can Mia, as long as nobody else is a guest.
    mia.presses(button("🎁 I give a present")),
    mia.presses(button("No, it is my birthday")),
    mia.sends(list.iGive, undefined).refused("handler"),
    ben.presses(button("🎁 I give a present")),
    ben.sends(list.itIsMyBirthday, undefined).refused("handler"),
    ada.sends(list.notMyBirthday, undefined).refused("handler"),
    // From now on, Mia would read the promises if she changed sides.
    mia.lacks(button("It is not my birthday")),
    mia.sends(list.notMyBirthday, undefined).refused("handler"),
    mia.sends(list.iGive, undefined).refused("handler"),
    ada.sees(list.givers, (g) => g.length === 1),
  ];
});

export const mistakes = test("a wrong press can be put right", (t) => {
  const ada = t.owner("Ada");
  const mia = t.writer("Mia");
  const ben = t.writer("Ben");
  const list = WishList({
    people: [
      { principal: ada, name: "Ada" },
      { principal: mia, name: "Mia" },
      { principal: ben, name: "Ben" },
    ],
    givers: [ada],
  });
  return [
    // Mia, whose birthday it is, presses the wrong button, and so does Ben.
    mia.presses(button("🎁 I give a present")),
    ben.presses(button("🎂 It is my birthday")),
    mia.lacks(button("No, it is my birthday")),
    ada.presses(button("It is not the birthday of Ben")),
    mia.presses(button("No, it is my birthday")),
    // Mia does not wait to be let in any more, so nobody lets her in.
    ada.lacks(button("Let Mia in")),
    ada.sees(list.asking, []),
    ben.presses(button("🎁 I give a present")),
    ada.presses(button("Let Ben in")),
    ada.sees(list.givers, (g) => g.length === 2),
  ];
});

export const door = test("a guest decides who else becomes one", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const list = WishList({
    people: [
      { principal: ada, name: "Ada" },
      { principal: ben, name: "Ben" },
      { principal: cleo, name: "Cleo" },
    ],
    givers: [],
  });
  return [
    ben.presses(button("🎁 I give a present")),
    cleo.presses(button("🎁 I give a present")),
    // The second press of a double click changes nothing.
    cleo.sends(list.iGive, undefined),
    cleo.sees(list.asking, (a) => a.length === 1),
    cleo.sees(control("status", "Waiting").count, 1),
    // Cleo cannot let herself in, and the owner has no exception.
    cleo.sends(list.letIn, ({ read }) => ({ person: read(list.people)[2] }))
      .refused("handler"),
    ada.sends(list.letIn, ({ read }) => ({ person: read(list.people)[2] }))
      .refused("handler"),
    // Nobody becomes a guest without having asked.
    ben.sends(list.letIn, ({ read }) => ({ person: read(list.people)[0] })),
    ben.sees(list.givers, (g) => g.length === 1),
    ben.presses(button("Let Cleo in")),
    ben.sees(list.givers, (g) => g.length === 2),
    cleo.lacks(control("status", "Waiting")),
    // With a second guest here, nobody changes sides any more.
    cleo.sends(list.itIsMyBirthday, undefined).refused("handler"),
  ];
});

export const crossed = test("a wish that is taken can be crossed out", (t) => {
  const ada = t.owner("Ada");
  const mia = t.writer("Mia");
  const ben = t.writer("Ben");
  const list = WishList({
    people: [
      { principal: ada, name: "Ada" },
      { principal: mia, name: "Mia" },
      { principal: ben, name: "Ben" },
    ],
    wisher: mia,
    wishes: [
      {
        title: "A kite",
        note: "",
        sticker: "🎁",
        hearts: 1,
        by: mia,
        crossed: false,
      },
      {
        title: "A drum",
        note: "",
        sticker: "🎁",
        hearts: 1,
        by: mia,
        crossed: false,
      },
    ],
    givers: [],
  });
  return [
    ben.presses(button("🎁 I give a present")),
    ada.presses(button("🎁 I give a present")),
    ben.presses(button("Let Ada in")),
    ben.presses(button("I give A kite")),
    // With and without a promise, the same press has the same result.
    mia.presses(button("Cross out A kite")),
    mia.presses(button("Cross out A drum")),
    mia.sees(button("Wish for A kite again").count, 1),
    mia.sees(button("Wish for A drum again").count, 1),
    // Ben has to find out, and Ada cannot take it any more.
    ben.sees(
      control("status", "Who gives A kite").textContent,
      "You give this.",
    ),
    ada.lacks(button("I give A drum")),
    ada.sends(list.promise, ({ read }) => ({
      wish: read(list.wishes)[1],
      how: "shared",
    })).refused("handler"),
    ben.presses(button("I do not give A kite")),
    ben.sees(
      control("status", "Who gives A kite").textContent,
      "Nobody gives this yet.",
    ),
    // A guest cannot cross out what Mia has written.
    ben.sends(list.setCrossed, ({ read }) => ({
      wish: read(list.wishes)[0],
      crossed: false,
    })).refused("handler"),
  ];
});

export const same = test("two guests press at the same time", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const list = WishList({
    people: [
      { principal: ada, name: "Ada" },
      { principal: ben, name: "Ben" },
    ],
    wishes: [{
      title: "A kite",
      note: "",
      sticker: "🎁",
      hearts: 1,
      by: ada,
      crossed: false,
    }],
    givers: [],
  });
  return [
    ada.presses(button("🎁 I give a present")),
    ben.presses(button("🎁 I give a present")),
    ada.presses(button("Let Ben in")),
    ada.presses(button("I give A kite")),
    ben.sends(list.promise, ({ read }) => ({
      wish: read(list.wishes)[0],
      how: "alone",
    })),
    ada.sees(
      control("status", "Who gives A kite").textContent,
      "You and Ben both give this. Talk about it, and share it or leave it to one of you.",
    ),
    ben.presses(button("I do not give A kite")),
    ada.sees(
      control("status", "Who gives A kite").textContent,
      "You give this.",
    ),
  ];
});

export const reader =
  test("somebody who may only read sees the wishes", (t) => {
    const ada = t.owner("Ada");
    const rosa = t.reader("Rosa");
    const list = WishList({
      people: [{ principal: ada, name: "Ada" }],
      wishes: [{
        title: "A kite",
        note: "",
        sticker: "🎁",
        hearts: 1,
        by: ada,
        crossed: false,
      }],
      givers: [],
    });
    return [
      ada.presses(button("🎁 I give a present")),
      ada.presses(button("I give A kite")),
      rosa.sees(control("group", "A kite").count, 1),
      rosa.lacks(control("status", "Who gives A kite")),
      rosa.lacks(button("🎁 I give a present")),
      rosa.sends(list.join, { name: "Rosa" }).refused("role"),
      rosa.sends(list.iGive, undefined).refused("handler"),
    ];
  });

export const former = test("a guest who may only read now still reads", (t) => {
  const ada = t.owner("Ada");
  const rosa = t.reader("Rosa");
  const list = WishList({
    people: [
      { principal: ada, name: "Ada" },
      { principal: rosa, name: "Rosa" },
    ],
    wishes: [{
      title: "A kite",
      note: "",
      sticker: "🎁",
      hearts: 1,
      by: ada,
      crossed: false,
    }],
    givers: [ada, rosa],
  });
  return [
    ada.presses(button("I share A kite")),
    rosa.sees(
      control("status", "Who gives A kite").textContent,
      "Ada gives this and wants to share it.",
    ),
    rosa.lacks(button("I share A kite")),
    rosa.lacks(button("Write down a wish that you heard")),
    rosa.sends(list.promise, ({ read }) => ({
      wish: read(list.wishes)[0],
      how: "shared",
    })).refused("role"),
  ];
});

export const form = test("a wish needs a few words", (t) => {
  const mia = t.owner("Mia");
  const ben = t.writer("Ben");
  const list = WishList({ givers: [] });
  return [
    mia.sends(list.join, { name: "Mia" }),
    mia.presses(button("🎂 It is my birthday")),
    mia.presses(button("Put it on the list")),
    mia.sees(list.wishes, []),
    mia.fills(field("Note"), "Blue"),
    mia.sends(list.writeDown, {}).refused("handler"),
    // What was refused stays in the form.
    mia.presses(control("form", "Write a wish")),
    mia.sees(field("Note").value, "Blue"),
    mia.fills(field("The wish"), "   A drum "),
    // These two belong to buttons in a part, which `cf test` does not draw.
    mia.sends(list.chooseSticker, { sticker: "🎨" }),
    mia.sends(list.chooseHearts, { hearts: 99 }),
    mia.presses(button("Put it on the list")),
    mia.sees(
      list.wishes,
      (w) =>
        w.length === 1 && w[0].title === "A drum" && w[0].hearts === 3 &&
        w[0].sticker === "🎨",
    ),
    // Somebody who has not joined writes nothing.
    ben.sends(list.writeDown, { title: "A horse" }).refused("handler"),
    ben.sends(list.iGive, undefined).refused("handler"),
    ben.sends(list.itIsMyBirthday, undefined).refused("handler"),
  ];
});

export const child = test("a parent writes for a small child", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const profile = Profile({});
  const list = WishList({ profile, givers: [] });
  return [
    ada.sends(profile.rename, { displayName: "Ada Lovelace" }),
    ada.sends(list.join, {}),
    ada.presses(button("🎁 I give a present", list)),
    ada.presses(button("Write down a wish that you heard", list)),
    ada.fills(field("The wish", list), "A red ball"),
    // In a browser, one press does both: it stores the wish and sends the form.
    ada.presses(button("Put it on the list", list)),
    ada.presses(control("form", "Write a wish", list)),
    ada.lacks(field("The wish", list)),
    ben.sees(
      control("group", "A red ball", list).textContent,
      "🎁A red ball💗💗Written down by Ada Lovelace",
    ),
    ada.presses(button("Cross out A red ball", list)),
    ada.sees(button("Wish for A red ball again", list).count, 1),
  ];
});
