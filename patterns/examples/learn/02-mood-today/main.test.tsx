/** Chooses moods with the buttons and checks what the page answers. */

import { button, test } from "@commonfabric/pattern-language/test";
import MoodToday from "./main.tsx";

export const startsCalm = test("starts with a calm day", (t) => {
  const ada = t.owner("Ada");
  const day = MoodToday({});
  return [
    ada.sees(day.mood, "calm"),
    ada.sees(day.advice, "A good day to finish something slowly."),
  ];
});

export const followsChoice = test("keeps only the last choice", (t) => {
  const ada = t.owner("Ada");
  const day = MoodToday({});
  return [
    ada.presses(button("Angry")),
    ada.sees(day.mood, "angry"),
    ada.sees(day.advice, "Take a walk before you answer that message."),
    ada.presses(button("Bright")),
    ada.sees(day.mood, "bright"),
    ada.sees(day.advice, "Lovely. Share some of it."),
  ];
});

export const samePressTwice = test("stays when pressed again", (t) => {
  const ada = t.owner("Ada");
  const day = MoodToday({ mood: "sad" });
  return [
    ada.presses(button("Sad")),
    ada.sees(day.mood, "sad"),
  ];
});
