/** Checks the image bindings with and without a visible caption. */

import { test } from "@commonfabric/pattern-language/test";

import Image from "./main.tsx";

/** The fallback describes only the picture and adds no caption. */
export const captions =
  test("names the picture and selects its caption", (t) => {
    const owner = t.owner("Ada");
    const reader = t.reader("Ben");
    const captioned = Image({
      url: "https://example.com/harbor.jpg",
      caption: "Harbor at dawn",
    });
    const bare = Image({ url: "https://example.com/harbor.jpg", caption: "" });
    return [
      owner.sees(captioned.name, "Harbor at dawn"),
      owner.sees(captioned.url, "https://example.com/harbor.jpg"),
      owner.sees(captioned.caption, "Harbor at dawn"),
      reader.sees(captioned.alt, "Harbor at dawn"),
      reader.sees(captioned.hasCaption, true),
      owner.sees(bare.name, "Image"),
      reader.sees(bare.url, "https://example.com/harbor.jpg"),
      reader.sees(bare.alt, "Image"),
      reader.sees(bare.caption, ""),
      reader.sees(bare.hasCaption, false),
    ];
  });

/** Only an empty caption falls back to the generic name. */
export const defaults =
  test("keeps whitespace and defaults omitted inputs", (t) => {
    const owner = t.owner("Ada");
    const blank = Image({});
    const spaced = Image({ caption: " " });
    return [
      owner.sees(blank.url, ""),
      owner.sees(blank.caption, ""),
      owner.sees(blank.name, "Image"),
      owner.sees(blank.alt, "Image"),
      owner.sees(blank.hasCaption, false),
      owner.sees(spaced.name, " "),
      owner.sees(spaced.alt, " "),
      owner.sees(spaced.hasCaption, true),
    ];
  });
