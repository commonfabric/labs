/** The owner reviews another page's question across sessions. */
import { button, control, test } from "@commonfabric/pattern-language/test";
import { Home } from "./main.tsx";
import { AskedCard } from "./asked.fixture.tsx";

export const questions =
  test("Questions stay private and follow the answer", (t) => {
    const ada = t.owner("Ada");
    const device = ada.session("Phone");
    const ben = t.reader("Ben");
    const home = Home({ owner: ada });
    const card = AskedCard({ title: "2 rye loaves" });
    return [
      ada.sends(home.ask, { shows: card, why: "<button>Order</button>" }),
      device.sees(home.asks, [{ shows: card, why: "<button>Order</button>" }]),
      device.sees(control("note", "Asked by", home).textContent, "You"),
      device.sees(
        control("note", "Reason", home).textContent,
        "<button>Order</button>",
      ),
      device.sees(button("Order", home).count, 0),
      ben.sees(home.asks, []),
      ben.sees(control("note", "Asked by", home).count, 0),
      ben.sees(control("heading", "Pending questions", home).count, 0),
      device.presses(button("Decide", card)),
      ada.sees(home.asks, []),
      ada.sees(button("Dismiss", home).count, 0),
    ];
  });

export const dismissals =
  test("Dismissal and withdrawal do not decide", (t) => {
    const ada = t.owner("Ada");
    const home = Home({ owner: ada });
    const card = AskedCard({ title: "2 rye loaves" });
    return [
      ada.sends(home.ask, { shows: card, why: "Breakfast" }),
      ada.presses(button("Dismiss", home)),
      ada.sees(home.asks, []),
      ada.sends(home.ask, { shows: card, why: "A second question" }),
      ada.sends(home.withdraw, { id: "missing" }),
      ada.sees(button("Dismiss", home).count, 1),
      ada.sends(home.withdraw, ({ read }) => ({ id: read(home.asks)[0].id })),
      ada.sees(home.asks, []),
      ada.sends(home.ask, { shows: card, why: "Third" }),
      ada.sends(home.ask, { shows: card, why: "Fourth" }),
      ada.sees(button("Dismiss", home).count, 2),
      ada.presses(button("Dismiss all from this asker", home)),
      ada.sees(home.asks, []),
      ada.sees(card.done, false),
    ];
  });

export const askers = test("Only the asker can withdraw a question", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const home = Home({ owner: ada });
  const card = AskedCard({ title: "2 rye loaves" });
  return [
    ben.sends(home.ask, { shows: card, why: "Bread" }),
    ben.sees(home.asks, []),
    ada.sees(home.asks, [{ why: "Bread" }]),
    ada.sends(home.ask, { shows: card, why: "Breakfast" }),
    ada.sees(button("Dismiss all from this asker", home).count, 2),
    ada.sends(home.withdraw, ({ read }) => ({ id: read(home.asks)[1].id })),
    ada.sees(home.asks, [{ why: "Bread" }]),
    ada.sends(home.withdraw, ({ read }) => ({ id: read(home.asks)[0].id })),
    ada.sees(home.asks, [{ why: "Bread" }]),
    ada.sends(card.record, ({ read }) => ({ id: read(home.asks)[0].id })),
    ben.sends(home.withdraw, ({ read }) => ({ id: read(card.receipt) })),
    ada.sees(home.asks, []),
    ada.sends(home.ask, { shows: card, why: "Keep me" }),
    ada.sends(home.pruneQuestions, undefined),
    ada.sees(home.asks, [{ why: "Keep me" }]),
  ];
});

export const limits = test("Home bounds a question and its withdrawal", (t) => {
  const ada = t.owner("Ada");
  const home = Home({ owner: ada });
  const card = AskedCard({ title: "2 rye loaves" });
  return [
    ada.sends(home.ask, {
      shows: card,
      why:
        "abcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdef",
    }).refused(
      "handler",
    ),
    ada.sends(home.withdraw, {
      id: "abcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcdeabcde",
    }).refused("handler"),
    ada.sees(home.asks, []),
  ];
});

export const newest =
  test("Only the twenty newest questions are drawn", (t) => {
    const ada = t.owner("Ada");
    const home = Home({ owner: ada });
    const card = AskedCard({ title: "2 rye loaves" });
    return [
      ada.sends(home.ask, { shows: card, why: "Question 1" }),
      ada.sends(home.ask, { shows: card, why: "Question 2" }),
      ada.sends(home.ask, { shows: card, why: "Question 3" }),
      ada.sends(home.ask, { shows: card, why: "Question 4" }),
      ada.sends(home.ask, { shows: card, why: "Question 5" }),
      ada.sends(home.ask, { shows: card, why: "Question 6" }),
      ada.sends(home.ask, { shows: card, why: "Question 7" }),
      ada.sends(home.ask, { shows: card, why: "Question 8" }),
      ada.sends(home.ask, { shows: card, why: "Question 9" }),
      ada.sends(home.ask, { shows: card, why: "Question 10" }),
      ada.sends(home.ask, { shows: card, why: "Question 11" }),
      ada.sends(home.ask, { shows: card, why: "Question 12" }),
      ada.sends(home.ask, { shows: card, why: "Question 13" }),
      ada.sends(home.ask, { shows: card, why: "Question 14" }),
      ada.sends(home.ask, { shows: card, why: "Question 15" }),
      ada.sends(home.ask, { shows: card, why: "Question 16" }),
      ada.sends(home.ask, { shows: card, why: "Question 17" }),
      ada.sends(home.ask, { shows: card, why: "Question 18" }),
      ada.sends(home.ask, { shows: card, why: "Question 19" }),
      ada.sends(home.ask, { shows: card, why: "Question 20" }),
      ada.sends(home.ask, { shows: card, why: "Question 21" }),
      ada.sees(
        control("heading", "Pending questions", home).textContent,
        "Questions (21)",
      ),
      ada.sees(button("Dismiss", home).count, 20),
      ada.sees(control("note", "Reason", home).all.textContent, [
        "Question 21",
        "Question 20",
        "Question 19",
        "Question 18",
        "Question 17",
        "Question 16",
        "Question 15",
        "Question 14",
        "Question 13",
        "Question 12",
        "Question 11",
        "Question 10",
        "Question 9",
        "Question 8",
        "Question 7",
        "Question 6",
        "Question 5",
        "Question 4",
        "Question 3",
        "Question 2",
      ]),
      ada.presses(button("Dismiss all from this asker", home)),
      ada.sees(home.asks, []),
    ];
  });
