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
              item.name === "Writable" && name === "set",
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
  const jsx = parse("runtime/html/src/jsx.d.ts");
  const attrs = new Map<string, Record<string, string>>();
  const names = new Map<string, string>();
  function collect(n: TS.Node) {
    if (ts.isInterfaceDeclaration(n)) {
      const fields: Record<string, string> = {};
      for (const member of n.members) {
        if (!ts.isPropertySignature(member) || !member.type) continue;
        const key = member.name.getText().replaceAll('"', "");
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
    expect(printed.members).toEqual(expected.members);
    // The Rust compiler has a fixed component table. Pin the entire difference
    // so a registration change on either side requires an explicit decision.
    const extensions = Object.entries(expected.components).filter(([tag]) =>
      !Object.hasOwn(printed.components, tag)
    );
    expect(
      Object.fromEntries(
        extensions.map(([tag, { element }]) => [tag, element]),
      ),
    ).toEqual({
      "cf-avatar": "CFAvatar",
      "cf-badge": "CFBadge",
      "cf-card": "CFCard",
      "cf-cell-link": "CFCellLink",
      "cf-code-editor": "CFCodeEditor",
      "cf-profile-badge": "CFProfileBadge",
      "cf-screen": "CFScreen",
      "cf-submit-input": "CFSubmitInput",
      "cf-theme": "CFThemeProvider",
    });
    expect({ ...printed.components, ...Object.fromEntries(extensions) })
      .toEqual(expected.components);
    expect(printed.writes).toEqual([
      "Collection.insertAfter",
      "Collection.insertBefore",
      "Collection.moveAfter",
      "Collection.moveBefore",
      "Collection.push",
      "Collection.remove",
      "Row.assign",
      "Writable.set",
    ]);
  });
});
