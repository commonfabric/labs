import {
  handler,
  pattern,
  type PerUser,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";

interface Draft extends Statement {
  text: string;
}

interface Notebook {
  drafts: PerUser<Draft[]>;
}

interface Save {
  text: string;
}

interface Output {
  draftCount: number;
  save: Verb<Save>;
}

const saveDraft = handler<Save, Notebook>((event, { drafts }) => {
  if (event.text !== "") {
    drafts.push({ text: event.text });
  }
});

export default pattern<Notebook, Output>(({ drafts }) => ({
  draftCount: drafts.length,
  save: saveDraft({ drafts }),
}));
