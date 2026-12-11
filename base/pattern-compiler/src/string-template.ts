/** Resolves source operands shared by plan and display string expressions. */
import ts from "typescript";

export function isStringOperand(type: ts.Type): boolean {
  const kinds = ts.TypeFlags.StringLike | ts.TypeFlags.NumberLike |
    ts.TypeFlags.BooleanLike | ts.TypeFlags.Null;
  return (type.isUnion() ? type.types : [type]).every((part) =>
    (part.flags & kinds) !== 0
  );
}

export function templateParts<T>(
  template: ts.TemplateExpression,
  checker: ts.TypeChecker,
  lower: (expression: ts.Expression) => T,
  refuse: (node: ts.Node, message: string) => never,
): [string, ...(T | string)[]] {
  const text = (part: ts.TemplateLiteralLikeNode) => {
    if (!part.text.isWellFormed()) {
      refuse(part, "Use a well-formed Unicode literal");
    }
    return part.text;
  };
  const parts: [string, ...(T | string)[]] = [text(template.head)];
  for (const span of template.templateSpans) {
    if (!isStringOperand(checker.getTypeAtLocation(span.expression))) {
      return refuse(
        span.expression,
        "Interpolate a string, number, Boolean, or null",
      );
    }
    parts.push(lower(span.expression));
    if (span.literal.text) parts.push(text(span.literal));
  }
  return parts;
}
