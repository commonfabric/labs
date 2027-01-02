/** Plays the language model, and checks that no answer gets lost. */

import {
  button,
  control,
  field,
  mock,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import { LongAnswer } from "./long-answer.fixture.tsx";
import { LongReply } from "./long-reply.fixture.tsx";
import Practice from "./main.tsx";

export const takesTurns = test("asks, listens and asks again", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    mock("model", {
      ok: "You were clear. Try one example.\n\nWhat did you learn there?",
    }),
    ada.fills(field("What it is about"), "Front desk of a hotel"),
    ada.presses(button("Start")),
    ada.sees(page.talk, "Front desk of a hotel"),
    ada.sees(page.question, "Tell me about yourself."),
    ada.fills(field("Your answer"), " I like people. "),
    ada.presses(button("Answer and ask the model")),
    ada.sees(page.waiting, true),
    // The answer is kept at once, and the card waits for the next question.
    ada.sees(page.rounds, [{
      question: "Tell me about yourself.",
      answer: "I like people.",
      feedback: "",
    }]),
    ada.sees(page.question, ""),
    ada.lacks(field("Your answer")),
    wait(1),
    ada.sees(page.waiting, false),
    ada.sees(page.rounds, [{
      answer: "I like people.",
      feedback: "You were clear. Try one example.",
    }]),
    ada.sees(page.question, "What did you learn there?"),
  ];
});

export const withoutModel = test("goes on without a model", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    ada.presses(button("Oral exam")),
    ada.presses(button("Start")),
    ada.sees(page.talk, "Oral exam"),
    ada.sees(page.question, "What is your subject about, in three sentences?"),
    ada.presses(button("Only keep my answer")).refused("handler"),
    ada.fills(field("Your answer"), "It is about cells."),
    ada.presses(button("Only keep my answer")),
    ada.sees(page.waiting, false),
    ada.sees(page.rounds, [{ answer: "It is about cells.", sent: "" }]),
    ada.sees(
      page.question,
      "Explain the most important term of your subject.",
    ),
    ada.presses(button("Another question")),
    ada.sees(page.question, "Give an example from everyday life."),
  ];
});

export const tellsTheModel = test("sends only what the page says", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    ada.presses(button("Talk with the landlord")),
    ada.fills(field("What it is about"), " The heating is broken "),
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "Cold for two weeks."),
    ada.presses(button("Only keep my answer")),
    ada.fills(field("Your answer"), "Repair it by Friday."),
    ada.presses(button("Answer and ask the model")),
    ada.sees(page.rounds, [{ sent: "" }, {
      sent:
        "The conversation: Talk with the landlord\nThe heating is broken\n\nAsked before:\n- What is this about?\n\nThe question:\nWhat exactly do you want me to do, and by when?\n\nThe answer:\nRepair it by Friday.",
    }]),
    ada.sees(
      page.prompt,
      "The conversation: Talk with the landlord\nThe heating is broken\n\nAsked before:\n- What is this about?\n\nThe question:\nWhat exactly do you want me to do, and by when?\n\nThe answer:\nRepair it by Friday.",
    ),
  ];
});

export const survivesFailure =
  test("keeps the answer when the model fails", (t) => {
    const ada = t.owner("Ada");
    const page = Practice({});
    return [
      mock("model", { error: "Timeout" }),
      mock("model", { ok: " \n " }),
      mock("model", { ok: "Good.\nAnd then?" }),
      mock("model", { error: "Closed" }),
      ada.presses(button("Start")),
      ada.fills(field("Your answer"), "I like people."),
      ada.presses(button("Answer and ask the model")),
      ada.sees(page.waiting, true),
      wait(1),
      ada.sees(page.rounds, [{
        answer: "I like people.",
        problem: "Timeout",
      }]),
      // The list goes on, and the card stays as it is from now on.
      ada.sees(page.question, "Why do you want to work here?"),
      ada.presses(button("Ask the model about: Tell me about yourself.")),
      ada.sees(page.waiting, true),
      ada.sees(page.question, "Why do you want to work here?"),
      wait(1),
      ada.sees(page.rounds, [{ problem: "Empty" }]),
      ada.presses(button("Ask the model about: Tell me about yourself.")),
      ada.sees(page.waiting, true),
      wait(1),
      ada.sees(page.rounds, [{ problem: "", feedback: "Good." }]),
      ada.sees(page.question, "Why do you want to work here?"),
      ada.presses(button("Ask the model about: Tell me about yourself.")),
      ada.sees(page.waiting, true),
      wait(1),
      ada.sees(page.rounds, [{ problem: "Closed", feedback: "Good." }]),
      ada.presses(button("Answer that one")),
      ada.sees(page.question, "And then?"),
    ];
  });

export const slowModel = test("does not wait for a slow model", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    // The first request is given up before it gets this reply.
    mock("model", { ok: "Second.\nSecond question?" }),
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "One"),
    ada.presses(button("Answer and ask the model")),
    ada.sees(page.waiting, true),
    ada.presses(button("Do not wait, ask from the list")),
    ada.sees(page.question, "Why do you want to work here?"),
    ada.fills(field("Your answer"), "Two"),
    // The model reads one answer at a time, and gives up the first one.
    ada.presses(button("Answer and ask the model")),
    ada.sees(page.rounds, [{ problem: "Left" }, { problem: "" }]),
    ada.presses(button("Do not wait, ask from the list")),
    wait(1),
    ada.sees(page.rounds, [
      { answer: "One", feedback: "" },
      { answer: "Two", feedback: "Second." },
    ]),
    // The late reply does not change the question that Ada is answering.
    ada.sees(
      page.question,
      "Tell me about a problem at work that you solved.",
    ),
  ];
});

export const strange = test("takes a strange reply only as text", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    mock("model", {
      ok: "## <b>Good</b>\u202e\n* Try\u200b   more.\n\n**Why here?**\n",
    }),
    mock("model", { ok: "Only one sentence." }),
    mock("model", {
      ok: "Good.\nTell me about a problem at work that you solved.",
    }),
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "One"),
    ada.presses(button("Answer and ask the model")),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.rounds, [{ feedback: "<b>Good</b> Try more." }]),
    ada.sees(page.question, "Why here?"),
    ada.fills(field("Your answer"), "Two"),
    ada.presses(button("Answer and ask the model")),
    ada.sees(page.waiting, true),
    wait(1),
    // Without a question of the model, the list goes on.
    ada.sees(page.rounds, [{}, { feedback: "Only one sentence.", next: "" }]),
    ada.sees(page.question, "Why do you want to work here?"),
    ada.presses(button("Another question")),
    ada.fills(field("Your answer"), "Three"),
    ada.presses(button("Answer and ask the model")),
    ada.sees(page.waiting, true),
    wait(1),
    // The model repeated the question that was just answered.
    ada.sees(page.rounds, [{}, {}, { feedback: "Good.", next: "" }]),
    ada.sees(page.question, "What are you not good at yet?"),
  ];
});

export const triesAgain = test("asks an earlier question again", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "One"),
    ada.presses(button("Only keep my answer")),
    ada.presses(button("Try again: Tell me about yourself.")),
    ada.sees(page.question, "Tell me about yourself."),
    ada.lacks(button("Try again: Tell me about yourself.")),
    ada.fills(field("Your answer"), "Better"),
    ada.presses(button("Only keep my answer")),
    ada.sees(page.rounds, [
      { answer: "One", nth: 1 },
      { answer: "Better", nth: 2 },
    ]),
    ada.sees(page.question, "Why do you want to work here?"),
    ada.fills(field("Your answer"), "Three"),
    ada.presses(button("Answer and ask the model")),
    // The model gets a question once, also if it was answered twice.
    ada.sees(page.rounds, [{}, {}, {
      sent:
        "The conversation: Job interview\n\nAsked before:\n- Tell me about yourself.\n\nThe question:\nWhy do you want to work here?\n\nThe answer:\nThree",
    }]),
  ];
});

export const quick = test("does one thing for two quick presses", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    ada.sends(page.start, { kind: "exam", about: "Biology" }),
    ada.sends(page.start, { kind: "exam", about: "Biology" }),
    ada.sees(page.talks, [{ about: "Biology" }]),
    // The page still showed the first question when the second press came.
    ada.sends(page.fromList, ({ read }) => ({
      talk: read(page.talks)[0],
      instead: "What is your subject about, in three sentences?",
    })),
    ada.sends(page.fromList, ({ read }) => ({
      talk: read(page.talks)[0],
      instead: "What is your subject about, in three sentences?",
    })),
    ada.sees(
      page.question,
      "Explain the most important term of your subject.",
    ),
    ada.fills(field("Your answer"), "A cell divides."),
    ada.sends(page.answer, {
      question: "Explain the most important term of your subject.",
      ask: true,
    }),
    ada.sends(page.answer, {
      question: "Explain the most important term of your subject.",
      ask: true,
    }),
    // The page still showed the text when this press came.
    ada.sends(page.answer, {
      question: "Explain the most important term of your subject.",
      text: "",
      ask: true,
    }),
    ada.sees(page.rounds, [{ answer: "A cell divides." }]),
    ada.sees(page.attempt, 1),
    ada.sends(page.ask, ({ read }) => ({
      round: read(page.rounds)[0],
      attempt: 0,
    })),
    ada.sees(page.attempt, 1),
  ];
});

export const severalTalks = test("keeps several practices apart", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "One"),
    ada.presses(button("Only keep my answer")),
    ada.lacks(button("Remove this empty practice")),
    ada.presses(button("Practice something else")),
    ada.presses(button("Oral exam")),
    ada.fills(field("What it is about"), "Biologie"),
    ada.presses(button("Start")),
    ada.presses(control("form", "Start a practice")),
    ada.lacks(button("Start")),
    ada.sees(page.rounds, []),
    ada.sees(page.question, "What is your subject about, in three sentences?"),
    ada.fills(field("What this practice is about"), " Biology "),
    ada.sees(page.talk, "Biology"),
    ada.presses(button("Job interview")),
    ada.sees(page.rounds, [{ answer: "One" }]),
    ada.sees(page.question, "Why do you want to work here?"),
    ada.sends(page.removeTalk, ({ read }) => ({ talk: read(page.talks)[0] }))
      .refused("handler"),
    ada.presses(button("Biology")),
    ada.presses(button("Remove this empty practice")),
    ada.sees(page.talks, [{ kind: "job" }]),
    ada.sees(page.talk, "Job interview"),
    ada.sees(page.rounds, [{ answer: "One" }]),
  ];
});

export const ownDraft = test("keeps a draft with its practice", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "I like people"),
    ada.presses(button("Practice something else")),
    ada.presses(button("Oral exam")),
    ada.presses(button("Start")),
    ada.presses(control("form", "Start a practice")),
    // The other practice has an empty field, and nothing to keep.
    ada.presses(button("Only keep my answer")).refused("handler"),
    ada.presses(button("Job interview")),
    ada.presses(button("Only keep my answer")),
    ada.sees(page.rounds, [{ answer: "I like people" }]),
  ];
});

export const ownQuestion = test("keeps a draft with its question", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    mock("model", { ok: "Good.\nWhat comes next?" }),
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "One"),
    ada.presses(button("Answer and ask the model")),
    ada.sees(page.waiting, true),
    ada.presses(button("Do not wait, ask from the list")),
    ada.fills(field("Your answer"), "Because"),
    wait(1),
    ada.presses(button("Answer that one")),
    ada.sees(page.question, "What comes next?"),
    ada.lacks(field("Your answer")),
    // No press can store it with this question.
    ada.sends(page.answer, { question: "What comes next?", ask: false }),
    ada.sees(page.rounds, [{ answer: "One" }]),
    ada.presses(button("Go back to it")),
    ada.sees(page.question, "Why do you want to work here?"),
    ada.presses(button("Answer that one")),
    ada.presses(button("Throw it away")),
    ada.fills(field("Your answer"), "Two"),
    ada.presses(button("Only keep my answer")),
    ada.sees(page.rounds, [{ answer: "One" }, {
      question: "What comes next?",
      answer: "Two",
    }]),
  ];
});

export const lateReply = test("a late or second reply changes nothing", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "One"),
    ada.presses(button("Answer and ask the model")),
    ada.sends(page.take, { attempt: 1, reply: "Good.\nWhy?", problem: "" }),
    ada.sends(page.take, { attempt: 1, reply: "Bad.\nNo?", problem: "" }),
    ada.sends(page.take, { attempt: 1, reply: "", problem: "Timeout" }),
    ada.sees(page.rounds, [{ feedback: "Good.", next: "Why?", problem: "" }]),
    ada.fills(field("Your answer"), "Two"),
    ada.presses(button("Answer and ask the model")),
    ada.presses(button("Throw away for good: Why?")),
    // The round of this reply is gone.
    ada.sends(page.take, { attempt: 2, reply: "Bad.\nNo?", problem: "" }),
    ada.sees(page.rounds, [{ feedback: "Good.", next: "Why?", problem: "" }]),
    ada.sees(page.question, "Why?"),
  ];
});

export const throwsAway = test("throws a round away", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    mock("model", { ok: "Good.\nAnd then?" }),
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "One"),
    ada.presses(button("Answer and ask the model")),
    ada.sees(page.waiting, true),
    wait(1),
    ada.sees(page.question, "And then?"),
    ada.presses(button("Throw away for good: Tell me about yourself.")),
    ada.sees(page.rounds, []),
    // Somebody may be answering the question on the card, so it stays.
    ada.sees(page.question, "And then?"),
    ada.fills(field("Your answer"), "Two"),
    ada.presses(button("Answer and ask the model")),
    ada.sees(page.waiting, true),
    ada.presses(button("Throw away for good: And then?")),
    ada.sees(page.waiting, false),
    ada.sees(page.question, "Tell me about yourself."),
  ];
});

export const twoPeople = test("shows a second person the same rounds", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = Practice({});
  return [
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "One"),
    // What Ada is typing is hers, and Ben has nothing to send.
    ben.presses(button("Only keep my answer")).refused("handler"),
    ben.fills(field("Your answer"), "Mine"),
    ada.presses(button("Only keep my answer")),
    ben.sees(page.rounds, [{ answer: "One" }]),
    // Ben answers a question that Ada has already taken away.
    ben.sends(page.answer, { question: "Tell me about yourself.", ask: false })
      .refused("handler"),
    // His text waits for its question, and no other one can get it.
    ben.sees(page.question, "Why do you want to work here?"),
    ben.lacks(field("Your answer")),
    ben.presses(button("Go back to it")),
    ben.presses(button("Only keep my answer")),
    ben.sees(page.rounds, [{ answer: "One" }, {
      question: "Tell me about yourself.",
      answer: "Mine",
    }]),
  ];
});

export const onlyLooks = test("a reader reads and changes nothing", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const page = Practice({});
  return [
    cleo.lacks(button("Start")),
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "One"),
    ada.presses(button("Only keep my answer")),
    cleo.sees(page.rounds, [{ answer: "One" }]),
    cleo.lacks(field("Your answer")),
    cleo.lacks(button("Try again: Tell me about yourself.")),
    cleo.lacks(button("Ask the model about: Tell me about yourself.")),
    cleo.lacks(button("Throw away for good: Tell me about yourself.")),
    cleo.sends(page.answer, {
      question: "Why do you want to work here?",
      text: "Mine",
      ask: true,
    }).refused("role"),
  ];
});

export const crafted = test("takes a reply only for an open request", (t) => {
  const ada = t.owner("Ada");
  const page = Practice({});
  return [
    ada.presses(button("Start")),
    ada.fills(field("Your answer"), "One"),
    ada.presses(button("Only keep my answer")),
    // The model was not asked.
    ada.sends(page.take, { attempt: 0, reply: "Bad.\nWhy?", problem: "" }),
    ada.sees(page.rounds, [{ feedback: "", next: "" }]),
    ada.presses(button("Ask the model about: Tell me about yourself.")),
    // This one belongs to a request that was given up.
    ada.sends(page.take, { attempt: 0, reply: "Bad.\nWhy?", problem: "" }),
    ada.sees(page.rounds, [{ feedback: "", next: "" }]),
    ada.sees(page.waiting, true),
  ];
});

export const lookBack = test("sends at most twelve earlier questions", (t) => {
  const ada = t.owner("Ada");
  const page = LongAnswer({});
  return [
    ada.sends(page.start, { kind: "job", about: "" }),
    ada.sends(page.addRounds, { count: 14 }),
    ada.sends(page.answer, {
      question: "Tell me about yourself.",
      text: "One",
      ask: true,
    }),
    ada.sees(page.last, { first: "Question 3?", count: 12 }),
  ];
});

export const longTexts = test("keeps a text that is too long", (t) => {
  const ada = t.owner("Ada");
  const page = LongAnswer({});
  const long = LongReply({ word: "word ", words: 300, letters: 400 });
  const endless = LongReply({ word: "word ", words: 1000, letters: 40 });
  const good = LongReply({ word: "word ", words: 30, letters: 40 });
  return [
    ada.sends(page.start, { kind: "job", about: "" }),
    ada.sends(page.writeLong, { length: 3001 }),
    ada.sends(page.answer, { question: "Tell me about yourself.", ask: true })
      .refused("handler"),
    ada.sees(page.draftLength, 3001),
    ada.sends(page.writeLong, { length: 3000 }),
    ada.sends(page.answer, { question: "Tell me about yourself.", ask: true }),
    ada.sees(page.draftLength, 0),
    ada.sees(page.lengths, [3000]),
    // Nobody can put a question of any length on the card.
    ada.sends(page.choose, ({ read }) => ({
      talk: read(page.talks)[0],
      question: read(page.rounds)[0].answer,
    })),
    ada.sees(page.questions, [300]),
    ada.sees(good.feedback, 149),
    ada.sees(good.next, 40),
    // A last line of 400 letters is no question. All of it is cut as feedback.
    ada.sees(long.feedback, 595),
    ada.sees(long.next, 0),
    // Only the first 4000 characters are read, and here they end before the
    // question.
    ada.sees(endless.feedback, 595),
    ada.sees(endless.next, 0),
  ];
});
