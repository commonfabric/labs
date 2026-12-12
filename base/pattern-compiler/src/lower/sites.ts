/** Matches executable sites by declaration, operation, and authored allocation. */

import ts from "typescript";

import { sha256 } from "@commonfabric/content-hash";

import { symbolAt, walk } from "../check/symbols.ts";
import { moduleIdentity } from "./declarations/source.ts";
import { deriveSiteId, type PlanLock } from "../plan/lock.ts";
import type { SiteId } from "../plan/schema.ts";
import { refuse } from "./expressions/context.ts";

export class CompileSites {
  readonly #nodes = new Map<string, ts.Node>();
  readonly #ids = new Map<string, SiteId>();
  readonly #lock: PlanLock;
  readonly #entry: ts.SourceFile;

  readonly #checker: ts.TypeChecker;
  readonly #locals = new Map<ts.Node, Map<ts.Symbol, string>>();

  constructor(lock: PlanLock, entry: ts.SourceFile, checker: ts.TypeChecker) {
    this.#checker = checker;
    this.#lock = lock;
    this.#entry = entry;
  }

  /** Returns the authored sites for the lock reconciliation pass. */
  get nodes(): ReadonlyMap<string, ts.Node> {
    return this.#nodes;
  }

  /** Resolves the site of an operation, excluding trivia and source positions. */
  resolve(node: ts.Node, kind: string): SiteId {
    const source = node.getSourceFile();
    let owner = node;
    while (owner.parent && !ts.isSourceFile(owner.parent)) owner = owner.parent;
    // Resolve lexical names by declaration order inside the owning declaration.
    // Property keys and module bindings participate in the public shape.
    let locals = this.#locals.get(owner);
    if (!locals) {
      const bindings = new Map<ts.Symbol, string>();
      walk(owner, (part) => {
        if (
          !ts.isParameter(part) && !ts.isBindingElement(part) &&
          !ts.isVariableDeclaration(part) && !ts.isFunctionDeclaration(part)
        ) return;
        if (
          !part.name || !ts.isIdentifier(part.name) || part === owner ||
          ts.isVariableDeclaration(part) && part.parent.parent === owner
        ) return;
        const symbol = symbolAt(this.#checker, part.name);
        if (symbol) bindings.set(symbol, "@" + bindings.size);
      });
      locals = bindings;
      this.#locals.set(owner, locals);
    }
    const token = (part: ts.Node) => {
      if (ts.isIdentifier(part)) {
        const symbol = symbolAt(this.#checker, part);
        const local = symbol && locals.get(symbol);
        if (local) {
          return ts.isShorthandPropertyAssignment(part.parent)
            ? part.text + ":" + local
            : local;
        }
      }
      return ts.isStringLiteralLike(part)
        ? JSON.stringify(part.text)
        : part.getText(source);
    };
    const names: string[] = [];
    for (
      let parent: ts.Node = node;
      !ts.isSourceFile(parent);
      parent = parent.parent
    ) {
      if (
        (ts.isFunctionDeclaration(parent) ||
          ts.isVariableDeclaration(parent)) &&
        parent.name && ts.isIdentifier(parent.name)
      ) names.push(token(parent.name));
      if (ts.isExportAssignment(parent)) names.push("default");
    }
    const file = moduleIdentity(this.#entry, source);
    const tokens: string[] = [];
    const read = (part: ts.Node) => {
      const children = part.getChildren(source);
      if (children.length) children.forEach(read);
      else tokens.push(token(part));
    };
    if (kind === "row-create" && ts.isCallExpression(node.parent)) {
      read(node.parent.expression);
    }
    if (
      ["scan", "apply", "count", "row-member"].includes(kind) && node.parent &&
      !ts.isSourceFile(node.parent)
    ) {
      read(node.parent);
    } else {
      read(node);
    }
    const fingerprint = sha256(new TextEncoder().encode(JSON.stringify(tokens)))
      .toHex();
    const path = `${file}#${names.reverse().join("/")}/${kind}:${fingerprint}`;
    const prior = this.#nodes.get(path);
    if (
      prior && prior !== node &&
      !["scan", "apply", "count", "row-member"].includes(kind)
    ) {
      refuse(
        node,
        "Two sites have the same allocation shape. Give them distinct named declarations.",
        kind,
      );
    }
    this.#nodes.set(path, node);
    let id = this.#ids.get(path);
    if (!id) {
      // Discovery records paths before the lock allocates their permanent IDs.
      id = Object.hasOwn(this.#lock.derivedSites.active, path)
        ? deriveSiteId(this.#lock, path)
        : sha256(new TextEncoder().encode(path));
      this.#ids.set(path, id);
    }
    return id;
  }
}
