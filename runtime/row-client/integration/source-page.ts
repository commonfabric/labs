/** Mounts a single-module editor alongside the test subscription. */

import { host } from "../src/boot/browser.ts";
import { showDiagnostics } from "../src/source/diagnostics.ts";

declare global {
  interface Document {
    /** The session used by the filled screen. */
    sourceHost: typeof host;

    /** Reply for the most recent click on Save. */
    editorSave: ReturnType<typeof host.savePattern>;
  }
}

document.sourceHost = host;

const entry = "main.tsx";
const editor = document.createElement("textarea");
editor.setAttribute("aria-label", entry);
const save = document.createElement("button");
save.textContent = "Save";
const feedback = document.createElement("div");
feedback.setAttribute("role", "status");
document.body.append(editor, save, feedback);
save.onclick = async () => {
  const text = editor.value;
  document.editorSave = host.savePattern({
    entry,
    modules: new Map([[entry, new TextEncoder().encode(text)]]),
  });
  const result = await document.editorSave;
  showDiagnostics(
    feedback,
    new Map([[entry, text]]),
    "diagnostics" in result ? result.diagnostics : [],
  );
};
