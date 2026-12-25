/** Checks the image bindings with and without a visible caption. */

import { mockFile, test } from "@commonfabric/pattern-language/test";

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

/** The picker accepts a picture and nothing else. */
export const stored =
  test("shows a stored picture in place of the address", (t) => {
    const owner = t.owner("Ada");
    const reader = t.reader("Ben");
    const image = Image({ url: "https://example.com/harbor.jpg" });
    return [
      reader.sees(image.file, undefined),
      owner.sends(image.choose, {
        files: [{ name: "a.txt", file: mockFile("text/plain", "text") }],
      }).refused("handler"),
      owner.sends(image.choose, {
        files: [
          { name: "a.txt", file: mockFile("text/plain", "text") },
          { name: "a.png", file: mockFile("image/png", "png") },
        ],
      }),
      reader.sees(image.file, (file) => file !== undefined),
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
