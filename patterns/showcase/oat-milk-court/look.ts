/** The colors, measures and short texts that the parts of the page share. */

export const PAGE =
  "--cf-theme-font-family:Iowan Old Style, Palatino, Georgia, serif;--cf-theme-color-primary:#1d3557;--cf-theme-color-primary-foreground:#fffaf0;--cf-theme-color-border:#8ea6b0;--cf-theme-color-text:#1d2b36;box-sizing:border-box;flex:1 1 0;min-height:0;overflow-y:auto;background:#dfe9ec;color:#1d2b36;font-family:Iowan Old Style, Palatino, Palatino Linotype, Georgia, serif;font-size:17px;line-height:1.45";
export const WIDE =
  "box-sizing:border-box;width:100%;max-width:1240px;margin:0 auto;padding:0 18px";
export const SLAB =
  "font-family:Rockwell, Roboto Slab, Zilla Slab, Clarendon, Georgia, serif;font-weight:700";
export const TYPED =
  "font-family:American Typewriter, Courier Prime, Courier New, monospace";
export const H2 =
  "font-family:Rockwell, Roboto Slab, Zilla Slab, Clarendon, Georgia, serif;font-weight:700;margin:0;font-size:22px;line-height:1.2";
export const H3 =
  "font-family:Rockwell, Roboto Slab, Zilla Slab, Clarendon, Georgia, serif;font-weight:700;margin:0;font-size:17px;line-height:1.25";
export const NOTE = "margin:0;color:#4d616e;font-size:15.5px";
export const PAPER =
  "box-sizing:border-box;background:#fffaf0;border-radius:3px;padding:26px 28px 28px;box-shadow:0 1px 0 #d8cdb2, 0 12px 26px rgba(29,53,87,0.16)";
export const SLIP =
  "box-sizing:border-box;background:#fffaf0;border-radius:3px;padding:18px;box-shadow:0 1px 0 #d8cdb2, 0 5px 14px rgba(29,53,87,0.12)";
export const PRESS =
  "min-height:46px;padding:9px 20px;border:0 solid #1d3557;border-radius:4px;background:#1d3557;color:#fffaf0;font-size:17px;font-family:inherit;font-weight:700;cursor:pointer";
export const QUIET =
  "min-height:44px;padding:8px 14px;border:2px solid #1d3557;border-radius:4px;background:#fffaf0;color:#1d3557;font-size:16px;font-family:inherit;font-weight:600;cursor:pointer";
export const CHOSEN =
  "min-height:44px;padding:8px 14px;border:2px solid #1d3557;border-radius:4px;background:#1d3557;color:#fffaf0;font-size:16px;font-family:inherit;font-weight:600;cursor:pointer";
export const SMALL =
  "font-size:14px;letter-spacing:0.06em;text-transform:uppercase;color:#4d616e;font-family:Avenir Next, Segoe UI, system-ui, sans-serif;font-weight:600";
export const RED = "#a52a19";
export const GREEN = "#22593a";

export function plural(count: number, one: string, many: string): string {
  return count === 1 ? `1 ${one}` : `${count} ${many}`;
}

/** What became of a rule in later cases. */
export function standing(followed: number, doubted: number): string {
  if (followed === 0 && doubted === 0) return "Never cited so far";
  const kept = followed === 0
    ? "Never followed"
    : followed === 1
    ? "Followed once"
    : `Followed ${followed} times`;
  if (doubted === 0) return kept;
  return `${kept}, doubted ${doubted === 1 ? "once" : `${doubted} times`}`;
}

/** Where a case stands, in the docket. */
export function progress(
  stage: number,
  allIn: boolean,
  guilty: boolean,
  tally: string,
): string {
  if (stage === 1) return "The lots are sealed";
  if (stage === 2) {
    return allIn ? "All envelopes are in" : "The jury is thinking";
  }
  return `${guilty ? "Guilty" : "Not guilty"}, ${tally}`;
}

/** What the accused says, or why nobody says anything. */
export function pleaText(known: boolean, plea: string): string {
  if (!known) return "Nobody knows who it was. Somebody does.";
  return plea === "" ? "Nothing so far." : plea;
}

/** Who has to do what the case is about, and whether it is done. */
export function stakeNote(
  stage: number,
  settled: number,
  accuser: string,
  loser: string,
  same: boolean,
): string {
  if (stage !== 3) {
    return same
      ? `Either way, ${accuser} does it.`
      : `If the jury acquits, ${accuser} does it.`;
  }
  if (settled === 2) return "Done, and seen.";
  if (settled === 1) {
    return `${loser === "" ? "Somebody" : loser} says it is done.`;
  }
  return `Owed by ${loser === "" ? "whoever it was" : loser}.`;
}
