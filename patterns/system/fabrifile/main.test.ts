import { button, mockFile, test } from "@commonfabric/pattern-language/test";

import { FabriFile } from "./main.tsx";

/** The picker contributes all successful files in selection order. */
export const batch = test("a writer shares one batch with readers", (t) => {
  const owner = t.owner("Ada");
  const writer = t.writer("Ben");
  const reader = t.reader("Cam");
  const library = FabriFile({});
  return [
    owner.sees(library.count, 0),
    writer.sends(library.add, {
      files: [
        { name: "notes.txt", file: mockFile("text/plain", "café") },
        { name: "empty.csv", file: mockFile("text/csv", "") },
      ],
    }),
    reader.sees(library.count, 2),
    reader.sees(
      library.files,
      (files) => files[0].file.size === 5 && files[1].file.type === "text/csv",
    ),
    reader.sees(library.files, [
      { name: "notes.txt", file: mockFile("text/plain", "café") },
      { name: "empty.csv", file: mockFile("text/csv", "") },
    ]),
  ];
});

/** Equal references can be held by two independently removable rows. */
export const duplicate = test("removing a copy keeps its sibling", (t) => {
  const owner = t.owner("Ada");
  const library = FabriFile({});
  return [
    owner.sends(library.add, {
      files: [
        { name: "one.txt", file: mockFile("text/plain", "x") },
        { name: "two.txt", file: mockFile("text/plain", "x") },
      ],
    }),
    owner.presses(button("Remove one.txt")),
    owner.sees(library.files, [
      { name: "two.txt", file: mockFile("text/plain", "x") },
    ]),
    owner.presses(button("Remove two.txt")),
    owner.sees(library.files, []),
  ];
});

/** File names are display metadata. They need not be unique. */
export const names = test("two files may have the same name", (t) => {
  const owner = t.owner("Ada");
  const library = FabriFile({});
  return [
    owner.sends(library.add, {
      files: [
        { name: "notes", file: mockFile("text/plain", "A") },
        { name: "notes", file: mockFile("text/plain", "B") },
      ],
    }),
    owner.sees(library.files, [
      { name: "notes", file: mockFile("text/plain", "A") },
      { name: "notes", file: mockFile("text/plain", "B") },
    ]),
  ];
});
