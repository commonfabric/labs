import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { Lexer, type Token } from "marked";

import vectors from "../../../../../core/oplib/vectors/html.json" with {
  type: "json",
};

/** Every token of a document, at any depth. */
function tokens(markdown: string): Token[] {
  const found: Token[] = [];
  const visit = (value: unknown) => {
    if (Array.isArray(value)) return value.forEach(visit);
    if (typeof value !== "object" || value === null) return;
    if ("type" in value && "raw" in value) found.push(value as Token);
    Object.values(value).forEach(visit);
  };
  visit(Lexer.lex(markdown, { breaks: true, gfm: true }));
  return found;
}

/** The text with its references resolved, to compare an address. */
function decoded(text: string): string {
  return text.replace(/&lt;/g, "<").replace(/&gt;/g, ">")
    .replace(/&(?:amp|#38);/g, "&").toLowerCase();
}

describe("the Markdown of htmlToMarkdown", () => {
  for (const { inputs: [html], output } of vectors.cases) {
    it(
      `has no markup or address of its own for ${
        JSON.stringify(html.slice(0, 60))
      }`,
      () => {
        for (const token of tokens(output)) {
          expect(token.type).not.toBe("html");
          expect(token.type).not.toBe("def");
          if (token.type !== "link" && token.type !== "image") continue;
          const address = token.href.replace(/^(http|mailto):(\/\/)?/, "");
          expect(decoded(html)).toContain(
            decoded(decodeURI(address).replaceAll("\\", "")),
          );
        }
      },
    );
  }
});
