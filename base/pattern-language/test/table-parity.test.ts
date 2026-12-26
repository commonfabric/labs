import { describe, it } from "@commonfabric/test-support/test";

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

// deno-lint-ignore no-external-import -- Use the workspace tsc pin in this native-only test.
import type TS from "npm:typescript@6.0.3";

const root = new URL("../../../", import.meta.url);
const path = (name: string) => fromFileUrl(new URL(name, root));

function declarations(ts: typeof TS) {
  const entry = path("base/pattern-language/src/mod.ts");
  const program = ts.createProgram([entry], {
    strict: true,
    noEmit: true,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    paths: {
      "@commonfabric/api/cfc-authoring": [path("base/api/cfc-authoring.ts")],
    },
  });
  const checker = program.getTypeChecker();
  const file = program.getSourceFile(entry)!;
  const symbols = checker.getExportsOfModule(
    checker.getSymbolAtLocation(file)!,
  );
  const exports: Record<
    string,
    { kind: string; arities: number[]; type_only: boolean }
  > = {};
  const members: Record<
    string,
    Record<string, { signature: string; writes: boolean }>
  > = {};
  const compact = (node: TS.Node) => node.getText().replace(/\s+/g, " ");
  for (const item of symbols) {
    const symbol = item.flags & ts.SymbolFlags.Alias
      ? checker.getAliasedSymbol(item)
      : item;
    const decls = symbol.getDeclarations()!;
    const declaration = decls[0];
    const kind = ts.isFunctionDeclaration(declaration)
      ? "function"
      : ts.isInterfaceDeclaration(declaration)
      ? "interface"
      : ts.isTypeAliasDeclaration(declaration)
      ? "type"
      : ts.isModuleDeclaration(declaration)
      ? "namespace"
      : "const";
    const arities = decls.filter((d) =>
      !ts.isFunctionDeclaration(d) || decls.length === 1 || !d.body
    )
      .map((d) =>
        ts.isFunctionDeclaration(d) || ts.isInterfaceDeclaration(d) ||
          ts.isTypeAliasDeclaration(d)
          ? d.typeParameters?.length ?? 0
          : 0
      );
    const valueExport = file.statements.some((st) =>
      ts.isExportDeclaration(st) && !st.isTypeOnly && st.exportClause &&
      ts.isNamedExports(st.exportClause) &&
      st.exportClause.elements.some((spec) =>
        !spec.isTypeOnly && spec.name.text === item.name
      )
    );
    const type_only = !(kind === "const" || kind === "function") ||
      declaration.getSourceFile().fileName.endsWith("/api/cfc.ts") &&
        !valueExport;
    exports[item.name] = { kind, arities, type_only };
    if (
      ts.isTypeAliasDeclaration(declaration) ||
      ts.isInterfaceDeclaration(declaration)
    ) {
      const own: Record<string, { signature: string; writes: boolean }> = {};
      const visit = (n: TS.Node) => {
        if (
          ts.isMethodSignature(n) ||
          ts.isPropertySignature(n) && n.type && ts.isFunctionTypeNode(n.type)
        ) {
          const name = n.name.getText();
          own[name] = {
            signature: compact(n),
            writes: item.name === "Collection" ||
              item.name === "Writable" && name === "set" ||
              item.name === "Text" && name === "applyChanges",
          };
        } else if (
          ts.isTypeLiteralNode(n) || ts.isIntersectionTypeNode(n) ||
          ts.isInterfaceDeclaration(n)
        ) ts.forEachChild(n, visit);
      };
      visit(
        ts.isTypeAliasDeclaration(declaration) ? declaration.type : declaration,
      );
      if (Object.keys(own).length) members[item.name] = own;
    }
  }
  const parse = (name: string) =>
    ts.createSourceFile(
      name,
      Deno.readTextFileSync(path(name)),
      ts.ScriptTarget.Latest,
      true,
    );
  const registry = parse("runtime/ui/src/v2/row-components.ts");
  const tags = new Map<string, string>();
  function register(node: TS.Node) {
    if (ts.isPropertyAssignment(node) && ts.isStringLiteral(node.name)) {
      tags.set(node.name.text, node.initializer.getText());
    }
    ts.forEachChild(node, register);
  }
  register(registry);
  // Controls implemented by host bindings carry their declaration in JSX.
  const hostTags = new Set([
    "cf-cell-link",
    "cf-code-editor",
    "cf-profile-badge",
    "cf-submit-input",
    "cf-person-input",
    "cf-people",
    "cf-copy-button",
    "cf-render",
    "cf-tags",
    "cf-fab",
    "cf-pattern-install",
    "cf-tabs",
    "cf-tab-list",
    "cf-tab",
    "cf-tab-panel",
    "cf-cfc-authorship",
    "cf-cfc-label",
    "cf-custody-answer",
    "cf-empty-state",
    "cf-image-input",
    "cf-link-preview",
    "cf-message-input",
  ]);
  const sinkTags = new Set<string>();
  function readSinks(node: TS.Node) {
    if (
      ts.isVariableDeclaration(node) &&
      node.name.getText() === "componentProperties" &&
      node.initializer && ts.isNewExpression(node.initializer)
    ) {
      const entries = node.initializer.arguments?.[0];
      if (!entries || !ts.isArrayLiteralExpression(entries)) {
        throw new Error("componentProperties");
      }
      for (const entry of entries.elements) {
        if (!ts.isArrayLiteralExpression(entry)) {
          throw new Error(entry.getText());
        }
        const key = entry.elements[0];
        if (!ts.isStringLiteral(key)) throw new Error(entry.getText());
        sinkTags.add(key.text);
      }
    }
    ts.forEachChild(node, readSinks);
  }
  readSinks(parse("runtime/client/src/render/sinks.ts"));
  for (const tag of hostTags) expect(sinkTags.has(tag)).toBe(true);
  const jsx = parse("base/pattern-language/src/dom.d.ts");
  const attrs = new Map<string, Record<string, string>>();
  const names = new Map<string, string>();
  function collect(n: TS.Node) {
    if (ts.isInterfaceDeclaration(n)) {
      const fields: Record<string, string> = {};
      for (const member of n.members) {
        if (!ts.isPropertySignature(member) || !member.type) continue;
        const key = member.name.getText().replaceAll('"', "");
        if (hostTags.has(key) && ts.isTypeReferenceNode(member.type)) {
          const element = member.type.typeArguments?.[1]?.getText();
          if (!element?.endsWith("Element")) throw new Error(key);
          const name = element.slice(0, -"Element".length);
          if (tags.has(key)) expect(tags.get(key)).toEqual(name);
          tags.set(key, name);
          hostTags.delete(key);
        }
        if (tags.has(key) && ts.isTypeReferenceNode(member.type)) {
          const first = member.type.typeArguments?.[0];
          if (first && ts.isTypeReferenceNode(first)) {
            names.set(key, first.typeName.getText());
          }
        }
        fields[key] = (member.questionToken ? "?" : "") + compact(member.type);
      }
      attrs.set(n.name.text, fields);
    }
    ts.forEachChild(n, collect);
  }
  collect(jsx);
  expect([...hostTags]).toEqual([]);
  const rowJsx = parse("base/pattern-language/src/jsx-runtime.ts");
  // These controls are declared for compiled views alone, either as a type
  // literal or as one that replaces the host attributes it intersects with.
  const rowDeclared = [
    "cf-principal",
    "cf-principal-input",
    "cf-person-input",
    "cf-people",
    "cf-space-act",
    "cf-url-param",
    "cf-text",
    "cf-heading",
    "cf-separator",
    "cf-chip",
    "cf-list-item",
    "cf-map",
    "cf-keybind",
    "cf-collapsible",
    "cf-resizable-panel-group",
    "cf-resizable-panel",
    "cf-resizable-handle",
  ];
  function rowControls(n: TS.Node) {
    if (
      ts.isPropertySignature(n) && ts.isStringLiteral(n.name) &&
      rowDeclared.includes(n.name.text) && n.type
    ) {
      const literal = ts.isIntersectionTypeNode(n.type)
        ? n.type.types.find(ts.isTypeLiteralNode)
        : ts.isTypeLiteralNode(n.type)
        ? n.type
        : undefined;
      if (!literal) throw new Error(n.name.text);
      const fields: Record<string, string> = {};
      for (const field of literal.members) {
        if (ts.isPropertySignature(field) && field.type) {
          fields[field.name.getText().replaceAll('"', "")] =
            (field.questionToken ? "?" : "") + compact(field.type);
        }
      }
      attrs.set(n.name.text, fields);
      names.set(n.name.text, n.name.text);
    }
    ts.forEachChild(n, rowControls);
  }
  rowControls(rowJsx);
  const components = Object.fromEntries([...tags].map(([tag, element]) => {
    const attributes = attrs.get(names.get(tag)!);
    if (!attributes) throw new Error(tag);
    return [tag, { element, attributes }];
  }));
  return { exports, members, components };
}

// The package's hermetic unit lane has no subprocess permission.
const native =
  (await Deno.permissions.query({ name: "run", command: "cargo" })).state ===
    "granted";
describe("T-LANG-20", () => {
  it("checks the Rust declarations and the exact row host extension", {
    ignore: !native,
  }, async () => {
    // deno-lint-ignore cf-imports/no-inline-module-import -- The native lane alone grants TypeScript environment access.
    const ts = (await import("npm:typescript@6.0.3")).default;
    const command = new Deno.Command("cargo", {
      cwd: path("runtime/core"),
      args: [
        "run",
        "--locked",
        "--offline",
        "--quiet",
        "--bin",
        "commonfabric-compiler",
        "--",
        "--print-table",
      ],
    });
    const { success, stdout, stderr } = await command.output();
    if (!success) throw new Error(new TextDecoder().decode(stderr));

    const printed = JSON.parse(new TextDecoder().decode(stdout));
    const expected = declarations(ts);
    expect(printed.exports).toEqual(expected.exports);
    for (
      const name of [
        "generateText",
        "generateObject",
        "fetchText",
        "fetchJson",
        "fetch",
        "llmDialog",
      ]
    ) {
      expect(printed.exports[name].type_only).toBe(false);
    }
    expect(printed.members).toEqual(expected.members);
    for (
      const [index, name] of ["isFinite", "isInteger", "isNaN", "isSafeInteger"]
        .entries()
    ) {
      expect(printed.standard.NumberConstructor[name]).toEqual({
        signature: "N:boolean",
        writes: false,
        library: 44 + index,
      });
    }
    expect(printed.standard.Array.concat.signature).toBe("c*:array");
    expect(printed.standard.RegExp.test.library).toBe(3);
    // The JSX checker specializes the registry's principal slots for space
    // actions. Pin both sides of that extension.
    const spaceAct = expected.components["cf-space-act"].attributes;
    expect(spaceAct.subject).toBe('?Principal | "everyone"');
    expect(spaceAct.subjects).toBe(
      '?readonly { role: string; subject: Principal | "everyone" }[]',
    );
    const rowComponents = {
      "cf-space-act": {
        element: "CFSpaceAct",
        attributes: {
          ...spaceAct,
          subject: "?Principal",
          subjects: "?readonly { role: string; subject: Principal }[]",
        },
      },
      "cf-avatar": {
        "element": "CFAvatar",
        "attributes": {
          "alt": "?string",
          "name": "?string",
          "size": "?string",
        },
      },
      "cf-badge": {
        "element": "CFBadge",
        "attributes": {
          "color": "?string",
          "removable": "?boolean",
          "size": "?string",
          "variant": "?string",
        },
      },
      "cf-card": {
        "element": "CFCard",
        "attributes": {
          "clickable": "?boolean",
          "data-authorship-card": "?string",
        },
      },
      "cf-cfc-authorship": {
        "element": "CFCFCAuthorship",
        "attributes": {
          "$author": "?CfcBinding",
          "$value": "CfcBinding",
          "data-authorship-surface": "?string",
          "data-badge-placement": '?"start" | "end"',
          "allowLiteralText": "?boolean",
          "author": "?CfcBinding",
          "authorName": "?string",
          "avatar": "?string",
          "badgePlacement": '?"start" | "end"',
          "requiredTextIntegrity": "?AuthorshipClaim",
          "verifyTextIntegrity": "?boolean",
        },
      },
      "cf-cfc-label": {
        "element": "CFCFCLabel",
        "attributes": {
          "$value": "CfcBinding",
          "data-cfc-label-surface": "?string",
          "atom": "?string",
          "kind": "?string",
          "text": "?string",
          "variant": '?"full" | "badge"',
        },
      },
      "cf-cfc-render-boundary": {
        "element": "CFCFCRenderBoundary",
        "attributes": {
          "$value": "?CfcBinding",
          "maxConfidentiality": "PublicCeiling",
        },
      },
      "cf-custody-answer": {
        "element": "CFCustodyAnswer",
        "attributes": {
          "$output": "CfcBinding",
          "$policy": "CfcBinding",
          "$terms": "CfcBinding",
        },
      },
      "cf-file": {
        "element": "CFFile",
        "attributes": {
          "name": "?string",
          "oncf-files": "?event",
          "src": "?BlobRef",
        },
      },
      "cf-image-input": {
        "element": "CFImageInput",
        "attributes": {
          "oncf-change": "?EventHandler<any>",
          "oncf-click": "?EventHandler<any>",
          "buttonText": "?string",
          "disabled": "?boolean",
          "includeData": "?boolean",
          "maxImages": "?number",
          "maxSizeBytes": "?number",
          "multiple": "?boolean",
          "previewSize": '?"sm" | "md" | "lg"',
          "removable": "?boolean",
          "showPreview": "?boolean",
          "size": '?"default" | "sm" | "lg" | "icon"',
          "variant":
            '?"default" | "primary" | "secondary" | "outline" | "ghost" | "link" | "destructive"',
        },
      },
      "cf-code-editor": {
        "element": "CFCodeEditor",
        "attributes": {
          "disabled": "?boolean",
          "language": "?string",
          "lineNumbers": "?boolean",
          "oncf-change": "?any",
          "oncf-input": "?any",
          "oncf-selection-change":
            "?EventHandler<{ from: number; to: number; version: number; hasUnconfirmedBefore: boolean }>",
          "placeholder": "?string",
          "readonly": "?boolean",
          "value": "?string",
          "wordWrap": "?boolean",
        },
      },
      "cf-person-input": {
        "element": "CFPersonInput",
        "attributes": {
          ...expected.components["cf-person-input"].attributes,
          "excludeAddresses": "?PersonAddresses",
          "excludePrincipals": "?PersonPrincipals",
        },
      },
      "cf-people": {
        "element": "CFPeople",
        "attributes": {
          ...expected.components["cf-people"].attributes,
          "addresses": "?PersonAddresses",
          "principals": "?PersonPrincipals",
        },
      },
      "cf-profile-badge": {
        "element": "CFProfileBadge",
        "attributes": {
          ...expected.components["cf-profile-badge"].attributes,
          "person": "?PersonReference",
          "profile": "?CellLike<any>",
          "showName": "?boolean",
        },
      },
      "cf-screen": {
        "element": "CFScreen",
        "attributes": { "scrollable": "?boolean" },
      },
      "cf-submit-input": {
        "element": "CFSubmitInput",
        "attributes": {
          "buttonText": "?string",
          "disabled": "?boolean",
          "initialValue": "?string",
          "multiline": "?boolean",
          "oncf-input": "?any",
          "oncf-submit": "?any",
          "placeholder": "?string",
          "rows": "?number",
          "value": "?string",
        },
      },
      "cf-theme": { "element": "CFTheme", "attributes": { "theme": "?theme" } },
    };
    expect(
      Object.fromEntries(
        Object.keys(rowComponents)
          .filter((tag) => tag !== "cf-cfc-render-boundary")
          .map((
            tag,
          ) => [tag, expected.components[tag].element]),
      ),
    ).toEqual({
      "cf-avatar": "CFAvatar",
      "cf-badge": "CFBadge",
      "cf-card": "CFCard",
      "cf-cfc-authorship": "CFCFCAuthorship",
      "cf-cfc-label": "CFCFCLabel",
      "cf-code-editor": "CFCodeEditor",
      "cf-custody-answer": "CFCustodyAnswer",
      "cf-file": "CFFile",
      "cf-image-input": "CFImageInput",
      "cf-people": "CFPeople",
      "cf-person-input": "CFPersonInput",
      "cf-profile-badge": "CFProfileBadge",
      "cf-screen": "CFScreen",
      "cf-space-act": "CFSpaceAct",
      "cf-submit-input": "CFSubmitInput",
      "cf-theme": "CFThemeProvider",
    });
    expect(printed.components).toEqual({
      ...expected.components,
      ...rowComponents,
    });
    expect(printed.writes).toEqual([
      "Collection.insertAfter",
      "Collection.insertBefore",
      "Collection.moveAfter",
      "Collection.moveBefore",
      "Collection.push",
      "Collection.remove",
      "Row.assign",
      "Text.applyChanges",
      "Writable.set",
    ]);
  });
});

/** Drawn by the binding of its value, into an element without a class. */
const boundAlone = ["cf-code-editor"];

/**
 * Names that the verifier admits and that show nothing but their own content.
 * Take a name out once the browser has a component for it, or once the
 * verifier no longer admits it.
 */
const undrawn = [
  "cf-cfc-authorship",
  "cf-cfc-label",
  "cf-cfc-render-boundary",
  "cf-custody-answer",
  "cf-fab",
  "cf-image-input",
  "cf-link-preview",
  "cf-pattern-install",
  "cf-render",
  "cf-tags",
];

/** Registered for the parts that an iframe pattern compiles to. */
const inserted = ["cf-iframe"];

// The unit lane reads only this package.
const readable =
  (await Deno.permissions.query({ name: "read", path: root })).state ===
    "granted";
describe("component names", () => {
  it(
    "are registered in the browser when the verifier admits them, apart from the listed ones",
    {
      ignore: !readable,
    },
    () => {
      /** Returns the names in the part of a source file that `part` matches. */
      const namesIn = (file: string, part: RegExp) => {
        const [text] = part.exec(Deno.readTextFileSync(path(file))) ?? [];
        if (!text) throw new Error("Missing component names in " + file);
        return text.replace(/^\s*\/\/.*/gm, "").match(/cf-[a-z0-9-]+/g)!;
      };
      const admitted = namesIn(
        "runtime/core/verify/src/plan/sections.rs",
        /const COMPONENTS: &str = "[^"]+"/,
      );
      const registered = [
        ...namesIn(
          "runtime/ui/src/v2/row-components.ts",
          /\n {2}register\(\{[^}]+\}/,
        ),
        ...namesIn(
          "runtime/client/src/bindings/controls.ts",
          /const ROW_CONTROLS = \[[^\]]+\]/,
        ),
        ...namesIn(
          "runtime/client/src/bindings/tabs.ts",
          /const tags = \[[^\]]+\]/,
        ),
      ];
      expect(admitted.filter((name) => !registered.includes(name)).sort())
        .toEqual([...boundAlone, ...undrawn].sort());
      expect(registered.filter((name) => !admitted.includes(name)))
        .toEqual(inserted);
    },
  );
});

describe("T-LANG-3", () => {
  it("checks the JavaScript results for emoji and Unicode set operations", () => {
    const emoji = /^\p{RGI_Emoji}$/v;
    expect(["1️⃣", "🇨🇭", "👨‍👩‍👧‍👦", "👍🏾", "😀😀", "🇨", "a"].map(
      (text) => emoji.test(text),
    )).toEqual([true, true, true, true, false, false, false]);
    expect("abcdef".match(/[[a-z]--[aeiou]]/gv)).toEqual(["b", "c", "d", "f"]);
    expect("abcdef".match(/[[a-z]&&[def]]/gv)).toEqual(["d", "e", "f"]);
    expect(/[\q{a|ab}]/v.exec("abc")?.[0]).toBe("ab");
  });

  it("checks JavaScript numeric predicates and signed integer comparisons", () => {
    const values = [1, 1.5, NaN, Infinity, -Infinity, undefined];
    expect(
      values.map((
        n,
      ) => [
        Number.isFinite(n),
        Number.isInteger(n),
        Number.isNaN(n),
        Number.isSafeInteger(n),
      ]),
    ).toEqual([
      [true, true, false, true],
      [true, false, false, false],
      [false, false, true, false],
      [false, false, false, false],
      [false, false, false, false],
      [false, false, false, false],
    ]);
    expect([9n, 10n, 11n].map((count) => [count < 10n, count === 10n])).toEqual(
      [[true, false], [false, true], [false, false]],
    );
  });
});

describe("T-VIEW-25", () => {
  it("retains both occurrences where reply windows overlap", () => {
    const replies = Array.from({ length: 101 }, (_, id) => ({ id }));
    const older = replies.slice(0, 2);
    const latest = replies.slice(-100);
    const rows = older.concat(latest);
    expect(rows).toEqual([...older, ...latest]);
    expect(rows[1]).toBe(rows[2]);
    expect(rows.length).toBe(102);
  });
});
