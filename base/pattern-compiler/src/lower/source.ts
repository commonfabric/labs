/** Builds strict TypeScript programs against the pinned authoring surface. */

import ts from "typescript";

import { normalize } from "@std/path/posix";

const authoringDirectory = new URL(
  "../../../pattern-language/src/",
  import.meta.url,
);
const typeDirectory = new URL("../../../static/assets/types/", import.meta.url);
const libraryRoot = "/.compiled-row";

const authoringFiles = [
  "authoring.ts",
  "jsx-runtime.ts",
  "mod.ts",
  "plain-eval.ts",
  "search-log.ts",
  "search.ts",
  "tokenizer.ts",
  "unicode-data.json",
];
const declarationFiles = [
  "cfc.ts",
  "commonfabric.d.ts",
  "dom.d.ts",
  "es2023.d.ts",
  "jsx.d.ts",
];

/** Resolves virtual modules using the same strict authoring libraries as the CLI. */
export function createPatternProgram(
  files: Readonly<Record<string, string>>,
  entry: string,
): ts.Program {
  const absolute = (file: string) =>
    normalize(file.startsWith("/") ? file : "/" + file);
  const source = new Map(
    Object.entries(files).map(([name, value]) => [absolute(name), value]),
  );
  for (
    const [directory, names] of [
      [authoringDirectory, authoringFiles],
      [typeDirectory, declarationFiles],
    ] as const
  ) {
    for (const name of names) {
      source.set(
        `${libraryRoot}/${name}`,
        Deno.readTextFileSync(new URL(name, directory)),
      );
    }
  }
  const name = absolute(entry);
  if (!source.has(name)) throw new TypeError(`Missing pattern entry ${entry}.`);
  const options: ts.CompilerOptions = {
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
    paths: {
      "@commonfabric/pattern-language": [`${libraryRoot}/mod.ts`],
      "@commonfabric/pattern-language/jsx-runtime": [
        `${libraryRoot}/jsx-runtime.ts`,
      ],
      "@commonfabric/api": [`${libraryRoot}/commonfabric.d.ts`],
      "@commonfabric/api/cfc-authoring": [`${libraryRoot}/cfc.ts`],
      commonfabric: [`${libraryRoot}/commonfabric.d.ts`],
    },
  };
  return ts.createProgram(
    [
      name,
      ...["es2023.d.ts", "dom.d.ts", "jsx.d.ts"].map((file) =>
        `${libraryRoot}/${file}`
      ),
    ],
    options,
    {
      fileExists: (file) => source.has(file),
      readFile: (file) => source.get(file),
      getSourceFile(file, version) {
        const text = source.get(file);
        return text === undefined
          ? undefined
          : ts.createSourceFile(file, text, version, true);
      },
      getDefaultLibFileName: () => `${libraryRoot}/es2023.d.ts`,
      getCurrentDirectory: () => "/",
      getCanonicalFileName: (file) => file,
      getNewLine: () => "\n",
      useCaseSensitiveFileNames: () => true,
      writeFile: () => {},
    },
  );
}
