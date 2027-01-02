/** Several people vote, change their minds and see the same result. */

import { button, field, test } from "@commonfabric/pattern-language/test";

import MovieNight from "./main.tsx";

export const votes = test("each person has one vote and can move it", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const night = MovieNight({});
  return [
    ada.sees(night.result, "What shall we watch?"),
    ada.sends(night.join, { name: "Ada" }),
    ben.sends(night.join, { name: "Ben" }),
    ada.presses(button("Vote: Paddington 2")),
    ben.sees(night.result, "Paddington 2"),
    ben.presses(button("Vote: Spirited Away")),
    ada.sees(night.result, "Paddington 2 or Spirited Away"),
    // A second vote moves the first one.
    ada.presses(button("Vote: Spirited Away")),
    ben.sees(night.result, "Spirited Away"),
    ben.sees(night.films, (f) => f[0].votes === 0 && f[1].votes === 2),
    // Pressing the same film again takes the vote back.
    ben.presses(button("Vote: Spirited Away")),
    // Repeating an event, as two open pages can, does not turn it around.
    ada.sends(
      night.vote,
      ({ read }) => ({ film: read(night.films)[1].film, yes: true }),
    ),
    ada.sees(night.films, (f) => f[1].votes === 1),
  ];
});

export const guests = test("only people with a name can vote", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const night = MovieNight({});
  return [
    ada.sends(night.join, { name: "Ada" }),
    ben.lacks(button("Vote: Paddington 2")),
    ben.sends(
      night.vote,
      ({ read }) => ({ film: read(night.films)[0].film, yes: true }),
    )
      .refused("handler"),
    ben.sends(night.suggest, { title: "Jaws" }).refused("handler"),
    ben.sends(
      night.removeFilm,
      ({ read }) => ({ film: read(night.films)[0].film }),
    ).refused("handler"),
    ada.sees(night.result, "What shall we watch?"),
    ada.sees(night.films, (f) => f.length === 6),
  ];
});

export const closes = test("the owner closes the vote", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const night = MovieNight({});
  return [
    ada.sends(night.join, { name: "Ada" }),
    ben.sends(night.join, { name: "Ben" }),
    ada.sends(night.close, undefined).refused("handler"),
    ada.presses(button("Vote: Paddington 2")),
    ben.presses(button("Vote: Spirited Away")),
    ben.lacks(button("Close the vote")),
    ben.sends(night.close, undefined).refused("role"),
    // Chance decides after a tie. In a test it always decides in the same way.
    ada.presses(button("Close the vote")),
    ben.sees(night.result, "Paddington 2"),
    // The second of two quick presses does not draw again. Each of these would
    // change the film in half of all cases.
    ada.sends(night.close, undefined),
    ada.sends(night.close, undefined),
    ada.sends(night.close, undefined),
    ada.sends(night.close, undefined),
    ben.sees(night.result, "Paddington 2"),
    ben.sends(night.suggest, { title: "Jaws" }).refused("handler"),
    ben.sends(
      night.removeFilm,
      ({ read }) => ({ film: read(night.films)[2].film }),
    ).refused("handler"),
    ben.lacks(button("Vote: Paddington 2")),
    ben.sends(
      night.vote,
      ({ read }) => ({ film: read(night.films)[0].film, yes: true }),
    )
      .refused("handler"),
    ada.presses(button("Vote again")),
    ben.sees(night.result, "Paddington 2 or Spirited Away"),
  ];
});

export const ownTime = test("each person has their own time limit", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.reader("Cleo");
  const night = MovieNight({});
  return [
    ben.presses(button("100 min")),
    ben.sees(night.films, (f) => f[0].tooLong && !f[2].tooLong),
    ada.sees(night.films, (f) => !f[0].tooLong),
    // A reader has a value of their own too, but no vote.
    cleo.presses(button("120 min")),
    cleo.sees(night.films, (f) => !f[0].tooLong && f[1].tooLong),
    cleo.sends(night.join, { name: "Cleo" }).refused("role"),
  ];
});

export const suggests = test("a film that nobody wants can go", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const night = MovieNight({});
  return [
    ben.sends(night.join, { name: "Ben" }),
    ben.fills(field("Another film"), "The Red Turtle"),
    ben.presses(field("Another film")),
    ada.sees(night.films, (f) => f.length === 7),
    ben.presses(button("Vote: The Red Turtle")),
    ada.sends(
      night.removeFilm,
      ({ read }) => ({ film: read(night.films)[6].film }),
    ).refused("handler"),
    ben.presses(button("Vote: The Red Turtle")),
    ben.presses(button("Remove: The Red Turtle")),
    ada.sees(night.films, (f) => f.length === 6),
    // The second of two quick presses hits the next film, which can come back.
    ben.presses(button("Remove: Spirited Away")),
    ben.presses(button("Remove: The Princess Bride")),
    ben.presses(button("Undo")),
    ben.lacks(button("Undo")),
    ada.sees(
      night.films,
      (f) => f.length === 5 && f[4].title === "The Princess Bride",
    ),
  ];
});
