/** Registers the file picker for hosts loading the full component library. */

import { CFFile } from "./cf-file.ts";

if (!customElements.get("cf-file")) customElements.define("cf-file", CFFile);

export { CFFile };
