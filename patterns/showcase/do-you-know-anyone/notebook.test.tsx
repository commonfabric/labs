import { button, test } from "@commonfabric/pattern-language/test";
import Notebook from "./notebook.tsx";

export const writes =
  test("writes a line about a person and adds to it", (t) => {
    const radek = t.owner("Radek");
    const book = Notebook({});
    return [
      radek.sends(book.write, {
        message: "Ivo: plays the accordion\nLena teaches at the music school",
      }),
      radek.sends(book.write, { message: "Ivo: repairs his own" }),
      radek.sees(book.book, {
        people: [
          {
            name: "Ivo",
            note: "plays the accordion. repairs his own",
            words: " ivo plays the accordion repairs his own ",
            year: 2023,
          },
          {
            name: "Lena",
            note: "teaches at the music school",
            words: " lena teaches at the music school ",
            year: 2023,
          },
        ],
      }),
      radek.sends(book.write, { message: "Ivo" }).refused("handler"),
    ];
  });

export const examples = test("keeps invented people apart", (t) => {
  const radek = t.owner("Radek");
  const book = Notebook({});
  return [
    radek.sends(book.write, { message: "Ivo: my dentist" }),
    radek.presses(button("Try it with nine invented people")),
    radek.presses(button("Take the invented people out")),
    radek.sees(book.book, {
      people: [
        {
          name: "Ivo",
          note: "my dentist",
          words: " ivo my dentist ",
          year: 2023,
        },
      ],
    }),
  ];
});
