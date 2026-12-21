// Syntax experiment. Only transform the named target properties.
// The wrapper delegates to the provider and adds ordinary queries for native hosts.
import { sha256 } from "@commonfabric/content-hash";
import ts from "typescript";

import {
  sceneTags,
  targets as elements,
} from "@commonfabric/native-ui/jsx-runtime";

const targets: Record<string, readonly [string, readonly string[]]> = elements;
const [src, dst] = Deno.args;
function bundleScene() {
  const base = src.slice(0, src.lastIndexOf("/") + 1);
  const design = JSON.parse(Deno.readTextFileSync(base + "design.json"));
  const files: Record<string, string> = {};
  for (
    const name of [
      ...design.passes.flatMap((
        p: { vertex: string; fragment: string },
      ) => [p.vertex, p.fragment]),
    ]
  ) {
    if (!/^[a-zA-Z0-9_.-]+\.glsl$/.test(name)) {
      throw Error("Invalid asset");
    }
    files[name] = Deno.readTextFileSync(base + name);
  }
  const bundle = JSON.stringify({ design, files });
  const digest = Array.from(sha256(new TextEncoder().encode(bundle)))
    .map((x) => x.toString(16).padStart(2, "0")).join("");
  Deno.writeTextFileSync(dst + ".assets", bundle);
  return digest;
}
// Bind names in the presenter without loading or executing its imports.
// A local variable called UI cannot stand in for a presentation key.
const options = {
  noLib: true,
  noResolve: true,
  types: [],
  jsx: ts.JsxEmit.Preserve,
};
const program = ts.createProgram(
  [src],
  options,
  ts.createCompilerHost(options, true),
);
const file = program.getSourceFile(src)!;
const checker = program.getTypeChecker();

function presentationKey(name: ts.PropertyName): string {
  if (ts.isIdentifier(name) && name.text === "webPanel") return name.text;
  if (
    ts.isComputedPropertyName(name) &&
    ts.isPropertyAccessExpression(name.expression)
  ) {
    const access = name.expression;
    if (ts.isIdentifier(access.expression) && !access.questionDotToken) {
      const binding = checker.getSymbolAtLocation(access.expression)
        ?.declarations?.[0];
      if (
        binding && ts.isImportSpecifier(binding) && !binding.isTypeOnly &&
        (binding.propertyName ?? binding.name).text === "UI"
      ) {
        const clause = binding.parent.parent;
        const module = clause.parent.moduleSpecifier;
        if (
          !clause.isTypeOnly && ts.isStringLiteral(module) &&
          module.text === "@commonfabric/pattern-language"
        ) {
          return `[UI.${access.name.text}]`;
        }
      }
    }
  }
  throw Error("Expected a static member of the imported UI");
}

// Inline a local scene component without running the imported module. The
// component receives the same view and action bindings as its enclosing target.
const components = new Map<string, ts.Expression>();
for (const decl of file.statements) {
  if (
    !ts.isImportDeclaration(decl) || !ts.isStringLiteral(decl.moduleSpecifier)
  ) continue;
  const path = decl.moduleSpecifier.text;
  if (!/^\.\/[A-Za-z]+\.tsx$/.test(path)) continue;
  const names = decl.importClause?.namedBindings;
  if (!names || !ts.isNamedImports(names)) {
    throw Error("Expected named components");
  }
  const module = ts.createSourceFile(
    path,
    Deno.readTextFileSync(src.slice(0, src.lastIndexOf("/") + 1) + path),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TSX,
  );
  for (const item of names.elements) {
    const name = item.name.text;
    const def = module.statements.filter(ts.isVariableStatement)
      .flatMap((s) => [...s.declarationList.declarations]).find((d) =>
        d.name.getText() === name
      )?.initializer;
    if (
      item.propertyName || !def || !ts.isArrowFunction(def) ||
      def.parameters.length !== 1 ||
      def.parameters[0].name.getText() !== "view" || ts.isBlock(def.body)
    ) throw Error("Expected a scene component taking view");
    const body = ts.isParenthesizedExpression(def.body)
      ? def.body.expression
      : def.body;
    if (
      !ts.isJsxElement(body) ||
      body.openingElement.tagName.getText() !== "gpu-surface"
    ) throw Error("Expected a surface");
    components.set(name, body);
  }
}
const digest = components.size ? bundleScene() : undefined;
const mounts: Record<string, string> = {};
let reviewVerb: string | undefined;

// Each template declares the UI it implements independently of the provider.
// These literals are part of the bytes bound to the confirmed delivery.
function reviewButton(tag: ts.JsxSelfClosingElement, kind: string) {
  const fields = new Map<string, ts.Expression>();
  for (const a of tag.attributes.properties) {
    if (!ts.isJsxAttribute(a) || !a.initializer) {
      throw Error("Expected explicit attribute");
    }
    const value = ts.isJsxExpression(a.initializer)
      ? a.initializer.expression
      : a.initializer;
    const key = a.name.getText();
    if (!value || fields.has(key)) {
      throw Error("Missing or duplicate attribute");
    }
    fields.set(key, value);
  }
  function take(key: string) {
    const expr = fields.get(key);
    if (!expr) throw Error("Missing " + key);
    fields.delete(key);
    return expr;
  }
  function literal(key: string) {
    const expr = take(key);
    if (!ts.isStringLiteral(expr)) throw Error("Expected literal " + key);
    return expr.text;
  }
  function bound(key: string) {
    const expr = take(key);
    if (!ts.isNumericLiteral(expr)) throw Error("Expected number");
    return Number(expr.text);
  }
  function member(expr: ts.Expression, type: string) {
    if (
      !ts.isPropertyAccessExpression(expr) ||
      expr.expression.getText() !== "page" ||
      methods.get(expr.name.text)?.getText() !== type
    ) throw Error("Invalid provider binding");
    return expr.name.text;
  }
  function caption(key: string) {
    const expr = take(key);
    const plus = ts.SyntaxKind.PlusToken;
    if (
      !ts.isBinaryExpression(expr) || expr.operatorToken.kind !== plus ||
      !ts.isStringLiteral(expr.right) || !ts.isBinaryExpression(expr.left) ||
      expr.left.operatorToken.kind !== plus ||
      !ts.isStringLiteral(expr.left.left) ||
      !ts.isCallExpression(expr.left.right) ||
      expr.left.right.expression.getText() !== "String" ||
      expr.left.right.arguments.length !== 1 ||
      [expr.left.left.text, expr.right.text].some((s) => s.includes("{level}"))
    ) {
      throw Error("Expected one numeric disclosure");
    }
    return {
      field: member(expr.left.right.arguments[0], "number"),
      text: expr.left.left.text + "{level}" + expr.right.text,
    };
  }
  function identity(key: string) {
    const name = literal(key);
    if (!name.trim() || name.trim() !== name) throw Error("Invalid " + key);
    return name;
  }
  const verb = member(take("onClick"), "Verb<void>");
  const disclosure = caption("disclosure");
  const completed = caption("completed");
  const spec = {
    version: 2,
    surface: identity("data-ui-pattern"),
    action: identity("data-ui-action"),
    integrity: identity("data-ui-event-integrity"),
    slot: active,
    kind,
    verb,
    field: disclosure.field,
    title: literal("title"),
    text: disclosure.text,
    label: literal("text"),
    key: literal("key"),
    disabledBy: member(take("disabled"), "boolean"),
    completed: completed.text,
    minimum: bound("min"),
    maximum: bound("max"),
  };
  if (
    fields.size || disclosure.field !== completed.field ||
    (reviewVerb && reviewVerb !== verb) ||
    spec.minimum > spec.maximum || !spec.label
  ) throw Error("Incompatible reviewed control");
  reviewVerb = verb;
  return JSON.stringify(spec);
}
let active = "";
let root: ts.Node;
function emit(n: ts.Node, tags?: readonly string[]): string {
  const file = n.getSourceFile();
  const input = file.text;
  if (
    tags && ts.isCallExpression(n) && components.has(n.expression.getText())
  ) {
    if (
      !["[UI.swiftUI]", "[UI.gpu]", "webPanel"].includes(active) ||
      tags === sceneTags ||
      n.arguments.length !== 1 || n.arguments[0].getText() !== "view"
    ) throw Error("Invalid scene mount");
    return emit(components.get(n.expression.getText())!, sceneTags);
  }
  if (tags && (ts.isJsxElement(n) || ts.isJsxSelfClosingElement(n))) {
    const tag = ts.isJsxElement(n) ? n.openingElement : n;
    const kind = tag.tagName.getText(file);
    if (
      tag.attributes.properties.some((a) =>
        ts.isJsxAttribute(a) && a.name.getText() === "onClick"
      )
    ) {
      if (
        !tags.includes(kind) || !kind.endsWith("-button") ||
        !ts.isJsxSelfClosingElement(n) || n.parent !== root || mounts[active] ||
        actions.review
      ) throw Error("Expected one direct reviewed button");
      mounts[active] = reviewButton(n, kind);
      return '({kind:"trusted-slot",action:view.bind_review,key:"",children:false,size:3,style:"",text:"",value:0})';
    }
    if (!tags.includes(kind)) throw Error("Unsupported tag " + kind);
    if (kind === "web-view") {
      const key = tag.attributes.properties.find((a) =>
        ts.isJsxAttribute(a) && a.name.getText() === "key"
      );
      if (
        !ts.isJsxSelfClosingElement(n) || !key || !ts.isJsxAttribute(key) ||
        !key.initializer || !ts.isStringLiteral(key.initializer) ||
        key.initializer.text !== "original" ||
        tag.attributes.properties.some((a) =>
          !ts.isJsxAttribute(a) ||
          !["key", "text", "size"].includes(a.name.getText())
        )
      ) {
        throw Error("Expected a leaf referencing the original UI");
      }
    }
    const attrs: Record<string, string> = {
      action: '""',
      key: '""',
      size: "0",
      style: '""',
      text: '""',
      value: "0",
    };
    for (const a of tag.attributes.properties) {
      if (!ts.isJsxAttribute(a) || !a.initializer) {
        throw Error("Expected an explicit prop");
      }
      const name = a.name.getText(file);
      if (!Object.hasOwn(attrs, name)) throw Error("Unknown prop " + name);
      if (active === "[UI.widget]" && name === "action") {
        throw Error("Widget controls must be links");
      }
      const init = a.initializer;
      if (ts.isStringLiteral(init)) {
        if (name === "action") throw Error("Expected a bound action");
        attrs[name] = JSON.stringify(init.text);
      } else if (ts.isJsxExpression(init) && init.expression) {
        const exp = init.expression;
        if (
          kind === "gpu-surface" && name === "style" &&
          exp.getText(file) === 'bundle("design.json")'
        ) {
          attrs[name] = JSON.stringify(digest);
          continue;
        }
        if (name === "action") {
          const binding = exp.getText(file);
          if (binding !== "select" && !Object.hasOwn(actions, binding)) {
            throw Error("Unknown action " + binding);
          }
          attrs[name] = "view.bind_" + binding;
          continue;
        }
        // The row compiler infers an enum for two literal branches but the
        // node carries a string. Widen one branch before the plan type check.
        if (
          ts.isConditionalExpression(exp) && ts.isStringLiteral(exp.whenTrue) &&
          ts.isStringLiteral(exp.whenFalse)
        ) {
          attrs[name] = emit(exp.condition, tags) + " ? " +
            emit(exp.whenTrue, tags) + ' : "" + ' + emit(exp.whenFalse, tags);
        } else {
          attrs[name] = emit(exp, tags);
        }
      } else throw Error("Unsupported prop " + name);
    }
    const children: string[] = [];
    if (ts.isJsxElement(n)) {
      for (const c of n.children) {
        if (ts.isJsxText(c)) {
          if (c.text.trim()) throw Error("Use a text prop");
        } else if (ts.isJsxExpression(c)) {
          if (c.expression) children.push(emit(c.expression, tags));
        } else children.push(emit(c, tags));
      }
    }
    // A record preserves heterogeneous slots. A map result occupies one slot.
    const slots = children.length
      ? "{" + children.map((x, i) =>
        "s" + String(i).padStart(3, "0") + ":" + x
      ).join(",") + "}"
      : "false";
    const props = Object.entries(attrs).map(([k, v]) => k + ":" + v).join(",");
    return "({kind:" + JSON.stringify(kind) + ",children:" + slots + "," +
      props + "})";
  }
  let pos = n.getStart(file);
  let out = "";
  n.forEachChild((child) => {
    out += input.slice(pos, child.getStart(file)) + emit(child, tags);
    pos = child.end;
  });
  return out + input.slice(pos, n.end);
}
// A restricted composition program. No authored code runs in the linker process.
type Schema = string | { array: Schema } | { fields: Record<string, Schema> };
const declarations = new Map(
  file.statements.filter(ts.isInterfaceDeclaration).map(
    (i) => [i.name.text, i],
  ),
);
function schema(t: ts.TypeNode): Schema {
  if (ts.isArrayTypeNode(t)) return { array: schema(t.elementType) };
  if (ts.isTypeLiteralNode(t)) return fields(t.members);
  const name = t.getText(file);
  const decl = declarations.get(name);
  if (decl) return fields(decl.members);
  if (["number", "string", "boolean", "RowRef", "unknown"].includes(name)) {
    return name;
  }
  throw Error("Unsupported shape " + name);
}
function fields(members: ts.NodeArray<ts.TypeElement>): Schema {
  const result: Record<string, Schema> = {};
  for (const m of members) {
    if (!ts.isPropertySignature(m) || !m.type) throw Error("Expected a field");
    result[m.name.getText()] = schema(m.type);
  }
  return { fields: result };
}
const methods = new Map<string, ts.TypeNode>();
const scalars: string[] = [];
for (const m of declarations.get("Provider")!.members) {
  if (!ts.isPropertySignature(m) || !m.type) throw Error("Expected field");
  const key = m.name.getText();
  methods.set(key, m.type);
  if (["number", "string", "boolean"].includes(m.type.getText())) {
    scalars.push(m.getText());
  }
}
function member(e: ts.Expression) {
  if (!ts.isPropertyAccessExpression(e) || e.expression.getText() !== "page") {
    throw Error("Expected page member");
  }
  const key = e.name.text;
  const t = methods.get(key);
  if (!t) throw Error("Undeclared member " + key);
  return { key, t };
}
function expr(e: ts.Expression): unknown {
  if (ts.isIdentifier(e)) return ["var", e.text];
  if (ts.isNumericLiteral(e)) return ["lit", Number(e.text)];
  if (ts.isStringLiteral(e)) return ["lit", e.text];
  if (
    e.kind === ts.SyntaxKind.FalseKeyword ||
    e.kind === ts.SyntaxKind.TrueKeyword
  ) return ["lit", e.kind === ts.SyntaxKind.TrueKeyword];
  if (ts.isArrayLiteralExpression(e)) return ["array", e.elements.map(expr)];
  if (ts.isObjectLiteralExpression(e)) {
    return [
      "object",
      Object.fromEntries(e.properties.map((p) => {
        if (ts.isShorthandPropertyAssignment(p)) {
          return [p.name.text, expr(p.name)];
        }
        if (ts.isPropertyAssignment(p)) {
          if (!ts.isIdentifier(p.name) && !ts.isStringLiteral(p.name)) {
            throw Error("Expected a literal record key");
          }
          return [p.name.text, expr(p.initializer)];
        }
        throw Error("Unsupported record");
      })),
    ];
  }
  if (
    ts.isElementAccessExpression(e) && ts.isNumericLiteral(e.argumentExpression)
  ) return ["get", expr(e.expression), Number(e.argumentExpression.text)];
  if (ts.isPropertyAccessExpression(e)) {
    if (e.expression.getText() === "page") {
      const { key, t } = member(e);
      return ["scalar", key, schema(t)];
    }
    return ["get", expr(e.expression), e.name.text];
  }
  if (
    ts.isBinaryExpression(e) && e.operatorToken.kind === ts.SyntaxKind.PlusToken
  ) return ["add", expr(e.left), expr(e.right)];
  if (ts.isCallExpression(e)) {
    const fn = e.expression;
    if (fn.getText() === "windowOf") {
      const [items, field, selected, size] = e.arguments;
      if (
        e.arguments.length !== 4 || !ts.isIdentifier(items) ||
        !ts.isStringLiteral(field) || !ts.isIdentifier(selected) ||
        !ts.isNumericLiteral(size) || !Number.isInteger(Number(size.text)) ||
        Number(size.text) < 1 || Number(size.text) > 512
      ) throw Error("Invalid selection window");
      return [
        "window",
        expr(items),
        field.text,
        expr(selected),
        Number(size.text),
      ];
    }
    if (fn.getText() === "cursor") return ["cursor", expr(e.arguments[0])];
    if (ts.isPropertyAccessExpression(fn)) {
      if (fn.name.text === "join") {
        return ["join", expr(fn.expression), expr(e.arguments[0])];
      }
      if (fn.name.text === "slice") {
        const { key, t } = member(fn.expression);
        if (
          !ts.isArrayTypeNode(t) || e.arguments[0].getText() !== "0" ||
          !ts.isNumericLiteral(e.arguments[1])
        ) throw Error("Expected bounded collection");
        return [
          "rows",
          key,
          schema(t.elementType),
          Number(e.arguments[1].text),
        ];
      }
      const { key, t } = member(fn);
      if (
        !ts.isFunctionTypeNode(t) || t.parameters.length !== 1 ||
        e.arguments.length !== 1
      ) throw Error("Expected unary query");
      return [
        "query",
        key,
        schema(t.type),
        expr(e.arguments[0]),
        schema(t.parameters[0].type!),
      ];
    }
  }
  throw Error("Unsupported expression " + e.getText());
}
const exported = file.statements.find(ts.isExportAssignment)!;
if (!ts.isCallExpression(exported.expression)) throw Error("Expected pattern");
const main = exported.expression.arguments[0];
if (!ts.isArrowFunction(main) || !ts.isBlock(main.body)) {
  throw Error("Expected pattern body");
}
const actions: Record<string, unknown> = {};
const lets: unknown[] = [];
const presentations: Record<string, string> = {};
const outputs: string[] = [];
for (const stmt of main.body.statements) {
  if (ts.isVariableStatement(stmt)) {
    const [d] = stmt.declarationList.declarations;
    const name = d.name.getText();
    const e = d.initializer!;
    if (ts.isArrowFunction(e)) {
      if (!ts.isCallExpression(e.body)) {
        throw Error("Expected direct verb call");
      }
      const { key, t } = member(e.body.expression);
      if (!ts.isTypeReferenceNode(t) || t.typeName.getText() !== "Verb") {
        throw Error("Expected verb");
      }
      actions[name] = {
        verb: key,
        event: schema(t.typeArguments![0]),
        arg: e.parameters[0].name.getText(),
        input: schema(e.parameters[0].type!),
        payload: expr(e.body.arguments[0]),
      };
    } else lets.push([name, expr(e)]);
  } else if (
    ts.isReturnStatement(stmt) && stmt.expression &&
    ts.isObjectLiteralExpression(stmt.expression)
  ) {
    const [base, ...props] = stmt.expression.properties;
    if (!ts.isSpreadAssignment(base) || base.expression.getText() !== "page") {
      throw Error("Expected ...page first");
    }
    for (const p of props) {
      if (!ts.isPropertyAssignment(p)) throw Error("Expected named overrides");
      const key = presentationKey(p.name);
      if (!Object.hasOwn(targets, key)) {
        throw Error("Only target overrides are supported");
      }
      if (Object.hasOwn(presentations, key)) throw Error("Duplicate target");
      presentations[key] = targets[key][0];
      active = key;
      root = ts.isParenthesizedExpression(p.initializer)
        ? p.initializer.expression
        : p.initializer;
      outputs.push(
        targets[key][0] + ": (view: View) => " +
          emit(p.initializer, targets[key][1]),
      );
    }
  } else throw Error("Unsupported statement");
}
const view = declarations.get("View");
const mounted = Object.keys(mounts).length > 0;
if (mounted && Object.keys(mounts).length !== outputs.length) {
  throw Error("Missing trusted template");
}
const plan = {
  ...(mounted ? { mounts, reviewVerb } : {}),
  version: 1,
  forward: true,
  presentations,
  lets,
  actions,
  view: view ? fields(view.members) : null,
};
const rawTypes = [...declarations.values()].filter((d) =>
  d.name.text !== "Provider" && !d.getText().includes("RowRef")
).map((d) => d.getText()).join("\n");
const bindings = [
  ...Object.keys(actions),
  ...(mounted ? ["review"] : []),
  ...(view ? ["select"] : []),
].map((
  name,
) => "bind_" + name + ":string;")
  .join(" ");
const types = view
  ? rawTypes.replace("interface View {", "interface View {" + bindings)
  : rawTypes + "\ninterface View {" + bindings + "}";
Deno.writeTextFileSync(
  dst,
  "// @jsxImportSource @commonfabric/pattern-language\n" +
    "// @jsxImportSourceTypes @commonfabric/pattern-language\n" +
    'import { type InstanceRef, pattern, type PatternState } from "@commonfabric/pattern-language";\n' +
    types +
    "\ninterface Input {page: InstanceRef<{" + scalars.join(" ") + "}>}\n" +
    "export default pattern((s: PatternState<Input>)=>{ const {page}=s; return { ...page, owner:page, composition:" +
    JSON.stringify(JSON.stringify(plan)) + "," + outputs.join(",") +
    " }; });\n",
);
