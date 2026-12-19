import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  agentDialog,
  type DialogMessage,
  llmDialog,
  toolSchemas,
  toolsFromExports,
} from "@commonfabric/pattern-language/dialog";

const first = "01".repeat(32);
const second = "02".repeat(32);
const options = { sink: "assistant", system: "Help" };
const tools = {
  read: { kind: "view", input: "string", result: "string" },
  edit: { kind: "verb", input: "string + handle", result: "string" },
  confirm: {
    kind: "verb",
    input: "string + handle",
    result: "string",
    confirmation: true,
  },
} as const;

describe("Dialog handlers", () => {
  it("derives signatures from selected exports without exposing arbitrary references", () => {
    const plan = {
      types: [{ variant: "String" }, {
        variant: "Reference",
        kind: { variant: "RowRef" },
      }, {
        variant: "Row",
        fields: new Map([[0, { ty: 0, optional: false }], [1, {
          ty: 1,
          optional: false,
        }]]),
      }, {
        variant: "Row",
        fields: new Map([[0, { ty: 0, optional: false }]]),
      }],
      interface: {
        verbs: new Map([[3, {
          name: { current: "edit" },
          argumentRowType: 2,
          result: 0,
        }]]),
        outputs: new Map([[4, { name: { current: "read" }, rowType: 3 }]]),
      },
      views: new Map([[4, {}]]),
    };
    const selected = toolsFromExports(plan, ["edit", "read"], ["edit"]);
    expect(selected.edit.confirmation).toBe(true);
    expect(toolSchemas(selected)).toEqual(
      toolSchemas({ edit: tools.edit, read: tools.read }),
    );
    expect(() => toolsFromExports(plan, ["missing"])).toThrow("unsupported");
    plan.types[1] = { variant: "Reference", kind: { variant: "Writable" } };
    expect(() => toolsFromExports(plan, ["edit"])).toThrow("unsupported");
  });

  it("resumes one pending model request using only the relation", () => {
    const rows: DialogMessage[] = [];
    const dialog = llmDialog({ ...options, rows });
    expect(dialog.rule(first)).toBeUndefined();
    expect(dialog.addMessage("hello")).toBe(true);
    const request = dialog.rule(first);
    expect(request?.payload.prompt).toBe('[{"role":"user","content":"hello"}]');
    expect(dialog.messages.at(-1)?.state).toBe("pending");
    const resumed = llmDialog({ ...options, rows });
    expect(resumed.rule(second)).toBeUndefined();
    expect(resumed.receive(second, "event", { text: "early" }, 1)).toBe(false);
    expect(resumed.receive(first, "event", { text: "world" }, 1)).toBe(true);
    expect(resumed.receive(first, "event", { text: "duplicate" }, 1)).toBe(
      false,
    );
    expect(resumed.messages.map((r) => r.text)).toEqual(["hello", "world"]);
    expect(resumed.rule(second)).toBeUndefined();
  });

  it("offers only declared schemas and resolves targets once in response order", () => {
    const seen: string[] = [];
    const dialog = agentDialog({
      ...options,
      tools,
      execute: (call, input, label) => {
        seen.push(
          [call.response, call.ordinal, call.target, input, label].join("/"),
        );
        return { text: "ok", label: 0 };
      },
      authorize: () => 0,
      verifyGesture: (row, proof) =>
        row.text === "two" && proof === "yes" ? 2 : undefined,
    });
    expect(toolSchemas(tools)).toEqual([
      { name: "confirm", input: "string + handle", result: "string" },
      { name: "edit", input: "string + handle", result: "string" },
      { name: "read", input: "string", result: "string" },
    ]);
    dialog.addMessage("go");
    const request = dialog.rule(first, ["row-identity"])!;
    expect(request.payload.system).not.toContain("row-identity");
    expect(dialog.messages[1]).not.toHaveProperty("handles");
    const handle = JSON.parse(request.payload.system.split("\n")[1]).handles[0];
    const data = {
      text: "",
      calls: [{ name: "edit", input: "one", handle }, {
        name: "confirm",
        input: "two",
        handle,
      }],
    };
    expect(dialog.receive(first, "r", data, 1)).toBe(true);
    expect(dialog.dispatchTool("r", 0)).toBe(true);
    expect(dialog.receive(first, "r", data, 1)).toBe(false);
    expect(dialog.dispatchTool("r", 0)).toBe(false);
    expect(dialog.dispatchTool("r", 1)).toBe(false);
    expect(dialog.approveProposal("r", 1, "no")).toBe(false);
    expect(dialog.rule(second)).toBeUndefined();
    expect(dialog.approveProposal("r", 1, "yes")).toBe(true);
    expect(dialog.approveProposal("r", 1, "yes")).toBe(false);
    expect(seen).toEqual(["r/0/row-identity/one/1", "r/1/row-identity/two/2"]);
    expect(dialog.rule(second, ["row-identity"])).toBeDefined();
    expect(dialog.receive(second, "r", { text: "reused" }, 1)).toBe(false);
    expect(dialog.messages.at(-1)?.state).toBe("pending");
    expect(dialog.receive(second, "r2", data, 1)).toBe(false);
    expect(dialog.messages.at(-1)?.state).toBe("error");
  });

  it("refuses forged handles, unknown exports and reference-shaped data before any call", () => {
    for (
      const call of [
        { name: "edit", input: "x", handle: "forged" },
        { name: "edit", input: "x" },
        { name: "read", input: { ref: "id" } },
        { name: "read", input: "x", ref: "id" },
        { name: "toString", input: "x" },
      ]
    ) {
      const dialog = agentDialog({ ...options, tools });
      dialog.addMessage("go");
      dialog.rule(first);
      expect(
        dialog.receive(first, "r", {
          text: "",
          calls: [{ name: "read", input: "" }, call],
        }, 1),
      ).toBe(false);
      expect(dialog.messages.length).toBe(2);
      expect(dialog.rule(second)).toBeUndefined();
    }
  });

  it("counts all siblings against the hop limit before dispatch", () => {
    const dialog = agentDialog({ ...options, tools, budget: { hops: 1 } });
    dialog.addMessage("go");
    dialog.rule(first);
    const call = { name: "read", input: "" };
    expect(dialog.receive(first, "event", { text: "", calls: [call, call] }, 1))
      .toBe(false);
    expect(dialog.messages.at(-1)?.state).toBe("stopped");
    expect(dialog.dispatchTool("event", 0)).toBe(false);
  });

  it("joins a view result into the next sink decision", () => {
    const dialog = agentDialog({
      ...options,
      tools,
      execute: () => ({ text: "secret", label: 3 }),
      authorize: (_, labels) => labels.includes(3) ? undefined : 0,
    });
    dialog.addMessage("go");
    dialog.rule(first);
    dialog.receive(first, "r", {
      text: "",
      calls: [{ name: "read", input: "" }],
    }, 1);
    dialog.dispatchTool("r", 0);
    expect(dialog.messages.at(-1)?.label).toBe(3);
    expect(dialog.rule(second)).toBeUndefined();
    expect(dialog.messages.at(-1)?.text).toBe("Model request refused");
  });

  it("stops at each bound and suppresses a late response after cancellation", () => {
    for (
      const budget of [{ turns: 1 }, { stepsPerTurn: 1 }, { hops: 1 }, {
        chargeLimit: 1,
      }]
    ) {
      const dialog = agentDialog({
        ...options,
        tools,
        budget,
        execute: () => ({ text: "ok", label: 0 }),
      });
      dialog.addMessage("go");
      dialog.rule(first);
      if (budget.turns) {
        dialog.receive(first, "r", { text: "done" }, 0);
        dialog.addMessage("again");
      } else {
        dialog.receive(first, "r", {
          text: "",
          calls: [{ name: "read", input: "" }],
        }, 0);
        dialog.dispatchTool("r", 0);
      }
      expect(dialog.rule(second)).toBeUndefined();
      expect(dialog.messages.at(-1)?.state).toBe("stopped");
    }
    const dialog = llmDialog(options);
    dialog.addMessage("go");
    dialog.rule(first);
    expect(dialog.stop()).toBe(first);
    expect(dialog.receive(first, "r", { text: "late" }, 0)).toBe(false);
    expect(dialog.rule(second)).toBeUndefined();
  });
});
