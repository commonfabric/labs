/**
 * Who can read an answer, and when. `cf test` cannot expect that a read is
 * refused, so these tests look at the pages. The comment in `main.tsx` shows how
 * to ask the server itself.
 */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import QuizNight from "./main.tsx";

export const opens = test("the last answer opens all of them", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const quiz = QuizNight({ readers: [] });
  return [
    ada.sends(quiz.join, { name: "Ada" }),
    // Alone, Ada would open the answers with her own.
    ada.lacks(button("Lock it in")),
    ben.sends(quiz.join, { name: "Ben" }),
    ada.fills(field("Your answer"), "1,500"),
    ada.presses(button("Lock it in")),
    ben.sees(quiz.players, (p) => p[0].answered && !p[1].answered),
    // Nobody reads yet: not the owner, and not the person who answered.
    ada.sees(quiz.readers, []),
    ada.lacks(control("group", "Ada: 1,500, closest")),
    ben.lacks(control("group", "Ada: 1,500, closest")),
    ben.fills(field("Your answer"), "1,5"),
    ben.sends(
      quiz.answer,
      ({ read }) => ({ question: read(quiz.questions)[0] }),
    ).refused("handler"),
    ben.fills(field("Your answer"), "300"),
    ben.presses(button("Lock it in")),
    ada.sees(quiz.opened, true),
    ada.sees(control("group", "Ben: 300").count, 1),
    ben.sees(control("group", "Ada: 1,500, closest").count, 1),
    ben.sees(quiz.answers, (a) => a.length === 2 && a[0].number === 1500),
  ];
});

export const closes = test("the next question closes them again", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const quiz = QuizNight({ readers: [] });
  return [
    ada.sends(quiz.join, { name: "Ada" }),
    ben.sends(quiz.join, { name: "Ben" }),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1",
    })),
    ada.sends(quiz.next, ({ read }) => ({ after: read(quiz.questions)[0] }))
      .refused("handler"),
    ben.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "2",
    })),
    // Whoever comes now reads nothing and can no longer answer.
    cleo.sends(quiz.join, { name: "Cleo" }),
    cleo.lacks(control("group", "Ben: 2, closest")),
    cleo.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1665",
    })).refused("handler"),
    // Two people press for the next question, and it is the second one.
    ada.sends(quiz.next, ({ read }) => ({ after: read(quiz.questions)[0] })),
    ben.sends(quiz.next, ({ read }) => ({ after: read(quiz.questions)[0] })),
    ben.sees(quiz.question, "How many bones does a grown person have?"),
    ben.sees(quiz.readers, []),
    ben.lacks(control("group", "Ben: 2, closest")),
    ben.sees(quiz.players, (p) => p.every((one) => !one.answered)),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[1],
      text: "210",
    })),
    ben.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[1],
      text: "300",
    })),
    cleo.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[1],
      text: "100",
    })),
    // A press that was meant for the first question comes late.
    ada.sends(quiz.next, ({ read }) => ({ after: read(quiz.questions)[0] })),
    ben.sees(control("group", "Ada: 210, closest").count, 1),
  ];
});

export const odd = test("an answer is one number from a player", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const quiz = QuizNight({ readers: [] });
  return [
    ada.sends(quiz.join, { name: "Ada" }),
    ben.sends(quiz.join, { name: "Ben" }),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: " ",
    })).refused("handler"),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "many",
    })).refused("handler"),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1e13",
    })).refused("handler"),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[3],
      text: "204",
    })).refused("handler"),
    cleo.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "5",
    })).refused("handler"),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "5",
    })),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1665",
    })).refused("handler"),
  ];
});

export const own = test("the number of whoever asks is the right one", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const quiz = QuizNight({ readers: [] });
  return [
    ada.sends(quiz.join, { name: "Ada" }),
    ben.sends(quiz.join, { name: "Ben" }),
    ada.sends(quiz.ask, { question: "How old is the cat?", text: "7" })
      .refused("handler"),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1665",
    })),
    ben.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "2000",
    })),
    cleo.sends(quiz.join, { name: "Cleo" }),
    ada.sends(quiz.ask, { question: "How old is the cat?", text: "" })
      .refused("handler"),
    ada.fills(field("Your question"), "How old is the cat?"),
    ada.fills(field("The right number"), "7"),
    ada.presses(button("Ask it")),
    cleo.sees(quiz.question, "How old is the cat?"),
    ada.lacks(control("group", "Ada: 7, asked")),
    ada.lacks(field("Your answer")),
    ben.fills(field("Your answer"), "12"),
    ben.presses(button("Lock it in")),
    cleo.fills(field("Your answer"), "9"),
    cleo.presses(button("Lock it in")),
    ben.sees(control("group", "Ada: 7, asked").count, 1),
    ben.sees(control("group", "Cleo: 9, closest").count, 1),
    // Ada has a point for the first question and none for her own.
    ben.sees(control("group", "Points of Ada").textContent, "Ada1"),
    ben.sees(control("group", "Points of Cleo").textContent, "Cleo1"),
  ];
});

export const gone = test("the owner goes on without somebody", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const quiz = QuizNight({ readers: [] });
  return [
    ada.sends(quiz.join, { name: "Ada" }),
    ben.sends(quiz.join, { name: "Ben" }),
    cleo.sends(quiz.join, { name: "Cleo" }),
    ben.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1600",
    })),
    ben.lacks(button("Go on without Cleo")),
    ben.sends(
      quiz.goOnWithout,
      ({ read }) => ({ person: read(quiz.players)[2].person }),
    ).refused("role"),
    ada.presses(button("Go on without Cleo")),
    // Ada has not answered, so this opens nothing for her.
    ada.sees(quiz.opened, false),
    ada.sees(quiz.readers, []),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1700",
    })),
    ada.sees(quiz.opened, true),
    cleo.lacks(control("group", "Ada: 1,700, closest")),
  ];
});

export const unsent = test("a number stays with its question", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const quiz = QuizNight({ readers: [] });
  return [
    ada.sends(quiz.join, { name: "Ada" }),
    ben.sends(quiz.join, { name: "Ben" }),
    ben.fills(field("Your answer"), "1500"),
    ben.sees(field("Your answer").value, "1500"),
    ada.fills(field("Your answer"), "1700"),
    ada.presses(button("Lock it in")),
    ada.presses(button("Go on without Ben")),
    ada.presses(button("Next question")),
    ben.sends(quiz.join, { name: "Ben" }),
    ben.sees(field("Your answer").value, ""),
    ben.sees(button("Lock it in").disabled, true),
  ];
});

export const waiting = test("going on without the last one opens", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const quiz = QuizNight({ readers: [] });
  return [
    ada.sends(quiz.join, { name: "Ada" }),
    ben.sends(quiz.join, { name: "Ben" }),
    cleo.sends(quiz.join, { name: "Cleo" }),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1700",
    })),
    ben.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1600",
    })),
    // Ben has answered, so this does nothing.
    ada.sends(
      quiz.goOnWithout,
      ({ read }) => ({ person: read(quiz.players)[1].person }),
    ),
    ada.sees(quiz.players, (p) => p.length === 3),
    ada.presses(button("Go on without Cleo")),
    ben.sees(control("group", "Ada: 1,700, closest").count, 1),
    cleo.lacks(control("group", "Ada: 1,700, closest")),
  ];
});

export const far = test("a number can be far from all others", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const quiz = QuizNight({ readers: [] });
  return [
    ada.sends(quiz.join, { name: "Ada" }),
    ben.sends(quiz.join, { name: "Ben" }),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "-0.0001",
    })),
    ben.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "999,999,999,999.25",
    })),
    ada.sees(control("group", "Ben: 999,999,999,999.25").count, 1),
    ben.sees(control("group", "Ada: 0, closest").count, 1),
  ];
});

export const full =
  test("a full quiz stays open and takes no question", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const quiz = QuizNight({ readers: [], stored: 3498 });
    return [
      ada.sends(quiz.join, { name: "Ada" }),
      ben.sends(quiz.join, { name: "Ben" }),
      ada.sends(quiz.answer, ({ read }) => ({
        question: read(quiz.questions)[0],
        text: "1",
      })),
      ben.sends(quiz.answer, ({ read }) => ({
        question: read(quiz.questions)[0],
        text: "2",
      })),
      ada.sees(control("group", "Ben: 2, closest").count, 1),
      ada.lacks(button("Next question")),
      ada.lacks(button("Ask it")),
      ada.sends(quiz.next, ({ read }) => ({ after: read(quiz.questions)[0] }))
        .refused("handler"),
      ada.sends(quiz.ask, { question: "How old is the cat?", text: "7" })
        .refused("handler"),
    ];
  });

export const cheat = test("everybody sees that somebody reads early", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  // `cf bind` by an owner has this result during a question.
  const quiz = QuizNight({ readers: [ada] });
  return [
    ben.sees(control("alert", "Opened early").count, 1),
    ada.sends(quiz.join, { name: "Ada" }),
    ben.sends(quiz.join, { name: "Ben" }),
    ben.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1665",
    })).refused("handler"),
  ];
});

export const tie = test("two equally close answers both get the point", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const quiz = QuizNight({
    readers: [],
    questions: [{
      text: "How many liters are in the glass?",
      unit: "liters",
      number: 0.2,
    }],
  });
  return [
    ada.sends(quiz.join, { name: "Ada" }),
    ben.sends(quiz.join, { name: "Ben" }),
    cleo.sends(quiz.join, { name: "Cleo" }),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "0.1",
    })),
    ben.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "0.3",
    })),
    cleo.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "0.5",
    })),
    ada.sees(control("group", "Ada: 0.1, closest").count, 1),
    ada.sees(control("group", "Ben: 0.3, closest").count, 1),
    ada.sees(control("group", "Points of Ada").textContent, "Ada1"),
    ada.sees(control("group", "Points of Ben").textContent, "Ben1"),
    ada.sees(control("group", "Points of Cleo").textContent, "Cleo0"),
  ];
});

export const strangers = test("only a player goes on", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const quiz = QuizNight({ readers: [] });
  return [
    ada.sends(quiz.join, { name: "Ada" }),
    cleo.sends(quiz.join, { name: "Cleo" }),
    ada.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1500",
    })),
    cleo.sends(quiz.answer, ({ read }) => ({
      question: read(quiz.questions)[0],
      text: "1600",
    })),
    ada.sees(quiz.opened, true),
    ben.sends(quiz.next, ({ read }) => ({ after: read(quiz.questions)[0] }))
      .refused("handler"),
    ada.sees(quiz.opened, true),
    ada.sends(quiz.next, ({ read }) => ({ after: read(quiz.questions)[0] })),
    ada.sees(quiz.opened, false),
  ];
});

export const nobody = test("a question without answers stays closed", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const quiz = QuizNight({ readers: [] });
  return [
    ben.sends(quiz.join, { name: "Ben" }),
    // Ada has not joined, and Ben has not answered.
    ada.sends(quiz.goOnWithout, ({ read }) => ({
      person: read(quiz.players)[0].person,
    })),
    ada.sees(quiz.players, []),
    ada.sees(quiz.opened, false),
  ];
});
