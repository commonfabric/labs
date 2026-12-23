/**
 * Shared data model for styled terminal lines produced by the Markdown
 * renderer and consumed by terminal views.
 */

/**
 * Semantic classification of a contiguous run of text. Drives color selection
 * in {@link ./theme.ts}.
 */
export type TokenClass =
  | "plain"
  | "punctuation"
  | "string"
  | "markdownQuote"
  | "sectionHeader"
  | "callName";

/** A styled run of text on a single logical display line. */
export interface Span {
  /** 0-based column where this span starts on its line. */
  readonly col: number;

  readonly text: string;
  readonly cls: TokenClass;

  /** Bold modifier for rendered document views. */
  readonly bold?: boolean;

  /** Italic modifier for rendered document views. */
  readonly italic?: boolean;

  /** Underline modifier for rendered document views. */
  readonly underline?: boolean;

  /** Strikethrough modifier for rendered document views. */
  readonly strikethrough?: boolean;

  /** Where the text links to, for a rendered Markdown link. */
  readonly href?: string;
}

/** One logical display line and its styled spans. */
export interface Line {
  readonly text: string;
  readonly spans: readonly Span[];

  /** The rendered text omits source content (for example, headings or comments). */
  readonly renderedSourceHidden?: boolean;

  /**
   * Set on a rendered Markdown line that continues the paragraph of the line
   * before it, across a soft line break, so that a view which reflows prose
   * joins the two. The line's text begins with its {@link hang}.
   */
  readonly continues?: true;

  /**
   * What a rendered Markdown line's container puts before each of its
   * lines but the first: the quote bars and list indentation a view that
   * wraps the line starts each further row with.
   */
  readonly hang?: string;

  /**
   * Set on a rendered Markdown line whose columns matter, a line of a code
   * block or a table, which a view cuts or wraps rather than reflows.
   */
  readonly preformatted?: true;

  /**
   * Set on each line of a rendered Markdown table, so that a view can lay
   * the table out at its own width, wrapping each cell in its column.
   */
  readonly table?: TableRow;
}

/** A row of a rendered Markdown table, or the rule under its header. */
export interface TableRow {
  /** Each cell, rendered; none for the rule. */
  readonly cells?: readonly Line[];

  /** How each column's cells align. */
  readonly align: readonly ("left" | "center" | "right")[];

  /** Whether the row is the header. */
  readonly header: boolean;
}
