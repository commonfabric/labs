/** Checks the headings and text of the research view together. */

import { test } from "@commonfabric/pattern-language/test";

import Research from "./research-result.ts";

/** An unanswered question has no visible sections. */
export const absent =
  test("leaves all text empty before an answer arrives", (t) => {
    const owner = t.owner("Ada");
    const answer = Research({ research: {} });
    return [owner.sees(answer.sections, {
      summaryHeading: "",
      summary: "",
      confidence: "",
      findingsHeading: "",
      findings: "",
      sourcesHeading: "",
      sources: "",
    })];
  });

/** Findings retain source attribution, order and paragraph breaks. */
export const complete = test("formats a complete answer", (t) => {
  const owner = t.owner("Ada");
  const answer = Research({
    research: {
      result: {
        summary: "Agents now plan over many steps.",
        confidence: "medium",
        findings: [
          {
            title: "Planning",
            content: "Longer horizons.",
            source: "https://a.test",
          },
          {
            title: "Tools",
            content: "More of them.",
            source: "https://b.test",
          },
        ],
        sources: ["https://a.test", "https://b.test"],
      },
    },
  });
  return [owner.sees(answer.sections, {
    summaryHeading: "Summary",
    summary: "Agents now plan over many steps.",
    confidence: "Confidence: medium",
    findingsHeading: "Findings",
    findings:
      "Planning\nLonger horizons.\n(https://a.test)\n\nTools\nMore of them.\n(https://b.test)",
    sourcesHeading: "Sources",
    sources: "https://a.test\nhttps://b.test",
  })];
});

/** Empty lists and missing confidence leave just the summary. */
export const emptyLists = test("hides headings for empty lists", (t) => {
  const owner = t.owner("Ada");
  const answer = Research({
    research: {
      result: { summary: "Nothing found.", findings: [], sources: [] },
    },
  });
  return [owner.sees(answer.sections, {
    summaryHeading: "Summary",
    summary: "Nothing found.",
    confidence: "",
    findingsHeading: "",
    findings: "",
    sourcesHeading: "",
    sources: "",
  })];
});

/** Findings, sources and confidence can arrive independently. */
export const partial = test("shows only populated sections", (t) => {
  const owner = t.owner("Ada");
  const findings = Research({
    research: {
      result: {
        summary: "",
        confidence: "high",
        findings: [{
          title: "Planning",
          content: "Longer horizons.",
          source: "https://a.test",
        }],
      },
    },
  });
  const sources = Research({
    research: { result: { confidence: "low", sources: ["https://b.test"] } },
  });
  return [
    owner.sees(findings.sections, {
      summaryHeading: "",
      summary: "",
      confidence: "Confidence: high",
      findingsHeading: "Findings",
      findings: "Planning\nLonger horizons.\n(https://a.test)",
      sourcesHeading: "",
      sources: "",
    }),
    owner.sees(sources.sections, {
      summaryHeading: "",
      summary: "",
      confidence: "Confidence: low",
      findingsHeading: "",
      findings: "",
      sourcesHeading: "Sources",
      sources: "https://b.test",
    }),
  ];
});
