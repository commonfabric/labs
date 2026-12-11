import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type Integer,
  type LocalRelation,
  publicItemProseReferences,
  publicItemRoute,
  publicRecordLookup,
  require,
  rowKey,
  selectedItemPreviewRows,
  selectedItemState,
  selectedItemValue,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Chapter extends Statement {
  ordinal: Integer;
  heading: string;
  instructions: string;
}

interface Register {
  chapters: PerSpace<LocalRelation<Chapter, "issuer">>;
}

type Write = { number: Integer; heading: string; instructions: string };

interface Visible {
  entries: {
    $key: string;
    number: Integer;
    heading: string;
    instructions: string;
  }[];
}

interface Verbs {
  write: Verb<Write>;
}

type View = Visible & Verbs & { [UI]: unknown };

const write = handler<Write, Register>((event, { chapters }) => {
  require(event.number > 0);
  chapters.putKey(compositeKey(event.number), {
    ordinal: event.number,
    heading: event.heading,
    instructions: event.instructions,
  });
});

export const route = publicItemRoute("number");
export const chapter = publicRecordLookup("entries", [
  "number",
  "heading",
  "instructions",
]);
export const crossLinks = publicItemProseReferences(
  "entries",
  "number",
  "heading",
  "instructions",
);

export default pattern<Register, View>(({ chapters }) => ({
  entries: chapters.toSorted((a, b) =>
    a.ordinal - b.ordinal || compareRowKeys(a, b)
  ).slice(0, 50).map((row) => ({
    $key: rowKey(row),
    number: row.ordinal,
    heading: row.heading,
    instructions: row.instructions,
  })),
  write: write({ chapters }),
  [UI]: template((view: Visible, verbs: Verbs) => (
    <div>
      {selectedItemState("active")
        ? (
          <section data-item-detail="" aria-label="Manual chapter">
            <a href="#" data-item-board="">Back to chapters</a>
            <h2>{selectedItemValue("heading", "text")}</h2>
            <p>
              {selectedItemValue("bodyParts", "present", "$item")
                ? (
                  <span>
                    {selectedItemPreviewRows([{
                      projection: "$item",
                      collection: "bodyParts",
                      key: "key",
                      fields: {
                        text: ["text", "text"],
                        number: ["number", "integer"],
                      },
                    }], 201).map((part) => (
                      <span key={part.$key}>
                        {part.number
                          ? (
                            <a href="#" data-item-key={part.number}>
                              {part.text}
                            </a>
                          )
                          : <span>{part.text}</span>}
                      </span>
                    ))}
                  </span>
                )
                : <span>{selectedItemValue("instructions", "text")}</span>}
            </p>
            {selectedItemValue("backlinks", "present", "$item") && (
              <section aria-label="Citing chapters">
                {selectedItemPreviewRows([{
                  projection: "$item",
                  collection: "backlinks",
                  key: "key",
                  fields: {
                    heading: ["title", "text"],
                    number: ["number", "integer"],
                  },
                }], 50).map((source) => (
                  <a key={source.$key} href="#" data-item-key={source.number}>
                    {source.heading}
                  </a>
                ))}
              </section>
            )}
          </section>
        )
        : (
          <section data-item-list="" aria-label="Service manual">
            <form onSubmit={submit(verbs.write)}>
              <label>
                Chapter number<input name="number" type="number" required />
              </label>
              <label>
                Title<input name="heading" required />
              </label>
              <label>
                Instructions<textarea name="instructions" required />
              </label>
              <button type="submit">Save chapter</button>
            </form>
            {view.entries.map((row) => (
              <p key={row.$key}>
                <a href="#" data-item-key={row.number}>{row.heading}</a>
              </p>
            ))}
          </section>
        )}
    </div>
  )),
}));
