/** In-memory TypeScript programs for the lowering fixtures. */

import ts from "typescript";

import authoring from "../../../pattern-language/src/authoring.ts" with {
  type: "text",
};
import jsxRuntime from "../../../pattern-language/src/jsx-runtime.ts" with {
  type: "text",
};
import entry from "../../../pattern-language/src/mod.ts" with { type: "text" };
import plainEval from "../../../pattern-language/src/plain-eval.ts" with {
  type: "text",
};
import searchLog from "../../../pattern-language/src/search-log.ts" with {
  type: "text",
};
import search from "../../../pattern-language/src/search.ts" with {
  type: "text",
};
import tokenizer from "../../../pattern-language/src/tokenizer.ts" with {
  type: "text",
};
import unicode from "../../../pattern-language/src/unicode-data.json" with {
  type: "json",
};
import cfc from "../../../static/assets/types/cfc.ts" with { type: "text" };
// @ts-types="../fixtures/source-text.d.ts"
import api from "../../../static/assets/types/commonfabric.d.ts" with {
  type: "text",
};
// @ts-types="../fixtures/source-text.d.ts"
import dom from "../../../static/assets/types/dom.d.ts" with { type: "text" };
// @ts-types="../fixtures/source-text.d.ts"
import es from "../../../static/assets/types/es2023.d.ts" with { type: "text" };

const jsx = `
  declare namespace JSX {
    type Child = import("@commonfabric/api").RenderNode;
    type Binding = (event: never) => void;
    type Content = { children?: Child };
    type TextControl = {
      value?: string;
      placeholder?: string;
      "aria-label"?: string;
      "oncf-input"?: Binding;
      "oncf-submit"?: Binding;
    };
    interface IntrinsicElements extends Record<
      "article" | "aside" | "blockquote" | "div" | "h1" | "h2" | "h3" |
      "li" | "nav" | "ol" | "p" | "section" | "span" | "ul", Content
    > {
      button: Content & {
        type?: "button" | "submit" | "reset";
        "aria-label"?: string;
        "aria-pressed"?: boolean;
        disabled?: boolean;
        title?: string;
        onClick?: Binding;
      };
      form: Content;
      textarea: TextControl;
      img: { alt: string; src: string };
      "cf-input": TextControl;
      "cf-textarea": TextControl;
      "cf-drag-source": Content & { type: string; $cell: object; disabled?: boolean };
      "cf-drop-zone": Content & { accept: string; "oncf-drop"?: Binding };
    }
  }
`;

const library = {
  "/authoring.ts": authoring,
  "/jsx-runtime.ts": jsxRuntime,
  "/mod.ts": entry,
  "/plain-eval.ts": plainEval,
  "/search-log.ts": searchLog,
  "/search.ts": search,
  "/tokenizer.ts": tokenizer,
  "/unicode-data.json": JSON.stringify(unicode),
  "/cfc.ts": cfc,
  "/api.d.ts": api,
  "/lib.d.ts": `${es}\n${dom}`,
  "/jsx.d.ts": jsx,
};

const paths: Record<string, string> = {
  "@commonfabric/pattern-language": "/mod.ts",
  "@commonfabric/pattern-language/jsx-runtime": "/jsx-runtime.ts",
  "@commonfabric/api": "/api.d.ts",
  "@commonfabric/api/cfc-authoring": "/cfc.ts",
  "commonfabric": "/api.d.ts",
};

const defaultOptions: ts.CompilerOptions = {
  strict: true,
  target: ts.ScriptTarget.ESNext,
  module: ts.ModuleKind.ESNext,
  moduleResolution: ts.ModuleResolutionKind.Bundler,
  allowImportingTsExtensions: true,
  resolveJsonModule: true,
  noEmit: true,
  skipLibCheck: true,
  types: [],
  jsx: ts.JsxEmit.ReactJSX,
  jsxImportSource: "@commonfabric/pattern-language",
  paths: Object.fromEntries(
    Object.entries(paths).map(([key, path]) => [key, [path]]),
  ),
};

const libraryFiles = new Map(
  Object.entries(library).map(([name, source]) => [
    name,
    ts.createSourceFile(name, source, ts.ScriptTarget.ESNext, true),
  ]),
);

/** Compiles fixture modules against the pinned authoring and library declarations. */
export function createHarnessProgram(
  source: string,
  file = "/fixture.tsx",
  modules: Readonly<Record<string, string>> = {},
  options: Pick<ts.CompilerOptions, "noUnusedLocals"> = {},
): ts.Program {
  const readFile = (name: string) =>
    name === file ? source : modules[name] ?? libraryFiles.get(name)?.text;
  const host: ts.CompilerHost = {
    fileExists: (name) => readFile(name) !== undefined,
    readFile,
    getSourceFile: (name, options) => {
      if (name !== file && !Object.hasOwn(modules, name)) {
        return libraryFiles.get(name);
      }
      const text = readFile(name);
      return text === undefined
        ? undefined
        : ts.createSourceFile(name, text, options, true);
    },
    getDefaultLibFileName: () => "/lib.d.ts",
    getCurrentDirectory: () => "/",
    getCanonicalFileName: (name) => name,
    getNewLine: () => "\n",
    useCaseSensitiveFileNames: () => true,
    writeFile: () => {},
  };
  return ts.createProgram([file, "/jsx.d.ts"], {
    ...defaultOptions,
    ...options,
  }, host);
}
