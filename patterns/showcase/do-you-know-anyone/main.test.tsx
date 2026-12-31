import { button, field, test } from "@commonfabric/pattern-language/test";
import Circle from "./main.tsx";
import Notebook from "./notebook.tsx";
import Profile from "./profile.fixture.tsx";

export const suggests =
  test("only the owner of a note sees a suggestion", (t) => {
    const maja = t.owner("Maja");
    const radek = t.writer("Radek");
    const card = Profile({});
    const notes = Notebook({});
    const circle = Circle({ profile: card });
    return [
      maja.sends(card.rename, { displayName: "Maja" }),
      maja.sends(circle.ask, {
        text: "still plays the accordion?",
        why: "Dad turns seventy on Saturday.",
        hints: "music, band",
      }),
      radek.sends(notes.write, { message: "Ivo: plays the accordion" }),
      radek.presses(button("still plays the accordion?Maja asks", circle)),
      radek.lacks(
        button("still plays the accordion?Maja asksSomeone you know?", circle),
      ),
      radek.sends(circle.keep, { root: "", subjects: [], target: notes }),
      radek.presses(
        button("still plays the accordion?Maja asksSomeone you know?", circle),
      ),
      maja.lacks(
        button("still plays the accordion?Maja asksSomeone you know?", circle),
      ),
      // The name on an introduction comes from the sender's own profile.
      radek.lacks(button("Tell Maja", circle)),
      radek.sends(circle.introduce, ({ read }) => ({
        question: read(circle.questions)[0],
        text: "Ivo!",
      })).refused("handler"),
      radek.sends(card.rename, { displayName: "Radek" }),
      radek.fills(
        field("Introduce someone to Maja", circle),
        "Ivo. I will bring him on Thursday.",
      ),
      radek.presses(button("Tell Maja", circle)),
      maja.sees(
        circle.introductions,
        (introductions) =>
          introductions.length === 1 && introductions[0].name === "Radek" &&
          introductions[0].text === "Ivo. I will bring him on Thursday.",
      ),
      maja.sends(circle.takeBack, ({ read }) => ({
        introduction: read(circle.introductions)[0],
      })).refused("handler"),
    ];
  });

export const closes = test("only the asker says how it went", (t) => {
  const maja = t.owner("Maja");
  const radek = t.writer("Radek");
  const card = Profile({});
  const circle = Circle({ profile: card });
  return [
    maja.sends(card.rename, { displayName: "Maja" }),
    maja.sends(circle.ask, { text: " ? ", why: "", hints: "" })
      .refused("handler"),
    maja.fills(field("Do you know anyone who", circle), "keeps bees"),
    maja.presses(button("Ask Friends", circle)),
    radek.sends(circle.thank, ({ read }) => ({
      question: read(circle.questions)[0],
      text: "Mine now.",
    })).refused("handler"),
    radek.sends(circle.takeDown, ({ read }) => ({
      question: read(circle.questions)[0],
    })).refused("handler"),
    maja.fills(field("How did it go?", circle), "The swarm is on the roof."),
    maja.presses(button("Close the question", circle)),
    radek.sees(
      circle.questions,
      (questions) => questions[0].thanks === "The swarm is on the roof.",
    ),
  ];
});

export const closed =
  test("a closed question takes no more introductions", (t) => {
    const maja = t.owner("Maja");
    const radek = t.writer("Radek");
    const card = Profile({});
    const circle = Circle({ profile: card });
    return [
      maja.sends(card.rename, { displayName: "Maja" }),
      radek.sends(card.rename, { displayName: "Radek" }),
      maja.sends(circle.ask, { text: "keeps bees", why: "", hints: "" }),
      maja.sends(circle.ask, { text: "has a van", why: "", hints: "" }),
      radek.presses(button("keeps bees?Maja asks", circle)),
      radek.fills(
        field("Introduce someone to Maja", circle),
        "Yusuf has bees.",
      ),
      maja.presses(button("keeps bees?You ask", circle)),
      // Without a word on how it went, the question stays open.
      maja.sends(circle.thank, ({ read }) => ({
        question: read(circle.questions)[0],
        text: "  ",
      })).refused("handler"),
      radek.sees(circle.questions, (questions) => questions[0].thanks === ""),
      maja.sends(circle.thank, ({ read }) => ({
        question: read(circle.questions)[0],
        text: "The swarm is on the roof.",
      })),
      // The question that Radek chose stays in view, but he can only read it.
      radek.lacks(button("Tell Maja", circle)),
      radek.sends(circle.introduce, ({ read }) => ({
        question: read(circle.questions)[0],
        text: "Yusuf has bees.",
      })).refused("handler"),
      maja.sends(circle.thank, ({ read }) => ({
        question: read(circle.questions)[0],
        text: "They flew away.",
      })).refused("handler"),
      maja.sees(
        circle.questions,
        (questions) => questions[0].thanks === "The swarm is on the roof.",
      ),
      radek.sees(
        circle.introductions,
        (introductions) => introductions.length === 0,
      ),
      radek.presses(button("has a van?Maja asks", circle)),
      radek.fills(field("Introduce someone to Maja", circle), "Bartek."),
      radek.presses(button("Tell Maja", circle)),
    ];
  });

export const removed =
  test("a question that was taken down is gone for everybody", (t) => {
    const maja = t.owner("Maja");
    const radek = t.writer("Radek");
    const card = Profile({});
    const circle = Circle({ profile: card });
    return [
      maja.sends(card.rename, { displayName: "Maja" }),
      radek.sends(card.rename, { displayName: "Radek" }),
      maja.sends(circle.ask, { text: "has a van", why: "", hints: "" }),
      maja.sends(circle.ask, { text: "keeps bees", why: "", hints: "" }),
      radek.presses(button("keeps bees?Maja asks", circle)),
      maja.presses(button("Take the question down", circle)),
      radek.lacks(button("keeps bees?Maja asks", circle)),
      // The van needs somebody else, so Radek has to choose it first.
      radek.lacks(button("Tell Maja", circle)),
      radek.presses(button("has a van?Maja asks", circle)),
      radek.fills(
        field("Introduce someone to Maja", circle),
        "Bartek has one.",
      ),
      radek.presses(button("Tell Maja", circle)),
      maja.sees(
        circle.introductions,
        (introductions) => introductions.length === 1,
      ),
    ];
  });
