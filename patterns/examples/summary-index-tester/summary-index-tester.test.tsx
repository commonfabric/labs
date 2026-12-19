/** Exercises the linked results in a supplied index. */

import { control, field, test } from "@commonfabric/pattern-language/test";

import SummaryIndexBrowser from "./browser.tsx";

/** Links and summaries follow the same filter, in index order. */
export const filter =
  test("searches the summary and name, then clears the search", (t) => {
    const a = t.owner("Ada");
    const browser = SummaryIndexBrowser({
      query: "",
      entries: [{ name: "Groceries", summary: "Milk, eggs and bread" }, {
        name: "Trip plan",
        summary: "Train to the coast",
      }],
    });
    return [
      a.sees(browser.name, "Summary Index Tester"),
      a.fills(control("status", "Index: 2 entries"), ""),
      a.fills(control("status", "Showing 2 results"), ""),
      a.sees(browser.summaries, ["Milk, eggs and bread", "Train to the coast"]),
      a.fills(
        control("rowgroup", "Milk, eggs and breadTrain to the coast"),
        "",
      ),
      a.fills(control("link", "Groceries"), ""),
      a.fills(control("link", "Trip plan"), ""),
      a.fills(control("cell", "Milk, eggs and bread"), ""),
      a.fills(control("cell", "Train to the coast"), ""),
      a.fills(field("Search summaries"), "  COAST "),
      a.sees(browser.summaries, ["Train to the coast"]),
      a.fills(control("cell", "Train to the coast"), ""),
      a.lacks(control("cell", "Milk, eggs and bread")),
      a.fills(control("status", "Showing 1 results"), ""),
      a.fills(control("status", "Index: 2 entries"), ""),
      a.fills(field("Search summaries"), "grocer"),
      a.sees(browser.summaries, ["Milk, eggs and bread"]),
      a.fills(control("cell", "Milk, eggs and bread"), ""),
      a.lacks(control("cell", "Train to the coast")),
      a.fills(field("Search summaries"), "zebra"),
      a.sees(browser.summaries, []),
      a.fills(control("rowgroup", ""), ""),
      a.fills(control("status", "Showing 0 results"), ""),
      a.lacks(control("link", "Groceries")),
      a.lacks(control("link", "Trip plan")),
      a.fills(field("Search summaries"), ""),
      a.sees(browser.name, "Summary Index Tester"),
      a.fills(control("status", "Index: 2 entries"), ""),
      a.fills(control("status", "Showing 2 results"), ""),
      a.sees(browser.summaries, ["Milk, eggs and bread", "Train to the coast"]),
      a.fills(
        control("rowgroup", "Milk, eggs and breadTrain to the coast"),
        "",
      ),
    ];
  });

/** Equal names retain their own summaries and each session searches independently. */
export const sessions =
  test("keeps duplicate names in order and filters only the active session", (t) => {
    const owner = t.owner("Ada");
    const second = owner.session("Other");
    const reader = t.reader("Ben");
    const browser = SummaryIndexBrowser({
      entries: [{ name: "Trip", summary: "Train" }, {
        name: "Trip",
        summary: "Bus",
      }],
    });
    return [
      owner.fills(field("Search summaries"), "  train "),
      owner.sees(browser.summaries, ["Train"]),
      owner.fills(control("link", "Trip"), ""),
      second.sees(browser.summaries, ["Train", "Bus"]),
      second.fills(field("Search summaries"), "BUS"),
      second.sees(browser.summaries, ["Bus"]),
      second.fills(control("link", "Trip"), ""),
      reader.sees(browser.summaries, ["Train", "Bus"]),
      owner.sees(browser.summaries, ["Train"]),
      owner.fills(field("Search summaries"), "   "),
      owner.sees(browser.summaries, ["Train", "Bus"]),
      second.sees(browser.summaries, ["Bus"]),
    ];
  });
