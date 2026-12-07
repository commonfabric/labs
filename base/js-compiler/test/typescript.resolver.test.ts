import { expect } from "@std/expect";
import {
  collectDataFileNames,
  collectDataReads,
  collectImportSpecifiers,
  resolveProgram,
  scanModuleDeclarations,
} from "../typescript/resolver.ts";
import { TARGET } from "../typescript/options.ts";
import { InMemoryProgram } from "../program.ts";
import { describe, it } from "@commonfabric/test-support/test";

describe("typescript/resolver.ts", () => {
  describe("resolveProgram", () => {
    const graph = new InMemoryProgram("/main.tsx", {
      "/main.tsx": "import { add } from '@std/math';export default add(10,2)",
      "@std/math.d.ts":
        "export declare function add(x: number, y: number): number;",
    });
    it("unresolvedModules.type allow-all", async () => {
      const program = await resolveProgram(
        graph,
        {
          unresolvedModules: { type: "allow-all" },
          resolveUnresolvedModuleTypes: true,
          target: TARGET,
        },
      );
      expect(program.files.length).toBe(2);
    });
    it("returns each module once, however many modules import it", async () => {
      const requested: string[] = [];
      const program = await resolveProgram(
        {
          main: () =>
            Promise.resolve({
              name: "/main.ts",
              contents: "import './a.ts'; import './b.ts';",
            }),
          resolveSource: (identifier) => {
            requested.push(identifier);
            return Promise.resolve({
              name: identifier,
              contents: identifier === "/shared.ts"
                ? "import './main.ts';"
                : "import './shared.ts';",
            });
          },
        },
        {
          unresolvedModules: { type: "allow-all" },
          resolveUnresolvedModuleTypes: false,
          target: TARGET,
        },
      );

      expect(program.files.map((file) => file.name)).toEqual([
        "/main.ts",
        "/a.ts",
        "/b.ts",
        "/shared.ts",
      ]);
      expect(requested).toEqual(["/a.ts", "/b.ts", "/shared.ts"]);
    });
    it("unresolvedModules.type allow", async () => {
      const program = await resolveProgram(
        graph,
        {
          unresolvedModules: { type: "allow", identifiers: ["@std/math"] },
          resolveUnresolvedModuleTypes: true,
          target: TARGET,
        },
      );
      expect(program.files.length).toBe(2);
      await expect(resolveProgram(
        graph,
        {
          unresolvedModules: { type: "allow", identifiers: [] },
          resolveUnresolvedModuleTypes: true,
          target: TARGET,
        },
      )).rejects.toThrow();
    });
    it("unresolvedModules.type deny", async () => {
      await expect(resolveProgram(
        graph,
        {
          unresolvedModules: { type: "allow", identifiers: [] },
          resolveUnresolvedModuleTypes: true,
          target: TARGET,
        },
      )).rejects.toThrow();
    });

    it("names the module importing one it refuses to leave unresolved", async () => {
      const nested = new InMemoryProgram("/main.tsx", {
        "/main.tsx": "import { helper } from './util/mod.ts';",
        "/util/mod.ts": "export { helper } from '@not/there';",
      });
      await expect(resolveProgram(
        nested,
        {
          unresolvedModules: { type: "deny" },
          resolveUnresolvedModuleTypes: false,
          target: TARGET,
        },
      )).rejects.toThrow(
        'Could not resolve "@not/there", imported by "/util/mod.ts".',
      );
    });

    describe("unresolvedModules.type allow with accepts", () => {
      const importsLater = new InMemoryProgram("/main.tsx", {
        "/main.tsx": "import { helper } from './util/mod.ts';",
        "/util/mod.ts": "export { helper } from 'later:helper';",
      });
      const accepting = (accepts: (identifier: string) => boolean) => ({
        unresolvedModules: { type: "allow" as const, identifiers: [], accepts },
        resolveUnresolvedModuleTypes: false,
        target: TARGET,
      });

      it("leaves unresolved an identifier the predicate accepts", async () => {
        const program = await resolveProgram(
          importsLater,
          accepting((identifier) => identifier.startsWith("later:")),
        );

        expect(program.files.map((file) => file.name)).toEqual([
          "/main.tsx",
          "/util/mod.ts",
        ]);
      });

      it("refuses an identifier the predicate does not accept", async () => {
        await expect(resolveProgram(importsLater, accepting(() => false)))
          .rejects.toThrow(
            'Could not resolve "later:helper", imported by "/util/mod.ts".',
          );
      });

      it("reports the predicate's refusal, naming the module that imports it", async () => {
        await expect(resolveProgram(
          importsLater,
          accepting(() => {
            throw new Error("it is malformed");
          }),
        )).rejects.toThrow(
          'Cannot import "later:helper", imported by "/util/mod.ts": it is malformed',
        );
      });
    });

    it("names an import that escapes the program root", async () => {
      const escaping = new InMemoryProgram("/main.tsx", {
        "/main.tsx": "import { helper } from '../../cfc/admin/mod.ts';",
      });
      await expect(resolveProgram(
        escaping,
        {
          unresolvedModules: { type: "allow-all" },
          resolveUnresolvedModuleTypes: false,
          target: TARGET,
        },
      )).rejects.toThrow(
        'Import "../../cfc/admin/mod.ts" in "/main.tsx" escapes the program root.',
      );
    });

    it("resolves a parent import that stays inside the root", async () => {
      const inside = new InMemoryProgram("/core/main.tsx", {
        "/core/main.tsx": "import { helper } from '../util/mod.ts';",
        "/util/mod.ts": "export const helper = 1;",
      });
      const program = await resolveProgram(
        inside,
        {
          unresolvedModules: { type: "deny" },
          resolveUnresolvedModuleTypes: false,
          target: TARGET,
        },
      );
      expect(program.files.length).toBe(2);
    });
  });

  describe("collectDataFileNames", () => {
    const names = (contents: string) =>
      collectDataFileNames({ name: "/main.tsx", contents }, TARGET);
    const namesIn = (name: string, contents: string) =>
      collectDataFileNames({ name, contents }, TARGET);

    it("reads the path a dataFile call names", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile("/data/cities.json");\n',
      )).toEqual(["/data/cities.json"]);
    });

    it("reads every path a module names", () => {
      expect(names(
        'import { dataFile, pattern } from "commonfabric";\n' +
          "export default pattern(() => ({\n" +
          '  a: dataFile("/a.json"),\n' +
          '  b: dataFile("/b.txt"),\n' +
          "}));\n",
      )).toEqual(["/a.json", "/b.txt"]);
    });

    it("resolves a sibling path against the reading module", () => {
      expect(namesIn(
        "/scrabble/scrabble.tsx",
        'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile("./words.txt");\n',
      )).toEqual(["/scrabble/words.txt"]);
    });

    it("resolves a path in a directory beneath the reading module", () => {
      expect(namesIn(
        "/examples/reader.tsx",
        'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile("./data/cities.json");\n',
      )).toEqual(["/examples/data/cities.json"]);
    });

    it("resolves a bare path against the reading module too", () => {
      expect(namesIn(
        "/examples/reader.tsx",
        'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile("data/cities.json");\n',
      )).toEqual(["/examples/data/cities.json"]);
    });

    it("resolves a parent path out of the reading module's directory", () => {
      expect(namesIn(
        "/scrabble/scrabble.tsx",
        'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile("../shared/words.txt");\n',
      )).toEqual(["/shared/words.txt"]);
    });

    it("names one file for a sibling path under any root", () => {
      // One source, three roots. The path each root grounds the reader at
      // differs, and the file the read names is the same one every time.
      const source = 'import { dataFile } from "commonfabric";\n' +
        'export default () => dataFile("./words.txt");\n';
      expect(namesIn("/words-game/main.tsx", source))
        .toEqual(["/words-game/words.txt"]);
      expect(namesIn("/patterns/words-game/main.tsx", source))
        .toEqual(["/patterns/words-game/words.txt"]);
      expect(namesIn("/main.tsx", source)).toEqual(["/words.txt"]);
    });

    it("leaves a grounded path as the source wrote it", () => {
      expect(namesIn(
        "/deep/nested/reader.tsx",
        'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile("/data/cities.json");\n',
      )).toEqual(["/data/cities.json"]);
    });

    it("refuses a path that climbs above the program root", () => {
      expect(() =>
        namesIn(
          "/scrabble/scrabble.tsx",
          'import { dataFile } from "commonfabric";\n' +
            'export default () => dataFile("../../outside.txt");\n',
        )
      ).toThrow('Data file "../../outside.txt" read in');
    });

    it("follows the binding through a renaming import", () => {
      expect(names(
        'import { dataFile as read } from "commonfabric";\n' +
          'export default () => read("/data/cities.json");\n',
      )).toEqual(["/data/cities.json"]);
    });

    it("follows the binding through a namespace import", () => {
      expect(names(
        'import * as cf from "commonfabric";\n' +
          'export default () => cf.dataFile("/data/cities.json");\n',
      )).toEqual(["/data/cities.json"]);
    });

    it("reads the path a call to dataFile's `url` member names", () => {
      expect(namesIn(
        "/donuts/main.tsx",
        'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile.url("./glaze.png");\n',
      )).toEqual(["/donuts/glaze.png"]);
    });

    it("follows the binding to the `url` member through a renaming import", () => {
      expect(names(
        'import { dataFile as read } from "commonfabric";\n' +
          'export default () => read.url("/glaze.png");\n',
      )).toEqual(["/glaze.png"]);
    });

    it("follows the binding to the `url` member through a namespace import", () => {
      expect(names(
        'import * as cf from "commonfabric";\n' +
          'export default () => cf.dataFile.url("/glaze.png");\n',
      )).toEqual(["/glaze.png"]);
    });

    it("ignores a `url` member of anything but the runtime's dataFile", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "const other = { url: (path: string) => path };\n" +
          'export default () => [other.url("/glaze.png"), dataFile.text];\n',
      )).toEqual([]);
    });

    it("ignores a dataFile that is not the runtime's", () => {
      expect(names(
        'import { dataFile } from "./local-helpers.ts";\n' +
          'export default () => dataFile("/data/cities.json");\n',
      )).toEqual([]);
    });

    it("ignores a type-only import, which binds no value", () => {
      expect(names(
        'import type { dataFile } from "commonfabric";\n' +
          "export default () => 1;\n",
      )).toEqual([]);
    });

    it("ignores a path the source does not state", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "export default (name: string) => dataFile(name);\n",
      )).toEqual([]);
    });

    it("reads a call nested inside other code", () => {
      expect(names(
        'import { dataFile, pattern } from "commonfabric";\n' +
          "export default pattern(() => {\n" +
          '  const parsed = JSON.parse(dataFile("/data/cities.json"));\n' +
          "  return { count: parsed.length };\n" +
          "});\n",
      )).toEqual(["/data/cities.json"]);
    });

    it("ignores an inline type-only specifier, which binds no value", () => {
      expect(names(
        'import { pattern, type dataFile } from "commonfabric";\n' +
          "export default pattern(() => ({}));\n",
      )).toEqual([]);
    });

    it("ignores an import that binds no names at all", () => {
      expect(names(
        'import "commonfabric";\n' +
          'export default () => dataFile("/data/cities.json");\n',
      )).toEqual([]);
    });

    it("ignores a call through a parameter of the same name", () => {
      // The inner `dataFile` is the parameter, not the import, so the file it
      // names is not one this module reads.
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "function helper(dataFile: (s: string) => string) {\n" +
          '  return dataFile("/shadowed.json");\n' +
          "}\n" +
          'export default () => [helper((s) => s), dataFile("/real.json")];\n',
      )).toEqual(["/real.json"]);
    });

    it("ignores a call through a local of the same name", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "export default () => {\n" +
          "  const dataFile = (s: string) => s;\n" +
          '  return dataFile("/shadowed.json");\n' +
          "};\n",
      )).toEqual([]);
    });

    it("ignores a call through a destructured binding of the same name", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "export default (input: { dataFile: (s: string) => string }) => {\n" +
          "  const { dataFile } = input;\n" +
          '  return dataFile("/shadowed.json");\n' +
          "};\n",
      )).toEqual([]);
    });

    it("ignores a call through a shadowed namespace alias", () => {
      expect(names(
        'import * as cf from "commonfabric";\n' +
          "export default (cf: { dataFile: (s: string) => string }) =>\n" +
          '  cf.dataFile("/shadowed.json");\n',
      )).toEqual([]);
    });

    it("reads a call whose scope shadows some other name", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "export default () => {\n" +
          "  const other = 1;\n" +
          '  return [other, dataFile("/data/cities.json")];\n' +
          "};\n",
      )).toEqual(["/data/cities.json"]);
    });

    it("ignores a call under a catch binding of the same name", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "export default () => {\n" +
          "  try {\n" +
          "    return 1;\n" +
          "  } catch (dataFile) {\n" +
          '    return dataFile("/shadowed.json");\n' +
          "  }\n" +
          "};\n",
      )).toEqual([]);
    });

    it("ignores a call under a loop variable of the same name", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "export default () => {\n" +
          "  for (let dataFile = 0; dataFile < 1; dataFile++) {\n" +
          '    console.log(dataFile("/shadowed.json"));\n' +
          "  }\n" +
          "};\n",
      )).toEqual([]);
    });

    it("ignores a call under a function declared with the same name", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "export default () => {\n" +
          "  function dataFile(s: string) {\n" +
          "    return s;\n" +
          "  }\n" +
          '  return dataFile("/shadowed.json");\n' +
          "};\n",
      )).toEqual([]);
    });

    it("ignores a call under a class declared with the same name", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "export default () => {\n" +
          "  class dataFile {}\n" +
          '  return [dataFile, dataFile("/shadowed.json")];\n' +
          "};\n",
      )).toEqual([]);
    });

    it("ignores a call inside a function expression of the same name", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "export default function dataFile(s: string) {\n" +
          '  return dataFile("/shadowed.json");\n' +
          "}\n",
      )).toEqual([]);
    });

    it("ignores a call through an array-destructured binding", () => {
      expect(names(
        'import { dataFile } from "commonfabric";\n' +
          "export default (input: ((s: string) => string)[]) => {\n" +
          "  const [dataFile] = input;\n" +
          '  return dataFile("/shadowed.json");\n' +
          "};\n",
      )).toEqual([]);
    });

    it("ignores a default import, which does not bind the reader", () => {
      expect(names(
        'import cf from "commonfabric";\n' +
          'export default () => cf.dataFile("/data/cities.json");\n',
      )).toEqual([]);
    });

    it("reads a call whose reader is named through an identifier escape", () => {
      expect(names(
        'import { dataF\\u0069le } from "commonfabric";\n' +
          'export default () => dataF\\u0069le("/data/cities.json");\n',
      )).toEqual(["/data/cities.json"]);
      expect(names(
        'import * as cf from "commonfabric";\n' +
          'export default () => cf.dataF\\u{69}le("/data/cities.json");\n',
      )).toEqual(["/data/cities.json"]);
    });

    it("reads a call whose reader is imported under its string name", () => {
      expect(names(
        'import { "dataFile" as read } from "commonfabric";\n' +
          'export default () => read("/data/cities.json");\n',
      )).toEqual(["/data/cities.json"]);
      expect(names(
        'import { "data\\x46ile" as read } from "commonfabric";\n' +
          'export default () => read("/data/cities.json");\n',
      )).toEqual(["/data/cities.json"]);
    });

    it("finds nothing in a module that never imports it", () => {
      expect(names("export const x = 1;\n")).toEqual([]);
    });
  });

  describe("collectDataReads", () => {
    const directoriesIn = (name: string, contents: string) =>
      collectDataReads({ name, contents }, TARGET).directories;

    it("reads the directory a call to dataFile's `urls` member names", () => {
      expect(directoriesIn(
        "/donuts/main.tsx",
        'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile.urls("./assets");\n',
      )).toEqual(["/donuts/assets"]);
    });

    it("follows the binding through a namespace import", () => {
      expect(directoriesIn(
        "/main.tsx",
        'import * as cf from "commonfabric";\n' +
          'export default () => cf.dataFile.urls("/assets");\n',
      )).toEqual(["/assets"]);
    });

    it("reads no directory from a file read", () => {
      expect(directoriesIn(
        "/main.tsx",
        'import { dataFile } from "commonfabric";\n' +
          'export default () => [dataFile("/a.json"), dataFile.url("/b.png")];\n',
      )).toEqual([]);
    });

    it("leaves a directory read out of the file names", () => {
      expect(collectDataFileNames({
        name: "/main.tsx",
        contents: 'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile.urls("/assets");\n',
      }, TARGET)).toEqual([]);
    });
  });

  describe("scanModuleDeclarations", () => {
    const READER = [
      'import * as cf from "commonfabric";',
      'import { dataFile } from "commonfabric";',
      'import type { Shape } from "./shape.ts";',
      'export { helper } from "./helper.ts";',
      'type Inline = import("./inline.ts").Inline;',
      "export default () => [",
      '  dataFile("./a.json"),',
      '  dataFile("../b.txt"),',
      '  cf.dataFile("c.txt"),',
      "];",
    ].join("\n");

    it("returns the imports `collectImportSpecifiers()` returns", () => {
      const source = { name: "/dir/main.tsx", contents: READER };

      expect(scanModuleDeclarations(source, TARGET).imports).toEqual(
        collectImportSpecifiers(source, TARGET),
      );
      expect(scanModuleDeclarations(source, TARGET).imports).toContain(
        "./inline.ts",
      );
    });

    it("returns each data-file path as the source writes it", () => {
      const source = { name: "/dir/main.tsx", contents: READER };

      expect(scanModuleDeclarations(source, TARGET).dataFiles).toEqual([
        "./a.json",
        "../b.txt",
        "c.txt",
      ]);
      expect(collectDataFileNames(source, TARGET)).toEqual([
        "/dir/a.json",
        "/b.txt",
        "/dir/c.txt",
      ]);
    });

    it("returns a path that climbs above the root without throwing", () => {
      expect(
        scanModuleDeclarations({ name: "/main.tsx", contents: READER }, TARGET)
          .dataFiles,
      ).toContain("../b.txt");
    });

    it("returns the same result under any name with the same base name", () => {
      expect(
        scanModuleDeclarations({ name: "/main.tsx", contents: READER }, TARGET),
      ).toEqual(
        scanModuleDeclarations(
          { name: "/~cf/some-identity/nested/main.tsx", contents: READER },
          TARGET,
        ),
      );
    });
  });
});
