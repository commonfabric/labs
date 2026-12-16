import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { createPatternProgram } from "../src/plain-eval/program.ts";
import { fixtureView, runPlainProbe } from "./harness/plain-module.ts";

const entry = "/survey/lunch-poll/main.tsx";
const files = {
  [entry]: Deno.readTextFileSync(
    new URL("../../pattern-language" + entry, import.meta.url),
  ),
};

/** Supplies the ordered mutations the poll uses for options and visits. */
function collection<T>() {
  const rows: T[] = [];
  const remove = (item: T) => {
    const index = rows.indexOf(item);
    if (index < 0) throw new Error("Missing row");
    rows.splice(index, 1);
  };
  return Object.assign(rows, {
    remove,
    moveAfter(item: T, anchor: T) {
      remove(item);
      rows.splice(rows.indexOf(anchor) + 1, 0, item);
    },
  });
}

describe("lunch-poll", () => {
  it("updates the draft, removal target and reset control in the plain view", () => {
    const detail = { detail: { value: "Soup" } };
    runPlainProbe(createPatternProgram(files, entry), entry, {
      name: "LunchPoll",
      inputs: () => ({ args: [], eventContext: { issuer: "alice" } }),
      observe(exports) {
        type Item = { title: string };
        const state = {
          question: "Where should we eat?",
          profile: { name: "alice", principal: "alice" },
          people: collection<object>(),
          options: collection<Item>(),
          votes: collection<object>(),
          visits: collection<Item>(),
          optionDraft: "",
          confirmReset: false,
          removeTarget: undefined as Item | undefined,
        };
        const poll = exports.LunchPoll as (
          s: typeof state,
          ctx: { viewer: string; utcDay: number },
        ) => Record<string, unknown>;
        const view = () => poll(state, { viewer: "alice", utcDay: 1 });
        const find = (
          node: unknown,
          label: string,
        ): Record<string, unknown> | undefined => {
          if (Array.isArray(node)) {
            for (const child of node) {
              const found = find(child, label);
              if (found) return found;
            }
          } else if (node && typeof node === "object" && "props" in node) {
            const props = node.props as Record<string, unknown>;
            if (props["aria-label"] === label || props.children === label) {
              return props;
            }
            return find(props.children, label);
          }
        };
        const controls = [
          ["Join poll", "onClick"],
          ["Option title", "oncf-input"],
          ["Option title", "oncf-submit"],
          ["Remove option", "onClick"],
          ["Reset votes", "onClick"],
          ["Cancel reset", "onClick"],
        ] as const;
        for (const [index, [label, event]] of controls.entries()) {
          const invoke = find(fixtureView(view()), label)?.[event];
          if (typeof invoke !== "function") {
            throw new Error("Missing control " + label);
          }
          invoke(detail);
          expect(state.optionDraft).toBe(index >= 1 ? "Soup" : "");
          expect(state.confirmReset).toBe(index === 4);
          expect(state.removeTarget).toBe(
            index >= 3 ? state.options[0] : undefined,
          );
          expect(state.options.map((item) => item.title)).toEqual(
            index >= 2 ? ["Soup"] : [],
          );
        }
      },
    });
  });

  it("trims visit 201 and keeps visits in descending time order", () => {
    runPlainProbe(createPatternProgram(files, entry), entry, {
      name: "LunchPoll",
      observe(exports) {
        const profile = { name: "alice", principal: "alice" };
        const visits = collection<
          {
            title: string;
            loggedAt: number;
            loggedBy: string;
            votes: unknown[];
          }
        >();
        for (let id = 1; id <= 200; id++) {
          visits.push({
            title: String(id),
            loggedAt: id,
            loggedBy: "alice",
            votes: [],
          });
        }
        const state = {
          profile,
          host: profile,
          people: [],
          options: [],
          votes: [],
          visits,
        };
        const ctx = {
          viewer: "alice",
          issuer: "alice",
          time: 86401,
          utcDay: 1,
        };
        const poll = exports.LunchPoll as (
          state: object,
          context: object,
        ) => { logVisit: (event: object, context: object) => void };
        poll(state, ctx).logVisit({ title: "Newest" }, ctx);
        expect(visits.map((visit) => visit.loggedAt)).toEqual([
          86401,
          ...Array.from({ length: 199 }, (_, i) => 200 - i),
        ]);
      },
    });
  });
});
