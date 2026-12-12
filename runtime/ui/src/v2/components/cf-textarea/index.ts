import { textField } from "../../core/legacy-fields.ts";
import { CFTextarea } from "./cf-textarea.ts";

CFTextarea.createField = textField;
if (!customElements.get("cf-textarea")) {
  customElements.define("cf-textarea", CFTextarea);
}

export type { CFTextarea as CFTextareaElement } from "./cf-textarea.ts";

export { CFTextarea };
