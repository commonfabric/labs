/** Common authoring imports and the name grammar for sibling modules. */

import { fromFileUrl } from "@std/path";

export const authoring = fromFileUrl(
  new URL("../../pattern-language/src/authoring.ts", import.meta.url),
);
export const authoringImport = "@commonfabric/pattern-language";
export const prototypeImport = `${authoringImport}/prototype`;
export const prototype = fromFileUrl(
  new URL("../../pattern-language/src/prototype.ts", import.meta.url),
);
export const permitted = new Map([
  [authoringImport, authoring],
  [prototypeImport, prototype],
  ["./authoring.ts", authoring],
]);

export const helperImport = /^\.\/[a-zA-Z0-9_-]+\.ts$/;
export const childImport = /^\.\/[a-zA-Z0-9_-]+\.child\.tsx$/;

export const search = fromFileUrl(
  new URL("../../pattern-language/src/search.ts", import.meta.url),
);
