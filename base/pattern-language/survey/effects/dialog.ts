/**
 * Quick Capture's transcript, note registry and streaming display. The display
 * is session-local. Chunks never change the pending message.
 */

import { type DialogMessage, llmDialog } from "../../src/dialog/mod.ts";

const person = 1;
const model = 2;
const privateRead = 3;
const write = {
  kind: "verb",
  input: "string + handle",
  result: "string",
} as const;

/** Applies the capture tools with a gesture verifier supplied by the display. */
export function quickCapture(
  verify: (proposal: Readonly<DialogMessage>, evidence: string) => boolean,
) {
  const rows: DialogMessage[] = [];
  const pieces: {
    kind: string;
    target: string;
    text: string;
    label: number;
  }[] = [];
  const dialog = llmDialog({
    sink: "assistant",
    system: "Organize captured text into notes.",
    rows,
    tools: {
      createNote: write,
      createNotebook: write,
      publish: write,
      confirm: { ...write, confirmation: true },
      readPrivate: { kind: "view", input: "string", result: "string" },
    },
    authorize: (_, labels) => {
      if (labels.includes(privateRead)) return;
      return labels.includes(model) ? model : person;
    },
    verifyGesture: (row, evidence) =>
      verify(row, evidence) ? person : undefined,
    execute(call, text, label, control) {
      if (control.includes(privateRead)) return;
      if (call.name === "readPrivate") {
        return { text: "private", label: privateRead };
      }
      if (!call.target) return;
      const authorOnly = call.name === "publish" || call.name === "confirm";
      if (label !== (authorOnly ? person : model)) return;
      pieces.push({ kind: call.name, target: call.target, text, label });
      return { text: "Committed", label };
    },
  });
  let preview = "";
  const pending = (request: string) =>
    rows.some((r) => r.request === request && r.state === "pending");

  /** Stops the active turn and retires its preview. */
  function stop() {
    preview = "";
    return dialog.stop();
  }

  return {
    pieces,
    addMessage: (text: string) => dialog.addMessage(text, person),
    rule: dialog.rule,
    dispatchTool: dialog.dispatchTool,
    approveProposal: dialog.approveProposal,

    get messages() {
      return dialog.messages;
    },

    get summary() {
      return rows.length
        ? `Quick Capture (${rows.length} messages)`
        : "Quick capture — paste text to organize into notes";
    },

    get display() {
      return preview;
    },

    /** Resolves clipboard references before adding the prompt to the transcript. */
    paste(text: string, id: string, content: string) {
      return dialog.addMessage(
        text.replaceAll(`[Pasted text](#${id})`, () => content),
        person,
      );
    },

    /** Applies an authorized display delta to its live turn. */
    chunk(request: string, text: string, cleared: boolean) {
      if (cleared && pending(request)) preview += text;
    },

    /** Binds each provider reply to the model's integrity class. */
    receive(request: string, response: string, reply: unknown) {
      if (pending(request)) preview = "";
      return dialog.receive(request, response, reply, model);
    },

    stop,

    /** Clears the transcript while keeping registered notes. */
    clear() {
      stop();
      rows.length = 0;
    },
  };
}
