/** The looks of the page: a card with a question, and notes in the margin. */

export const pageStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1.5rem;box-sizing:border-box;width:100%;max-width:50rem;margin:0 auto;padding:1rem 1rem 3rem";

export const mutedStyle =
  "margin:0;color:var(--cf-theme-color-text-muted);font-size:0.9375rem;overflow-wrap:anywhere";

export const rowStyle =
  "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";

export const headingStyle = "margin:0;font-size:1.125rem";

/** A question, as somebody on the other side of the table says it. */
export function questionStyle(large: boolean): string {
  return `margin:0;min-width:0;font-family:Georgia, serif;font-size:${
    large ? "1.625rem" : "1.1875rem"
  };font-weight:600;line-height:1.3;overflow-wrap:anywhere`;
}

/** The card with the next question. */
export const cardStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-top:6px solid var(--cf-theme-color-primary);border-radius:0.5rem;background-color:var(--cf-theme-color-surface);box-shadow:0 4px 16px rgba(0, 0, 0, 0.12)";

/** A round. The answer is on the left, and the note of the model beside it. */
export const roundStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.75rem;padding-bottom:1.25rem;border-bottom:1px solid var(--cf-theme-color-border)";

export const sidesStyle =
  "display:flex;flex-wrap:wrap;align-items:flex-start;gap:0.75rem 1.5rem";

export const answerStyle =
  "flex:3 1 18rem;min-width:0;margin:0;line-height:1.6;white-space:pre-wrap;overflow-wrap:anywhere";

export const noteStyle =
  "display:grid;gap:0.375rem;flex:2 1 14rem;min-width:0;padding-left:0.875rem;border-left:3px solid var(--cf-theme-color-primary)";

export const feedbackStyle =
  "margin:0;font-family:Georgia, serif;font-style:italic;line-height:1.55;overflow-wrap:anywhere";

/** A text that is shown exactly as it is sent. */
export const sentStyle =
  "margin:0.5rem 0;color:var(--cf-theme-color-text-muted);font-size:0.875rem;white-space:pre-wrap;overflow-wrap:anywhere";

/** A `cf-button` does not submit a form around it, so the form has its own. */
export const buttonStyle =
  "padding:0.5rem 1rem;border:0;border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-family:inherit;font-size:0.9375rem;font-weight:600;cursor:pointer";

export const labelStyle = "display:grid;gap:0.5rem";

export const fieldStyle =
  "min-width:0;padding:0.625rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-background);color:inherit;font-family:inherit;font-size:1rem";
