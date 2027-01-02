/** One row of a CSV text. */
export interface CsvRow {
  /** The line on which the row starts, counted from 1. */
  line: number;
  fields: string[];
  /** Whether the text ends inside quotation marks that this row opened. */
  unclosed: boolean;
}

/**
 * Makes fields from a row that was split at its quotation marks. Parts with an
 * odd index were inside quotation marks, where a separator is ordinary text.
 */
function readFields(parts: string[], separator: string): string[] {
  const fields: string[] = [];
  let field = "";
  for (const [i, part] of parts.entries()) {
    if (i % 2 === 1) {
      field += part;
    } else if (part === "" && i > 0 && i < parts.length - 1) {
      // Two quotation marks inside a field stand for one.
      field += '"';
    } else {
      const [end = "", ...others] = part.split(separator);
      field += end;
      for (const other of others) {
        fields.push(field.trim());
        field = other;
      }
    }
  }
  fields.push(field.trim());
  return fields;
}

/** Takes a CSV text apart, and leaves out empty lines. */
export function readCsv(text: string): CsvRow[] {
  const lines = text.split("\n");
  // Semicolons separate fields in countries that write 12,50 for an amount. The
  // name of a column can have one too, in quotation marks, so leave those out.
  const header = (lines[0] ?? "").replaceAll(/"[^"]*"?/g, "");
  const separator = header.includes(";") ? ";" : ",";
  const rows: CsvRow[] = [];
  let row = "";
  let start = 1;
  for (const [i, line] of lines.entries()) {
    row += line;
    // With an odd number of quotation marks, a field goes on in the next line.
    const parts = row.split('"');
    const unclosed = parts.length % 2 === 0;
    if (unclosed && i < lines.length - 1) {
      row += "\n";
      continue;
    }
    if (row.trim() !== "") {
      rows.push({
        line: start,
        fields: readFields(parts, separator),
        unclosed,
      });
    }
    row = "";
    start = i + 2;
  }
  return rows;
}
