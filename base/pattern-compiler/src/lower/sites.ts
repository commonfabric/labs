/** Matches executable sites by declaration, operation, and authored allocation. */

import ts from "typescript";

import { sha256 } from "@commonfabric/content-hash";

import { bindingName } from "./declarations/source.ts";
import { deriveSiteId, type PlanLock } from "../plan/lock.ts";
import type { SiteId } from "../plan/schema.ts";
import { refuse } from "./expressions/context.ts";

export class CompileSites {
  readonly #nodes = new Map<string, ts.Node>();
  readonly #ids = new Map<string, SiteId>();
  readonly #lock: PlanLock;
  readonly #root: string;

  constructor(lock: PlanLock, root: string) {
    this.#lock = lock;
    this.#root = root;
  }

  /** Returns the authored sites for the lock reconciliation pass. */
  get nodes(): ReadonlyMap<string, ts.Node> {
    return this.#nodes;
  }

  /** Resolves the site of an operation, excluding trivia and source positions. */
  resolve(node: ts.Node, kind: string): SiteId {
    const source = node.getSourceFile();
    let owner: ts.Node | undefined = node;
    const names: string[] = [];
    while (owner && !ts.isSourceFile(owner)) {
      const name = ts.isFunctionDeclaration(owner)
        ? owner.name?.text
        : ts.isVariableDeclaration(owner) && ts.isIdentifier(owner.name)
        ? owner.name.text
        : ts.isCallExpression(owner)
        ? bindingName(owner)
        : undefined;
      if (name && name !== names.at(-1)) names.push(name);
      owner = owner.parent;
    }
    const file = source.fileName.startsWith(this.#root)
      ? source.fileName.slice(this.#root.length)
      : source.fileName;
    const tokens: string[] = [];
    const read = (part: ts.Node) => {
      const children = part.getChildren(source);
      if (children.length) children.forEach(read);
      else {tokens.push(
          ts.isStringLiteralLike(part)
            ? JSON.stringify(part.text)
            : part.getText(source),
        );}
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
