/** Source spans and diagnostics for the compiled-row language. */

import ts from "typescript";

/** A position in the original source, in one-based lines and UTF-16 columns. */
export interface CheckPosition {
  readonly line: number;
  readonly column: number;
  readonly offset: number;
}

/** A compiler error with an end-exclusive source span and an authored rewrite. */
export interface CheckDiagnostic {
  readonly rule: string;
  readonly message: string;
  readonly rewrite: string;
  readonly file: string;
  readonly start: CheckPosition;
  readonly end: CheckPosition;
}

export type Report = (
  node: ts.Node,
  rule: string,
  message: string,
  rewrite: string,
) => void;

export function diagnostic(
  file: ts.SourceFile,
  start: number,
  end: number,
  rule: string,
  message: string,
  rewrite: string,
): CheckDiagnostic {
  const position = (offset: number): CheckPosition => {
    const { line, character } = file.getLineAndCharacterOfPosition(offset);
    return { line: line + 1, column: character + 1, offset };
  };
  return {
    rule,
    message,
    rewrite,
    file: file.fileName,
    start: position(start),
    end: position(end),
  };
}
