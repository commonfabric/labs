import { assert, assertEquals } from "@std/assert";
import { Lexer } from "marked";
import {
  _internal as markdownInternals,
  renderMarkdownLines,
} from "../lib/tui/markdown.ts";
import { sgr } from "../lib/tui/ansi.ts";
import { styleFor } from "../lib/tui/theme.ts";
import { columns } from "../lib/tui/width.ts";
import { test } from "@commonfabric/test-support/test";

const MARKDOWN = [
  "# **Title** &amp;",
  "",
  "> A *quote* with [link](https://example.com) and `code`.",
  "- [x] Done",
  "1) First",
  "",
  "| Name | Value |",
  "| :--- | ---: |",
  "| one | **two** |",
  "",
  "```ts",
  "const x = 1;",
  "```",
].join("\n");

test("markdown rendered view formats blocks and inline content", () => {
  const lines = renderMarkdownLines(MARKDOWN);
  assertEquals(lines.length, MARKDOWN.split("\n").length);
  assertEquals(lines.map((line) => line.text), [
    "Title &",
    "",
    "│ A quote with link and code.",
    "☑ Done",
    "1. First",
    "",
    "│ Name │ Value │",
    "├──────┼───────┤",
    "│ one  │   two │",
    "",
    "",
    "const x = 1;",
    "",
  ]);
  for (const line of lines) {
    assertEquals(
      line.spans.map((span) => span.text).join(""),
      line.text,
      `spans reconstruct ${JSON.stringify(line.text)}`,
    );
  }

  assert(lines[0].spans.some((span) => span.bold), "strong text is bold");
  assert(lines[2].spans.some((span) => span.italic), "emphasis is italic");
  assert(
    lines[2].spans.some((span) => span.underline),
    "link text is underlined",
  );
  assert(
    lines[0].spans.some((span) =>
      sgr({ ...styleFor(span.cls), bold: span.bold }).includes("\x1b[1;")
    ),
    "bold spans reach ANSI output",
  );
  assert(
    lines[2].spans.some((span) =>
      sgr({ ...styleFor(span.cls), underline: span.underline }).includes(
        "\x1b[4;",
      )
    ),
    "underlined spans reach ANSI output",
  );
  assert(
    lines[2].spans.some((span) => span.cls === "string"),
    "inline code has code color",
  );
  assert(
    lines[6].spans.some((span) => span.bold),
    "table headings are bold",
  );
  assert(lines[0].renderedSourceHidden, "heading levels remain diff-visible");
});

test("markdown rendered view handles setext, rules, images, and fenced tables", () => {
  const lines = renderMarkdownLines([
    "```",
    "a | b",
    "--- | ---",
    "```",
    "Setext heading &copy;",
    "==============",
    "",
    "---",
    "![diagram](diagram.png) and ~~retired~~",
    "<b>HTML text</b>",
    "",
    "- item",
    "---",
    "# Heading",
    "---",
  ].join("\n"));

  assertEquals(lines.map((line) => line.text), [
    "",
    "a | b",
    "--- | ---",
    "",
    "Setext heading ©",
    "",
    "",
    "────────────────────────────────",
    "▧ diagram and retired",
    "HTML text",
    "",
    "• item",
    "────────────────────────────────",
    "Heading",
    "────────────────────────────────",
  ]);
  assert(
    lines[8].spans.some((span) => span.strikethrough),
    "deleted text is struck through",
  );
  assert(
    lines[8].spans.some((span) =>
      sgr({ ...styleFor(span.cls), strikethrough: span.strikethrough })
        .includes("\x1b[9;")
    ),
    "rich modifiers reach ANSI output",
  );

  assertEquals(
    renderMarkdownLines("foo\nbar\n---").map((line) => line.text),
    ["foo", "bar", ""],
  );
  assertEquals(
    renderMarkdownLines("![**bold**](x)").map((line) => line.text),
    ["▧ bold"],
  );
  assertEquals(
    renderMarkdownLines("![a *b* `c`](x)").map((line) => line.text),
    ["▧ a b c"],
  );
});

test("markdown rendered view covers nested blocks and table alignment", () => {
  const lines = renderMarkdownLines([
    "[target]: https://example.com",
    "> > nested **[quote][target]**",
    "- bullet",
    "2. [ ] pending",
    "    indented code",
    "",
    "| Center | Left | Right |",
    "| :---: | :--- | ---: |",
    "| x\\|y | \\*literal\\* | `p|q` |",
    "",
    "\\*literal\\* and <https://example.com>",
    "  ~~~ text",
    "    fenced code",
    "  ~~~~",
  ].join("\n"));

  assertEquals(lines[0].text, "");
  assertEquals(lines[1].text, "│ │ nested quote");
  assert(lines[1].spans.some((span) => span.underline));
  assertEquals(lines[2].text, "• bullet");
  assertEquals(lines[3].text, "2. ☐ pending");
  assertEquals(lines[4].text, "      indented code");
  assert(lines[6].text.includes("Center"));
  assert(lines[7].text.includes("┼"));
  assert(lines[8].text.includes("x|y"));
  assert(lines[8].text.includes("*literal*"));
  assert(lines[8].text.includes("p|q"));
  assertEquals(lines[10].text, "*literal* and https://example.com");
  assertEquals(lines[11].text, "");
  assertEquals(lines[12].text, "  fenced code");
  assertEquals(lines[13].text, "");
});

test("markdown rendered view follows block containers and literal syntax", () => {
  const lines = renderMarkdownLines([
    "    a | b",
    "    --- | ---",
    "",
    "> ```js",
    "> const x = 1;",
    "> ```",
    "",
    "`&amp;`",
    '<span title="1 > 0">visible</span>',
  ].join("\n"));

  assertEquals(lines.map((line) => line.text), [
    "a | b",
    "--- | ---",
    "",
    "│ ",
    "│ const x = 1;",
    "│ ",
    "",
    "&amp;",
    "visible",
  ]);
  assertEquals(lines[0].spans[0]?.cls, "string");
  assertEquals(lines[1].spans[0]?.cls, "string");
  assertEquals(lines[4].spans[1]?.cls, "string");
});

test("markdown rendered view preserves nested and multiline structure", () => {
  const nested = renderMarkdownLines([
    "- outer",
    "  - inner",
    "    - deep",
  ].join("\n"));
  assertEquals(nested.map((line) => line.text), [
    "• outer",
    "  • inner",
    "    • deep",
  ]);
  assertEquals(
    renderMarkdownLines("-\n  continuation").map((line) => line.text),
    ["• ", "  continuation"],
  );
  assertEquals(
    renderMarkdownLines("1.\n   continuation").map((line) => line.text),
    ["1. ", "   continuation"],
  );

  const code = renderMarkdownLines([
    "- outer",
    "",
    "      code",
  ].join("\n"));
  assertEquals(code.map((line) => line.text), ["• outer", "", "  code"]);
  assertEquals(code[2].spans[1]?.cls, "string");

  const paragraph = renderMarkdownLines([
    "This is *emphasis",
    "continued here*.",
  ].join("\n"));
  assertEquals(paragraph.map((line) => line.text), [
    "This is emphasis",
    "continued here.",
  ]);
  assert(paragraph[0].spans.some((span) => span.italic));
  assert(paragraph[1].spans.some((span) => span.italic));

  const comment = renderMarkdownLines(["<!--", "hidden", "-->"].join("\n"));
  assertEquals(comment.map((line) => line.text), ["", "", ""]);
  assert(comment.every((line) => line.renderedSourceHidden));
});

test("markdown rendered view keeps inline content on its source lines", () => {
  const code = renderMarkdownLines("`first\nsecond`");
  assertEquals(code.map((line) => line.text), ["first", "second"]);
  assert(code.every((line) => line.spans[0]?.cls === "string"));

  const entity = renderMarkdownLines("before&#10;after");
  assertEquals(entity.map((line) => line.text), ["before after"]);

  const html = renderMarkdownLines(
    'before <span\ntitle="x">visible</span> after',
  );
  assertEquals(html.map((line) => line.text), ["before ", "visible after"]);

  const comment = renderMarkdownLines("before <!--\nhidden --> after");
  assertEquals(comment.map((line) => line.text), ["before ", " after"]);

  const link = renderMarkdownLines(
    '[link](https://example.com\n  "title") after',
  );
  assertEquals(link.map((line) => line.text), ["link", " after"]);

  const image = renderMarkdownLines(
    '![alt](diagram.png\n  "title") after',
  );
  assertEquals(image.map((line) => line.text), ["▧ alt", " after"]);

  const heading = renderMarkdownLines("foo  \nbar\n---");
  assertEquals(heading.map((line) => line.text), ["foo", "bar", ""]);

  const imageBreak = renderMarkdownLines("![first  \nsecond](x) after");
  assertEquals(imageBreak.map((line) => line.text), [
    "▧ first",
    "second after",
  ]);

  const loneCarriage = renderMarkdownLines("# hi\rbody");
  assertEquals(loneCarriage.map((line) => line.text), ["hi body"]);

  assertEquals(
    renderMarkdownLines("#\rheading").map((line) => line.text),
    ["heading"],
  );
  assertEquals(
    renderMarkdownLines("-\ritem").map((line) => line.text),
    ["• item"],
  );
  assertEquals(renderMarkdownLines("a\r&#xE000;")[0].text, "a \uE000");

  for (
    const line of [
      ...code,
      ...entity,
      ...html,
      ...comment,
      ...link,
      ...image,
      ...heading,
      ...imageBreak,
      ...loneCarriage,
    ]
  ) {
    assertEquals(
      line.spans.map((span) => span.text).join(""),
      line.text,
      `spans reconstruct ${JSON.stringify(line.text)}`,
    );
  }
});

test("markdown rendered view strips multiline block HTML", () => {
  const source = [
    "<section",
    '  class="note">',
    "**visible**",
    "</section>",
  ].join("\n");
  const lines = renderMarkdownLines(source);

  assertEquals(lines.map((line) => line.text), ["", "", "visible", ""]);
  assert(lines[0].renderedSourceHidden);
  assert(lines[1].renderedSourceHidden);
  assertEquals(lines[2].renderedSourceHidden, undefined);
  assert(lines[2].spans.some((span) => span.bold));
  assert(lines[3].renderedSourceHidden);
  for (const line of lines) {
    assertEquals(
      line.spans.map((span) => span.text).join(""),
      line.text,
      `spans reconstruct ${JSON.stringify(line.text)}`,
    );
  }

  const script = renderMarkdownLines([
    "<script>",
    'if (a < b) alert("safe");',
    "</script>",
  ].join("\n"));
  assertEquals(script.map((line) => line.text), [
    "",
    'if (a < b) alert("safe");',
    "",
  ]);
  assertEquals(script[1].renderedSourceHidden, undefined);

  const rawScript = renderMarkdownLines([
    "<script>",
    'if (a<b && c>d) alert("safe");',
    "const template = `[x](url)`;",
    "</script>",
  ].join("\n"));
  assertEquals(rawScript.map((line) => line.text), [
    "",
    'if (a<b && c>d) alert("safe");',
    "const template = `[x](url)`;",
    "",
  ]);
  assertEquals(rawScript[1].renderedSourceHidden, undefined);
  assertEquals(rawScript[2].renderedSourceHidden, undefined);

  const style = renderMarkdownLines([
    "<style>",
    ".x{width:calc(1<em + 2>rem)}",
    "</style>",
  ].join("\n"));
  assertEquals(style.map((line) => line.text), [
    "",
    ".x{width:calc(1<em + 2>rem)}",
    "",
  ]);

  const closePrefix = renderMarkdownLines([
    "<script>",
    'const x = "</scripture>";',
    "</script>",
  ].join("\n"));
  assertEquals(closePrefix.map((line) => line.text), [
    "",
    'const x = "</scripture>";',
    "",
  ]);

  const expandingCaseFold = renderMarkdownLines([
    "<script>",
    "const İ = 1;",
    "</script>",
  ].join("\n"));
  assertEquals(expandingCaseFold.map((line) => line.text), [
    "",
    "const İ = 1;",
    "",
  ]);

  const declaration = renderMarkdownLines(
    '<!DOCTYPE html PUBLIC "x>y"><span>visible</span>',
  );
  assertEquals(declaration.map((line) => line.text), ["visible"]);
  const declarationSubset = renderMarkdownLines(
    "<!DOCTYPE svg [<!ELEMENT svg ANY>]><p>visible</p>",
  );
  assertEquals(declarationSubset.map((line) => line.text), ["visible"]);
  const multilineDeclarationSubset = renderMarkdownLines([
    "<!DOCTYPE svg [",
    "<!ELEMENT svg ANY>",
    "]>",
    "<p>visible</p>",
  ].join("\n"));
  assertEquals(multilineDeclarationSubset.map((line) => line.text), [
    "",
    "",
    "",
    "visible",
  ]);
  const commentedDeclarationSubset = renderMarkdownLines(
    "<!DOCTYPE svg [<!-- ] --> <!ELEMENT svg ANY>]><p>visible</p>",
  );
  assertEquals(
    commentedDeclarationSubset.map((line) => line.text),
    ["visible"],
  );
  const adjacentDeclarationSubset = renderMarkdownLines([
    "<!DOCTYPE a><!DOCTYPE b [",
    "<!ELEMENT b ANY>",
    "]>",
    "<p>visible</p>",
  ].join("\n"));
  assertEquals(adjacentDeclarationSubset.map((line) => line.text), [
    "",
    "",
    "",
    "visible",
  ]);
  const separatedDeclarationSubset = renderMarkdownLines(
    "<!DOCTYPE a><!-- separator --><?next?>" +
      "<!DOCTYPE b [<!ELEMENT b ANY>]><p>visible</p>",
  );
  assertEquals(
    separatedDeclarationSubset.map((line) => line.text),
    ["visible"],
  );
  const declarationAfterText = renderMarkdownLines(
    "<!DOCTYPE a> text " +
      "<!DOCTYPE b [<!ELEMENT b ANY>]><p>visible</p>",
  );
  assertEquals(declarationAfterText.map((line) => line.text), [
    " text visible",
  ]);
});

test("markdown rendered view composes lines without prebuilt spans", () => {
  const composed = new markdownInternals.RichLine();
  composed.appendLine({
    text: "plain",
    spans: [],
    renderedSourceHidden: true,
  });
  assertEquals(composed.line(), {
    text: "plain",
    spans: [{ col: 0, text: "plain", cls: "plain" }],
    renderedSourceHidden: true,
  });

  const padded = markdownInternals.splitRichLine({
    text: "visible",
    spans: [{ col: 0, text: "visible", cls: "plain" }],
    renderedSourceHidden: true,
  }, 3);
  assertEquals(padded.map((line) => line.text), ["visible", "", ""]);
  assert(padded.every((line) => line.renderedSourceHidden));
});

test("markdown rendered view retains readable source when lexing fails", () => {
  const originalStaticLex = Lexer.lex;
  const originalInstanceLex = Lexer.prototype.lex;
  const throwLex = () => {
    throw new Error("lexer unavailable");
  };
  Lexer.lex = throwLex as typeof Lexer.lex;
  Lexer.prototype.lex = throwLex as typeof Lexer.prototype.lex;
  try {
    assertEquals(
      renderMarkdownLines("plain **source**").map((line) => line.text),
      ["plain source"],
    );
  } finally {
    Lexer.lex = originalStaticLex;
    Lexer.prototype.lex = originalInstanceLex;
  }

  const originalInline = Lexer.lexInline;
  Lexer.lexInline = throwLex as typeof Lexer.lexInline;
  try {
    assertEquals(
      markdownInternals.renderInlineLine("plain **source**").text,
      "plain **source**",
    );
  } finally {
    Lexer.lexInline = originalInline;
  }

  const throwingInlineLexer = {
    inlineTokens: throwLex,
  } as unknown as Lexer;
  assertEquals(
    markdownInternals.renderParagraphBlock(
      { type: "paragraph", raw: "fallback" },
      ["fallback"],
      throwingInlineLexer,
    ).map((line) => line.text),
    ["fallback"],
  );
});

test("markdown rendered view links a link's text, and a bare address, to where it points", () => {
  const [line] = renderMarkdownLines(
    "See [the spec](https://example.com/spec) or https://example.org/x.",
  );
  assertEquals(
    line.spans.flatMap((span) =>
      span.href === undefined ? [] : [[span.text, span.href]]
    ),
    [
      ["the spec", "https://example.com/spec"],
      ["https://example.org/x", "https://example.org/x"],
    ],
  );
  assertEquals(
    line.spans.find((span) => span.text === " or ")?.href,
    undefined,
  );
});

test("markdown rendered view marks a line that continues a paragraph across a soft break, and not across a hard one", () => {
  const lines = renderMarkdownLines(
    ["one", "two  ", "three", "", "four"].join("\n"),
  );
  assertEquals(lines.map((line) => [line.text, line.continues ?? false]), [
    ["one", false],
    ["two", true],
    ["three", false],
    ["", false],
    ["four", false],
  ]);
});

test("markdown rendered view gives a list item's and a quote's lines the indent their further rows hang at", () => {
  const lines = renderMarkdownLines(
    ["- first", "  more", "> - quoted", ">   on"].join("\n"),
  );
  assertEquals(
    lines.map((line) => [line.text, line.hang, line.continues ?? false]),
    [
      ["• first", "  ", false],
      ["  more", "  ", true],
      ["│ • quoted", "│   ", false],
      ["│   on", "│   ", true],
    ],
  );
});

test("markdown rendered view marks the lines of code blocks and tables as preformatted, and prose as not", () => {
  const lines = renderMarkdownLines(
    [
      "prose",
      "",
      "```",
      "code",
      "```",
      "",
      "| a | b |",
      "| --- | --- |",
      "| 1 | 2 |",
    ].join("\n"),
  );
  assertEquals(
    lines.flatMap((line) =>
      line.text === "" ? [] : [[line.text, line.preformatted ?? false]]
    ),
    [
      ["prose", false],
      ["code", true],
      ["│ a │ b │", true],
      ["├───┼───┤", true],
      ["│ 1 │ 2 │", true],
    ],
  );
});

test("markdown rendered view handles incomplete block token data", () => {
  assertEquals(
    markdownInternals.renderBlockToken(
      { type: "space", raw: "\n" },
      [""],
    ).map((line) => line.text),
    [""],
  );
  assertEquals(
    markdownInternals.renderBlockToken(
      { type: "extension", raw: "plain" },
      ["plain"],
    ).map((line) => line.text),
    ["plain"],
  );
  assertEquals(
    markdownInternals.renderCodeBlock(
      { type: "code", raw: "body", text: "first\nsecond" },
      ["first", "second"],
    ),
    [
      {
        text: "first",
        spans: [{ col: 0, text: "first", cls: "string" }],
        renderedSourceHidden: true,
        preformatted: true,
      },
      {
        text: "second",
        spans: [{ col: 0, text: "second", cls: "string" }],
        renderedSourceHidden: true,
        preformatted: true,
      },
    ],
  );
  assertEquals(
    markdownInternals.renderHtmlBlock(["plain"]).map((line) => line.text),
    ["plain"],
  );

  const originalLex = Lexer.lex;
  Lexer.lex = (() => [{
    type: "space",
    raw: "not present",
  }]) as unknown as typeof Lexer.lex;
  try {
    assertEquals(
      markdownInternals.renderMarkdownBlocks("source").map((line) => line.text),
      ["source"],
    );
  } finally {
    Lexer.lex = originalLex;
  }

  assertEquals(markdownInternals.tokenLineRange("\n\n", 0, [0, 1, 2]), null);
});

test("markdown rendered view handles incomplete list token data", () => {
  assertEquals(
    markdownInternals.renderListBlock(
      { type: "list", raw: "- item" },
      ["- item"],
    ).map((line) => line.text),
    ["• item"],
  );
  assertEquals(
    markdownInternals.renderListBlock(
      {
        type: "list",
        raw: "- item",
        items: [{ type: "list_item", raw: "missing", text: "item" }],
      },
      ["- item"],
    ).map((line) => line.text),
    [""],
  );
  assertEquals(
    markdownInternals.renderListBlock(
      {
        type: "list",
        raw: "\n\n",
        items: [{ type: "list_item", raw: "\n\n", text: "" }],
      },
      ["", ""],
    ).map((line) => line.text),
    ["", ""],
  );
  assertEquals(
    markdownInternals.renderListBlock(
      {
        type: "list",
        raw: "plain",
        items: [{ type: "list_item", raw: "plain", text: "plain" }],
      },
      ["plain"],
    ).map((line) => line.text),
    [""],
  );
  assertEquals(
    markdownInternals.renderListBlock(
      {
        type: "list",
        raw: "- first\n  second",
        items: [{
          type: "list_item",
          raw: "- first\n  second",
          text: "first",
        }],
      },
      ["- first", "  second"],
    ).map((line) => line.text),
    ["• first", "  second"],
  );
});

test("markdown rendered view handles uncommon inline token shapes", () => {
  const line = new markdownInternals.RichLine();
  markdownInternals.appendInlineTokens(
    line,
    [
      { type: "br", raw: "  \n" },
      {
        type: "extension",
        raw: "outer",
        tokens: [{ type: "text", raw: "nested", text: "nested" }],
      },
    ],
    { cls: "plain" },
    true,
  );
  assertEquals(line.line().text, "\nnested");

  assertEquals(
    markdownInternals.codeSpanText(
      { type: "codespan", raw: "invalid", text: "fallback" },
      true,
    ),
    "fallback",
  );
  assertEquals(
    markdownInternals.codeSpanText(
      { type: "codespan", raw: "` padded\ncode `", text: "" },
      true,
    ),
    "padded\ncode",
  );

  const child = new markdownInternals.RichLine();
  markdownInternals.appendTokenChildren(
    child,
    { type: "strong", raw: "fallback", text: "fallback" },
    { cls: "plain", bold: true },
  );
  assertEquals(child.line().spans, [{
    col: 0,
    text: "fallback",
    cls: "plain",
    bold: true,
  }]);
});

test("markdown rendered view handles incomplete HTML, fences, and tables", () => {
  assertEquals(
    markdownInternals.stripHtmlTags("plain <![CDATA[visible]]> <span"),
    "plain visible <span",
  );
  assertEquals(
    markdownInternals.stripHtmlTags("before <!-- hidden\nstill hidden"),
    "before \n",
  );
  assertEquals(
    markdownInternals.stripHtmlTags(
      '<?xml version="1.0"?><!DOCTYPE html><span>visible</span>',
    ),
    "visible",
  );
  assertEquals(
    markdownInternals.stripHtmlTags("if (a < b && c > d)"),
    "if (a < b && c > d)",
  );
  assertEquals(
    renderMarkdownLines("<![CDATA[\nvisible <tag>").map((line) => line.text),
    ["<![CDATA[", "visible <tag>"],
  );
  assertEquals(
    renderMarkdownLines("<?target\ndata > still instruction\n?>").map((line) =>
      line.text
    ),
    ["", "", ""],
  );
  assertEquals(
    renderMarkdownLines("<?target\ndata <tag>\n?>").map((line) => line.text),
    ["", "", ""],
  );
  assertEquals(markdownInternals.openingFence("plain"), null);
  assertEquals(markdownInternals.openingFence("```bad`info"), null);

  assertEquals(markdownInternals.tableAlignment("plain"), null);
  assertEquals(markdownInternals.tableAlignment("bad | ---"), null);
  assertEquals(markdownInternals.splitTableCells("plain"), null);
  assertEquals(markdownInternals.splitTableCells("a | ``b|c``"), [
    "a ",
    " ``b|c``",
  ]);
  assertEquals(
    markdownInternals.renderTableBlock([
      "a | b",
      "--- | ---",
      "only one cell",
    ]).map((line) => line.text),
    ["a | b", "--- | ---", "only one cell"],
  );

  const literalBackslashes = renderMarkdownLines([
    "code | value",
    "--- | ---",
    "`a\\\\b` | x",
  ].join("\n"));
  assert(literalBackslashes[2].text.includes("a\\\\b"));
});

test("markdown rendered view handles malformed HTML boundaries", () => {
  assertEquals(
    markdownInternals.htmlDeclarationRanges(
      "<!DOCTYPE",
      0,
      { type: "html", raw: "<!DOCTYPE" },
    ),
    [],
  );
  assertEquals(
    markdownInternals.htmlDeclarationRanges(
      "<!DOCTYPE a><!--",
      0,
      { type: "html", raw: "<!DOCTYPE a>" },
    ),
    [],
  );
  assertEquals(
    markdownInternals.htmlDeclarationRanges(
      "<!DOCTYPE a><?next",
      0,
      { type: "html", raw: "<!DOCTYPE a>" },
    ),
    [],
  );

  assertEquals(
    markdownInternals.skipAdjacentDeclarationWhitespace("    next", 0),
    3,
  );
  assertEquals(
    markdownInternals.skipAdjacentDeclarationWhitespace("\tnext", 0),
    0,
  );
  assertEquals(
    markdownInternals.skipAdjacentDeclarationWhitespace("x \tnext", 1),
    3,
  );

  const lines = renderMarkdownLines("abcdef");
  markdownInternals.applyHtmlDeclarations(
    "abcdef",
    ["abcdef"],
    lines,
    [{ start: 1, end: 4 }, { start: 2, end: 5 }],
  );
  assertEquals(lines, [{
    text: "af",
    spans: [{ col: 0, text: "af", cls: "plain" }],
    renderedSourceHidden: true,
  }]);

  assertEquals(
    markdownInternals.renderBlockquoteBlock(["plain"]).map((line) => line.text),
    ["plain"],
  );
  assertEquals(
    renderMarkdownLines("![](image.png)").map((line) => line.text),
    ["▧ image"],
  );

  assertEquals(
    renderMarkdownLines("<![CDATA[unterminated").map((line) => line.text),
    ["<![CDATA[unterminated"],
  );
  assertEquals(
    markdownInternals.stripHtmlTags("<![CDATA[unterminated"),
    "<![CDATA[unterminated",
  );
  assertEquals(
    renderMarkdownLines('<script title="unterminated').map((line) => line.text),
    ['<script title="unterminated'],
  );
  assertEquals(
    renderMarkdownLines("<script>visible").map((line) => line.text),
    ["visible"],
  );
  assertEquals(
    renderMarkdownLines("<img/>").map((line) => line.text),
    [""],
  );
  assertEquals(
    renderMarkdownLines("<span @>visible").map((line) => line.text),
    ["<span @>visible"],
  );
  assertEquals(
    markdownInternals.stripHtmlTags("<span @>visible"),
    "<span @>visible",
  );
  assertEquals(
    renderMarkdownLines('<span title="unterminated>').map((line) => line.text),
    ['<span title="unterminated>'],
  );
  assertEquals(
    renderMarkdownLines(
      "<span title=value>visible</span>",
    ).map((line) => line.text),
    ["visible"],
  );
  assertEquals(
    renderMarkdownLines("<span disabled>visible</span>").map((line) =>
      line.text
    ),
    ["visible"],
  );
  assertEquals(
    renderMarkdownLines("<span title=>").map((line) => line.text),
    ["<span title=>"],
  );
  assertEquals(
    markdownInternals.stripHtmlTags("<span title=>"),
    "<span title=>",
  );

  assertEquals(
    markdownInternals.declarationMarkupEnd(
      "<!DOCTYPE a [<!-- unfinished",
      2,
    ),
    null,
  );
  assertEquals(
    markdownInternals.declarationMarkupEnd(
      "<!DOCTYPE a [<?next] >",
      2,
    ),
    null,
  );
  const declarationWithInstruction = "<!DOCTYPE a [<?next?>]>";
  assertEquals(
    markdownInternals.declarationMarkupEnd(declarationWithInstruction, 2),
    declarationWithInstruction.length,
  );
});

test("markdown rendered view preserves unusual Unicode token data", () => {
  const loneLowSurrogateLexer = {
    inlineTokens: () => [{
      type: "text",
      raw: "\udc00",
      text: "\udc00",
    }],
  } as unknown as Lexer;
  assertEquals(
    markdownInternals.renderInlineLine(
      "plain",
      "plain",
      loneLowSurrogateLexer,
    ).text,
    "plain",
  );

  const pairedSurrogateInputs: string[] = [];
  const pairedSurrogateLexer = {
    inlineTokens: (source: string) => {
      pairedSurrogateInputs.push(source);
      return [{
        type: "text",
        raw: source,
        text: source,
      }];
    },
  } as unknown as Lexer;
  assertEquals(
    markdownInternals.renderInlineLine(
      "😀",
      "plain",
      pairedSurrogateLexer,
    ).text,
    "😀",
  );
  assertEquals(pairedSurrogateInputs, ["😀"]);

  const masked = markdownInternals.maskAstralCharacters("☀😀");
  assert(masked);
  const placeholder = masked.text.at(-1)!;
  assert(placeholder !== "☀");
  assertEquals(masked.original.get(placeholder), "😀");
  assertEquals(
    markdownInternals.restoreInlineTokens([{
      type: "link",
      raw: placeholder,
      text: placeholder,
      href: `https://${placeholder}`,
      tokens: [{
        type: "text",
        raw: placeholder,
        text: placeholder,
      }],
    }], masked.original),
    [{
      type: "link",
      raw: "😀",
      text: "😀",
      href: "https://😀",
      tokens: [{
        type: "text",
        raw: "😀",
        text: "😀",
      }],
    }],
  );

  const tooManyAstralCharacters = Array.from(
    { length: 705 },
    (_, index) => String.fromCodePoint(0x10000 + index),
  ).join("");
  const fallbackSource = `${tooManyAstralCharacters}_a_😀\\😀`;
  assertEquals(
    renderMarkdownLines(fallbackSource).map((line) => line.text),
    [fallbackSource],
  );

  assertEquals(
    markdownInternals.codeSpanText(
      { type: "codespan", raw: "`unfinished\nspan", text: "fallback" },
      true,
    ),
    "fallback",
  );
});

test("markdown rendered view makes decoded controls inert", () => {
  const line = renderMarkdownLines(
    "safe&#27;[31mred&#7;&#127;\u0085",
  )[0];
  assertEquals(line.text, "safe␛[31mred␇␡␦");
  assert(!line.text.includes("\x1b"));
  assert(!line.text.includes("\x07"));

  const malformedQuote = renderMarkdownLines("\r>");
  assertEquals(malformedQuote.map((row) => row.text), [" │ "]);
  assertEquals(
    malformedQuote[0].spans.map((span) => span.text).join(""),
    malformedQuote[0].text,
  );

  const astral = renderMarkdownLines("_a_😀\\😀")[0];
  assertEquals(astral.text, "a😀\\😀");
  assertEquals(
    astral.spans.map((span) => span.text).join(""),
    astral.text,
  );
});

test("markdown rendered view lines a table's rules up by the columns a terminal draws", () => {
  const lines = renderMarkdownLines(
    "| a | b |\n|---|---|\n| 👍🏽 | x |\n| 日本 | y |\n| ❤️ | z |",
  );
  const rules = lines.map((line) => {
    const text = line.text;
    return [...text.matchAll(/[│┼┤├]/g)].map((match) =>
      columns(text.slice(0, match.index))
    );
  });
  for (const at of rules) assertEquals(at, rules[0]);
});

test("markdown rendered view gives each line of a table its row's cells and alignment", () => {
  const lines = renderMarkdownLines("| a | b |\n|---|---:|\n| x | y z |");

  assertEquals(lines.map((line) => line.table?.header), [true, false, false]);
  assertEquals(lines[1].table?.cells, undefined);
  assertEquals(lines[2].table?.align, ["left", "right"]);
  assertEquals(lines[2].table?.cells?.map((cell) => cell.text), ["x", "y z"]);
});
