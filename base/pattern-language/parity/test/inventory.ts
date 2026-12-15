/** Discovers the original pattern suites separately from their parity decisions. */

// deno-lint-ignore no-external-import -- Use the workspace compiler to read test registrations without running them.
import ts from "npm:typescript@6.0.3";

const root = new URL("../../../../patterns-legacy/", import.meta.url);

/** Pattern runner fixtures register once per file. BDD suites register each case. */
export function originals(path: string): string[] {
  const name = path.split("/")[1];
  const names = name === "topics"
    ? ["topic", "topics"]
    : name === "home"
    ? ["home", "profile-before-home"]
    : [name];
  const ids: string[] = [];
  for (const folder of [path, "integration"]) {
    for (const item of Deno.readDirSync(new URL(folder + "/", root))) {
      if (!item.isFile || !item.name.match(/\.test\.tsx?$/)) continue;
      if (
        folder === "integration" &&
        !names.some((n) =>
          item.name.startsWith(n + "-") || item.name === n + ".test.ts"
        )
      ) continue;
      const file = folder + "/" + item.name;
      if (file.endsWith(".tsx")) {
        ids.push(file);
        continue;
      }
      const text = Deno.readTextFileSync(new URL(file, root));
      const tree = ts.createSourceFile(file, text, ts.ScriptTarget.Latest);
      const start = ids.length;
      const titleOf = (node: ts.CallExpression): string => {
        let title = node.arguments[0];
        if (ts.isObjectLiteralExpression(title)) {
          const property = title.properties.find((p) =>
            p.name?.getText(tree) === "name"
          );
          if (!property || !ts.isPropertyAssignment(property)) {
            throw new Error("Unnamed registration in " + file);
          }
          title = property.initializer;
        }
        return ts.isStringLiteralLike(title)
          ? title.text
          : title.getText(tree).replace(/\s+/g, " ");
      };
      const visit = (node: ts.Node, groups: string[] = []): void => {
        if (
          ts.isCallExpression(node) &&
          /^(it|test|Deno\.test)(\.(only|ignore|skip))?$/.test(
            node.expression.getText(tree),
          )
        ) {
          ids.push(
            file + "#" + [...groups.slice(1), titleOf(node)].join(" / "),
          );
        }
        if (
          ts.isCallExpression(node) &&
          node.expression.getText(tree) === "describe"
        ) groups = [...groups, titleOf(node)];
        ts.forEachChild(node, (child) => visit(child, groups));
      };
      visit(tree);
      if (start === ids.length) {
        throw new Error("Missing registrations in " + file);
      }
    }
  }
  return ids.sort();
}
