/** Checks the note's line search and translations of the same content. */

import { mock, test, wait } from "@commonfabric/pattern-language/test";

import Note from "./note.tsx";
import { translatePattern } from "./translate.ts";

/** Searching after an edit reads the current lines in document order. */
export const grep = test("filters full lines by a literal substring", (t) => {
  const a = t.owner("Ada");
  const note = Note({ title: "Tools" });
  return [
    a.sends(note.editContent, {
      detail: { value: "Line one\nLine two\nLine three" },
    }),
    a.sees(note.grep, ["Line two"]).given({ query: "two" }),
    a.sees(note.grep, []).given({ query: "Two" }),
    a.sends(note.editContent, { detail: { value: "Kept" } }),
    a.sees(note.content, "Kept"),
    a.sends(note.editContent, { detail: { value: "Edited" } }),
    a.sees(note.content, "Edited"),
    a.sees(note.grep, []).given({ query: "two" }),
    a.sees(note.grep, ["Edited"]).given({ query: "" }),
  ];
});

/** A successful translation preserves all lines from the model. */
export const spanish = test("returns the Spanish translation", (t) => {
  const a = t.owner("Ada");
  const p = translatePattern({
    language: "Spanish",
    content: "Line one\nLine two\nLine three",
  });
  return [
    mock("model", { ok: "Línea uno\nLínea dos\nLínea tres" }),
    a.sees(p.system, "Translate the content to Spanish."),
    a.sees(
      p.prompt,
      "<to_translate>Line one\nLine two\nLine three</to_translate>",
    ),
    a.sees(p.pending, true),
    a.sees(p.result, undefined),
    wait(1),
    a.sees(p.pending, false),
    a.sees(p.result, "Línea uno\nLínea dos\nLínea tres"),
  ];
});

/** The pending output is distinct from the error returned to a caller. */
export const french = test("reports a failed French translation", (t) => {
  const a = t.owner("Ada");
  const p = translatePattern({
    language: "French",
    content: "Line one\nLine two\nLine three",
  });
  return [
    mock("model", { error: "The model is unavailable." }),
    a.sees(p.system, "Translate the content to French."),
    a.sees(p.pending, true),
    a.sees(p.result, undefined),
    wait(1),
    a.sees(p.pending, false),
    a.sees(p.result, "Error occurred"),
  ];
});
