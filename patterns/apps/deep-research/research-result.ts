/** Formats each part of a research answer independently as it becomes available. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";

type Finding = { title: string; source: string; content: string };

/** The full answer required from the research model. */
export type ResearchResult = {
  summary: string;
  findings: Finding[];
  sources: string[];
  confidence: "high" | "medium" | "low";
};

/** The view can render each field before the entire answer is available. */
type ResearchFields = {
  summary?: string;
  findings?: Finding[];
  sources?: string[];

  /** One of `low`, `medium` and `high`, checked when the result arrives. */
  confidence?: string;
};

/**
 * Omits the heading of any section without content.
 * Throws if the supplied confidence is outside the model's vocabulary.
 */
export function researchSections(result: ResearchFields | undefined) {
  if (result === undefined) {
    return {
      summaryHeading: "",
      summary: "",
      confidence: "",
      findingsHeading: "",
      findings: "",
      sourcesHeading: "",
      sources: "",
    };
  }
  const noFindings: Finding[] = [];
  const noSources: string[] = [];
  const findings = result.findings ?? noFindings;
  const sources = result.sources ?? noSources;
  const summary = result.summary ?? "";
  const confidence = result.confidence ?? "";
  if (
    result.confidence !== undefined && confidence !== "high" &&
    confidence !== "medium" && confidence !== "low"
  ) {
    throw new Error("Invalid research confidence.");
  }
  const summaryHeading: string = summary === "" ? "" : "Summary";
  const findingsHeading: string = findings.length === 0 ? "" : "Findings";
  const sourcesHeading: string = sources.length === 0 ? "" : "Sources";
  return {
    summaryHeading,
    summary,
    confidence: confidence === "" ? "" : `Confidence: ${confidence}`,
    findingsHeading,
    findings: findings.map((f) => `${f.title}\n${f.content}\n(${f.source})`)
      .join("\n\n"),
    sourcesHeading,
    sources: sources.join("\n"),
  };
}

/** Projects a research result into the text displayed in the view. */
export default pattern((
  s: PatternState<{ research: { result?: ResearchFields } }>,
) => ({
  sections: researchSections(s.research.result),
}));
