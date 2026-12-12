/** Exercises the compiled board and its authored JSX through the plain oracle. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { createPatternProgram } from "../src/lower/source.ts";
import { compilePatternSource } from "../src/mod.ts";
import { runNativePlan } from "./harness/native.ts";
import { fixtureView, runPlainProbe } from "./harness/plain-module.ts";

const entry = "/survey/topics/ui.tsx";
const files = {
  [entry]: Deno.readTextFileSync(
    new URL("../../pattern-language" + entry, import.meta.url),
  ),
};

describe("Topics UI", () => {
  it("verifies the interactive board and its exported import verbs in Rust", async () => {
    const result = compilePatternSource(files, entry);
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    expect(result.diagnostics.map((d) => d.rule)).toEqual([
      "CLIENT-50",
      "CLIENT-50",
    ]);
    const { plan } = result;
    expect(plan.views.get(0)?.template).toBeDefined();
    const verbs = [...plan.interface.verbs.values()].map((v) => v.name.current);
    for (
      const name of [
        "file",
        "comment",
        "link",
        "mention",
        "selectTopic",
        "changeWindow",
      ]
    ) expect(verbs).toContain(name);
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });

  it("files numbered rows, follows references and renders a live discussion in plain evaluation", () => {
    runPlainProbe(createPatternProgram(files, entry), entry, {
      name: "Topics",
      inputs: () => ({
        args: [],
        eventContext: { issuer: "alice", time: 101 },
      }),
      observe(exports) {
        const topics: Record<string, unknown>[] = [];
        const state = {
          topics,
          comments: [],
          links: [],
          mentions: [],
          lastNumber: 0,
          filedCount: 0,
          shown: 50,
          mode: "activity",
          query: "",
          needle: "",
          selectedNumber: 0,
          authorName: "Ada",
          body: "",
          title: "",
          commentDraft: "",
        };
        const board = exports.Topics as (
          input: typeof state,
        ) => Record<string, (event: object) => void>;
        const app = board(state);
        app.file({
          rows: [{
            title: " One ",
            body: "First ",
            continuation: ["post"],
            author: "Ada",
          }, {
            title: "Two",
            body: "Next",
            continuation: [],
            author: "Sam",
          }],
        });
        expect(state.lastNumber).toBe(2);
        expect(state.filedCount).toBe(2);
        expect(topics.map((t) => t.number)).toEqual([1, 2]);
        expect(topics[0].filed).toEqual({
          by: { name: "Ada", kind: "agent", principal: "alice" },
          at: 101,
        });
        const topic = topics[0];
        app.comment({
          rows: [{
            topic,
            author: "Sam",
            removed: false,
            text: "Hello ",
            continuation: ["there"],
          }, {
            topic,
            author: "Sam",
            removed: true,
            text: "Hidden",
            continuation: [],
          }],
        });
        expect(topic.commentCount).toBe(1);
        app.link({
          rows: [{
            topic,
            author: "Ada",
            url: "https://example.org/",
            caption: "Notes",
            kind: "doc",
            removed: false,
          }],
        });
        app.mention({ rows: [{ source: topics[1], target: topic }] });
        app.selectTopic({ number: 1 });
        app.changeWindow({ more: true });
        expect(state.shown).toBe(100);
        const children = (node: unknown): string => {
          if (Array.isArray(node)) return node.map(children).join("");
          if (node && typeof node === "object" && "props" in node) {
            return children((node.props as { children: unknown }).children);
          }
          return typeof node === "string" || typeof node === "number"
            ? String(node)
            : "";
        };
        const rendered = children(fixtureView(board(state)));
        for (
          const text of [
            "First post",
            "Hello there",
            "https://example.org/",
            "Mentioned By#2 Two",
          ]
        ) expect(rendered).toContain(text);
        expect(rendered).not.toContain("Hidden");
        expect(() => app.link({ rows: [{ topic, url: "file:///invalid" }] }))
          .toThrow("HTTP");
        expect(() => app.file({ rows: [{ title: "  " }] })).toThrow("title");
      },
    });
  });
});
