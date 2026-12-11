/**
 * The TypeScript (and TSX/JS) language for the pager. It handles named files in
 * that language family. The selection layer also uses it for filename-free
 * transformed compiler output. Highlighting, structure, incremental editing
 * and the semantic layer all live in the neighboring {@link ./parse.ts} and
 * {@link ./semantics.ts}; this module only adapts them to the {@link Language}
 * contract.
 *
 * Both run on the TypeScript compiler, which is large, so they load when a
 * view prepares this language, and a view that shows no TypeScript does not
 * load them. Until they have loaded, this language shows its source as plain
 * text and has no semantic layer, as {@link Language.prepare} describes.
 */

import type { Language } from "../language.ts";
import { utf8Decoder } from "../decoder.ts";
import { remapStructure } from "../../diffremap.ts";
import {
  createPlainTextHighlighter,
  plainTextDocument,
  plainTextLines,
} from "../plain-text/plain-text.ts";
import { prepareParser } from "../treesitter/adapter.ts";
import type * as Parsing from "./parse.ts";
import type * as SemanticLayer from "./semantics.ts";

/** The parser and the semantic layer, once {@link prepare} has loaded them. */
let loaded:
  | {
    readonly parsing: typeof Parsing;
    readonly semantic: typeof SemanticLayer;
  }
  | undefined;

function prepare(): Promise<void> {
  return prepareParser("typescript", async () => {
    const [parsing, semantic] = await Promise.all([
      // deno-lint-ignore cf-imports/no-inline-module-import -- loaded on selection
      import("./parse.ts"),
      // deno-lint-ignore cf-imports/no-inline-module-import -- loaded on selection
      import("./semantics.ts"),
    ]);
    loaded = { parsing, semantic };
  });
}

/** Returns the loaded modules, or undefined while they load, starting their
 * load if none has started. A load that fails reports why to the load
 * listeners. */
function ready(): typeof loaded {
  if (loaded === undefined) prepare().catch(() => {});
  return loaded;
}

export const typeScriptLanguage: Language = {
  id: "typescript",

  commentLinesAreInert: true,

  input: { kind: "text", decoder: utf8Decoder },

  metadata: {
    extensions: [
      ".ts",
      ".tsx",
      ".mts",
      ".cts",
      ".js",
      ".jsx",
      ".mjs",
      ".cjs",
    ],
    filenames: [],
    filenamePatterns: [],
    aliases: ["ts", "javascript", "js"],
    interpreters: ["deno", "node", "nodejs", "bun"],
    signatures: [],
    sharedExtensions: [],
  },

  prepare,

  parseDocument: (text, fileName) =>
    ready()?.parsing.parseDocument(text, fileName) ?? plainTextDocument(text),

  highlightLines: (text, fileName) =>
    ready()?.parsing.highlightDocument(text, fileName) ?? plainTextLines(text),

  highlightFullFileOnDiffEdit: true,

  highlightDiffLineEditLocally: (before, after) =>
    ready()?.parsing.highlightLineEditLocally(before, after) ?? null,

  createHighlighter: (text, fileName) =>
    ready()?.parsing.createHighlighter(text, fileName) ??
      createPlainTextHighlighter(text),

  hunkStructure: (ctx) => remapStructure(ctx),

  createSemantics: (text, options) =>
    ready()?.semantic.createSemantics(text, options),

  createDiffSemantics: (diffText, maps, options) =>
    ready()?.semantic.createDiffSemantics(diffText, maps, options),
};
