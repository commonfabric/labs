/** Reads JSX text and quoted attributes with TypeScript's JSX semantics. */

import ts from "typescript";

/** Returns the string TypeScript emits for the JSX literal. */
export function jsxText(
  node: ts.JsxText | ts.StringLiteral,
): string | undefined {
  const children = ts.isJsxText(node);
  if (
    !node.text.includes("&") &&
    (!children || !/[\r\n\u2028\u2029]/u.test(node.text))
  ) return node.text;

  // The JSX transform owns entity decoding and line folding. Parse its string
  // literal so neither the emitted JavaScript nor any author code is evaluated.
  const source = children
    ? `<span>${node.text}</span>;`
    : `<span title=${node.getText()} />;`;
  const { outputText } = ts.transpileModule(source, {
    fileName: "literal.tsx",
    compilerOptions: {
      target: ts.ScriptTarget.ESNext,
      jsx: ts.JsxEmit.ReactJSX,
    },
  });
  const output = ts.createSourceFile("literal.js", outputText, {
    languageVersion: ts.ScriptTarget.ESNext,
  });
  const statement = output.statements.find(ts.isExpressionStatement);
  const call = statement?.expression;
  const props = call && ts.isCallExpression(call) && call.arguments[1];
  if (!props || !ts.isObjectLiteralExpression(props)) {
    throw new Error("TypeScript did not emit JSX literal properties");
  }
  if (children && props.properties.length === 0) return;
  const prop = props.properties[0];
  if (
    !prop || !ts.isPropertyAssignment(prop) ||
    !ts.isStringLiteral(prop.initializer)
  ) {
    throw new Error("TypeScript did not emit a JSX string literal");
  }
  return prop.initializer.text;
}
