/** Checks the editor's initial text and the adjacent preview. */

import { control, field, test } from "@commonfabric/pattern-language/test";

import CodeEditorCell from "./main.tsx";

/** Empty fills require the editor and status to be present without sending an edit. */
export const preview =
  test("reflects the Markdown field in the preview", (t) => {
    const ada = t.owner("Ada");
    const ben = t.reader("Ben");
    const editor = CodeEditorCell({});
    const blank = CodeEditorCell({});
    return [
      ada.sees(editor.name, "Code Editor Test"),
      ada.sees(editor.content, ""),
      ada.sends(editor.setContent, { content: "const x = 1;" }),
      ada.sees(editor.content, "const x = 1;"),
      ada.fills(field("Markdown", editor), ""),
      ben.fills(control("status", "Content: const x = 1;", editor), ""),
      ben.sends(editor.setContent, { content: "" }).refused("policy"),
      ada.sees(editor.content, "const x = 1;"),
      ada.sends(editor.setContent, { content: "" }),
      ben.sees(editor.content, ""),
      ben.sees(blank.content, ""),
      ben.fills(control("status", "Content:", blank), ""),
    ];
  });
