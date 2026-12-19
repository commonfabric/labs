import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { quickCapture } from "./dialog.ts";
import { generateObject } from "./generate-object.ts";
import titleRequest from "./title.json" with { type: "json" };

describe("Model effects", () => {
  function titles() {
    const sent: { payload: string; settle: (data: unknown) => void }[] = [];
    const title = generateObject((payload, settle) =>
      sent.push({ payload, settle })
    );
    return { title, sent };
  }

  const first = "01".repeat(32);
  const second = "02".repeat(32);
  const third = "03".repeat(32);
  const prompt = [titleRequest.prompt];

  it("shares the first message's title only within its class and bucket", () => {
    const { title, sent } = titles();
    expect(sent).toHaveLength(0);
    const digest = title.demand("a", "team", [[
      { type: "text", text: prompt[0] },
      { type: "image" },
    ], "later"], 0);
    expect(digest).toBe("g6H6XQ3T_aBcyqNGvRG3hsx78UamkeQ2m9G-yw1jG9M");
    expect(title.demand("b", "team", prompt, 10)).toBe(digest);
    expect(title.read("a")).toEqual({ state: "pending" });
    expect(title.title("a")).toBe("Untitled Chat");
    expect(sent).toHaveLength(1);
    expect(sent[0].payload).toBe(JSON.stringify(titleRequest));
    title.demand("c", "public", prompt, 10);
    sent[0].settle({ title: "Monday Plumbing" });
    sent[0].settle({ title: "duplicate" });
    expect(title.read("b")).toEqual({
      state: "ready",
      title: "Monday Plumbing",
      integrity: "model",
    });
    expect(title.read("c")).toEqual({ state: "pending" });
    title.close("a");
    expect(title.read("a")).toBeUndefined();
    title.demand("a", "team", prompt, 999);
    expect(title.title("a")).toBe("Monday Plumbing");
    expect(sent).toHaveLength(2);
    title.demand("a", "team", prompt, 1000);
    expect(title.read("a")).toEqual({ state: "pending" });
    expect(sent).toHaveLength(3);
  });

  it("keeps a previous reader live while rejecting malformed titles in the next bucket", () => {
    const { title, sent } = titles();
    title.demand("a", "team", prompt, 1);
    title.demand("b", "team", prompt, 1000);
    sent[0].settle({ title: "First" });
    sent[1].settle({ title: "More than three words" });
    expect(title.title("a")).toBe("First");
    expect(title.read("b")).toEqual({ state: "error", reason: "decode" });
    title.demand("b", "team", prompt, 2000);
    sent[2].settle({ title: "  " });
    expect(title.read("b")).toEqual({ state: "error", reason: "decode" });
  });

  it("ignores superseded titles and falls back on malformed or refused output", () => {
    const { title, sent } = titles();
    title.demand("a", "team", ["old"], 1);
    title.demand("a", "team", ["new"], 2);
    sent[0].settle({ title: "Old" });
    expect(title.read("a")).toEqual({ state: "pending" });
    sent[1].settle({ title: 123 });
    expect(title.read("a")).toEqual({ state: "error", reason: "decode" });
    expect(title.title("a")).toBe("Untitled Chat");
    title.demand("a", "private", ["secret"], 3);
    expect(title.read("a")).toEqual({ state: "error", reason: "ceiling" });
    expect(sent).toHaveLength(2);
  });

  it("keeps the chatbot untitled when the model fails and the viewer reopens it", () => {
    const { title, sent } = titles();
    const input = ["Summarize the pasted words"];
    title.demand("chat", "team", input, 1);
    title.close("chat");
    title.demand("chat", "team", input, 2);
    sent[0].settle({ error: "The model is unavailable." });
    expect(title.title("chat")).toBe("Untitled Chat");
    expect(title.read("chat")?.state).toBe("error");
    expect(sent).toHaveLength(1);
  });

  it("counts failed replies, resolves pasted text inline and clears Quick Capture", () => {
    const chat = quickCapture(() => false);
    const empty = "Quick capture — paste text to organize into notes";
    expect(chat.summary).toBe(empty);
    chat.addMessage(prompt[0]);
    chat.rule(first);
    chat.receive(first, "failed", { error: "The model is unavailable." });
    expect(chat.summary).toBe("Quick Capture (2 messages)");
    chat.paste("File this: [Pasted text](#att-1)", "att-1", "buy more flour");
    const next = chat.rule(second)!;
    expect(JSON.parse(next.payload.prompt)[2]).toEqual({
      role: "user",
      content: "File this: buy more flour",
    });
    chat.receive(second, "failed again", null);
    expect(chat.summary).toBe("Quick Capture (4 messages)");
    expect(chat.messages[3].state).toBe("error");
    const { clear } = chat;
    clear();
    expect(chat.summary).toBe(empty);
    expect(chat.messages).toEqual([]);
  });

  it("registers notes once, requires a gesture to publish and rejects stale handles", () => {
    const chat = quickCapture((row, evidence) =>
      row.call?.response === "r" && row.call.ordinal === 2 &&
      evidence === "gesture"
    );
    chat.addMessage("File my notes");
    const request = chat.rule(first, ["private-row-id"])!;
    expect(request.payload.system).not.toContain("private-row-id");
    const handle = JSON.parse(request.payload.system.split("\n")[1]).handles[0];
    expect(chat.rule(second)).toBeUndefined();
    const calls = ["createNote", "createNotebook", "confirm"].map((name) => ({
      name,
      handle,
      input: "Capture Log",
    }));
    expect(chat.receive(first, "r", { text: "", calls })).toBe(true);
    expect(chat.receive(first, "r", { text: "", calls })).toBe(false);
    expect(chat.dispatchTool("r", 0)).toBe(true);
    expect(chat.dispatchTool("r", 0)).toBe(false);
    expect(chat.dispatchTool("r", 1)).toBe(true);
    expect(chat.dispatchTool("r", 2)).toBe(false);
    expect(chat.approveProposal("r", 2, "wrong")).toBe(false);
    expect(chat.pieces.map((p) => p.kind)).toEqual([
      "createNote",
      "createNotebook",
    ]);
    expect(chat.approveProposal("r", 2, "gesture")).toBe(true);
    expect(chat.pieces.map((p) => p.label)).toEqual([2, 2, 1]);
    expect(chat.pieces[0].target).toBe("private-row-id");
    const next = chat.rule(second, ["other"])!;
    expect(next.payload.prompt).toContain("Committed");
    expect(next.label).toBe(2);
    expect(chat.receive(second, "s", { text: "", calls: [calls[0]] })).toBe(
      false,
    );
    expect(chat.messages.at(-1)?.state).toBe("error");
    expect(chat.pieces).toHaveLength(3);
  });

  it("refuses model authorship and stops after a private tool read", () => {
    const chat = quickCapture(() => false);
    chat.addMessage("Publish");
    const turn = chat.rule(first, ["note"])!;
    const handle = JSON.parse(turn.payload.system.split("\n")[1]).handles[0];
    chat.receive(first, "r", {
      text: "",
      calls: [{ name: "publish", handle, input: "x" }],
    });
    expect(chat.dispatchTool("r", 0)).toBe(false);
    expect(chat.pieces).toHaveLength(0);
    chat.addMessage("Read");
    chat.rule(second);
    chat.receive(second, "s", {
      text: "",
      calls: [{ name: "readPrivate", input: "" }],
    });
    expect(chat.dispatchTool("s", 0)).toBe(true);
    expect(chat.rule(third)).toBeUndefined();
    expect(chat.messages.at(-1)?.text).toBe("Model request refused");
  });

  it("shows only live authorized text and discards canceled replies", () => {
    const chat = quickCapture(() => false);
    chat.addMessage("Hello");
    chat.rule(first);
    chat.chunk(first, "hidden", false);
    chat.chunk(first, "<b>", true);
    chat.chunk(first, "hello", true);
    expect(chat.display).toBe("<b>hello");
    expect(chat.messages.at(-1)?.text).toBe("");
    chat.receive(first, "reply", { text: "<b>hello" });
    expect(chat.display).toBe("");
    expect(chat.messages.at(-1)?.text).toBe("<b>hello");
    chat.addMessage("Next");
    chat.rule(second);
    chat.chunk(second, "wait", true);
    expect(chat.stop()).toBe(second);
    chat.chunk(second, "late", true);
    expect(chat.display).toBe("");
    expect(chat.receive(second, "late", { text: "late" })).toBe(false);
    expect(chat.messages.at(-1)?.state).toBe("stopped");
  });
});
