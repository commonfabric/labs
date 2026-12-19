/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Checks the delivered preview address and the editable source together. */

import { control, field, test } from "@commonfabric/pattern-language/test";

import LinkPreview from "./main.tsx";

/** A supplied address overrides the default for just that instance. */
export const destinations =
  test("previews GitHub or the supplied page", (t) => {
    const owner = t.owner("Ada");
    const fallback = LinkPreview({});
    const chosen = LinkPreview({ url: "https://example.com/post" });
    return [
      owner.sees(fallback.url, "https://github.com"),
      owner.sees(fallback.name, "Link Preview: https://github.com"),
      owner.sees(
        control("cf-link-preview", "", fallback).url,
        "https://github.com",
      ),
      owner.sees(chosen.url, "https://example.com/post"),
      owner.sees(chosen.name, "Link Preview: https://example.com/post"),
      owner.sees(
        control("cf-link-preview", "", chosen).url,
        "https://example.com/post",
      ),
    ];
  });

/** A writer changes the destination for everyone viewing the piece. */
export const editing =
  test("updates the name, input and preview together", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Ben");
    const reader = t.reader("Cam");
    const page = LinkPreview({});
    return [
      writer.fills(field("URL"), "https://example.org/new"),
      owner.sees(page.url, "https://example.org/new"),
      reader.sees(page.name, "Link Preview: https://example.org/new"),
      reader.sees(field("URL").value, "https://example.org/new"),
      reader.sees(
        control("cf-link-preview", "").url,
        "https://example.org/new",
      ),
      owner.fills(field("URL"), "https://example.com/"),
      writer.sees(control("cf-link-preview", "").url, "https://example.com/"),
    ];
  });

/** Edits pass through empty and partially typed destinations. */
export const partial =
  test("keeps the editor available while replacing a URL", (t) => {
    const owner = t.owner("Ada");
    const page = LinkPreview({});
    return [
      owner.fills(field("URL"), ""),
      owner.sees(page.url, ""),
      owner.sees(field("URL").value, ""),
      owner.lacks(control("cf-link-preview", "")),
      owner.fills(field("URL"), "https://example."),
      owner.sees(page.name, "Link Preview: https://example."),
      owner.lacks(control("cf-link-preview", "")),
      owner.fills(field("URL"), "https://example.org/p?q=1#part"),
      owner.sees(
        control("cf-link-preview", "").url,
        "https://example.org/p?q=1#part",
      ),
    ];
  });
