/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Exercises additions, search and removal through the rendered grid. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Bookmarks from "./main.tsx";

/** Preview URLs identify the visible cards independently of the stored rows. */
export const links =
  test("searches by title, description and URL and removes the selected card", (t) => {
    const ada = t.owner("Ada");
    const board = Bookmarks({});
    return [
      ada.sees(board.name, "🔖 Bookmarks (0)"),
      ada.sees(control("cf-link-preview", "").count, 0),
      ada.sends(board.save, {
        url: "https://alpha.example",
        title: "Alpha",
        description: "Recipes I like",
      }),
      ada.sees(board.name, "🔖 Bookmarks (1)"),
      ada.sees(board.count, 1),
      ada.sees(control("cf-link-preview", "").count, 1),
      ada.sees(control("cf-link-preview", "").url, "https://alpha.example"),
      ada.fills(field("Add a URL..."), "   "),
      ada.presses(field("Add a URL...")),
      ada.fills(field("Add a URL..."), ""),
      ada.presses(field("Add a URL...")),
      ada.sees(board.count, 1),
      ada.fills(field("Add a URL..."), "  https://beta.example  "),
      ada.presses(field("Add a URL...")),
      ada.fills(field("Add a URL..."), "https://gamma.example"),
      ada.presses(field("Add a URL...")),
      ada.sees(board.bookmarks, [{ url: "https://alpha.example" }, {
        url: "https://beta.example",
        title: "",
      }, { url: "https://gamma.example" }]),
      ada.sees(board.name, "🔖 Bookmarks (3)"),
      ada.sees(control("cf-link-preview", "").all.url, [
        "https://alpha.example",
        "https://beta.example",
        "https://gamma.example",
      ]),
      ada.fills(field("Search bookmarks..."), "ALPHA"),
      ada.sees(control("cf-link-preview", "").all.url, [
        "https://alpha.example",
      ]),
      ada.fills(field("Search bookmarks..."), "recipes"),
      ada.sees(control("cf-link-preview", "").all.url, [
        "https://alpha.example",
      ]),
      ada.fills(field("Search bookmarks..."), "example"),
      ada.sees(control("cf-link-preview", "").all.url, [
        "https://alpha.example",
        "https://beta.example",
        "https://gamma.example",
      ]),
      ada.fills(field("Search bookmarks..."), "gamma"),
      ada.sees(control("cf-link-preview", "").all.url, [
        "https://gamma.example",
      ]),
      ada.sees(button("Remove https://gamma.example").title, "Remove bookmark"),
      ada.presses(button("Remove https://gamma.example")),
      ada.sees(board.bookmarks, [{ url: "https://alpha.example" }, {
        url: "https://beta.example",
      }]),
      ada.sees(control("cf-link-preview", "").count, 0),
      ada.fills(field("Search bookmarks..."), ""),
      ada.sees(button("Remove https://alpha.example").title, "Remove bookmark"),
      ada.presses(button("Remove https://alpha.example")),
      ada.sees(board.bookmarks, [{ url: "https://beta.example" }]),
      ada.sees(control("cf-link-preview", "").all.url, [
        "https://beta.example",
      ]),
      ada.sees(board.name, "🔖 Bookmarks (1)"),
    ];
  });
