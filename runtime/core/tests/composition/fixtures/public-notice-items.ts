import {
  handler,
  type Kept,
  pattern,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type LocalRelation,
  requestId,
  subRowKey,
} from "@commonfabric/pattern-language/prototype";

interface Notice extends Statement {
  title: string;
  told: boolean;
  expanded: boolean;
}

interface Notices {
  drafts: PerSpace<LocalRelation<Notice, "issuer", "issuer">>;
  notices: PerSpace<LocalRelation<Notice, "issuer", "all">>;
}

interface Input {
  title: string;
  told: boolean;
  expanded: boolean;
}

interface Edit extends Input {
  id: string;
}

interface Item {
  $key: string;
  label: string;
}

interface View {
  items: Item[];
  add: Verb<Input>;
  draft: Verb<Input>;
  edit: Verb<Edit>;
  remove: Verb<{ id: string }>;
}

const add = handler<Input, Pick<Notices, "notices">>(
  (event, { notices }, { issuer }) => {
    notices.putKey(compositeKey(issuer, requestId()), {
      title: event.title,
      told: event.told,
      expanded: event.expanded,
    });
  },
);

const draft = handler<Input, Pick<Notices, "drafts">>(
  (event, { drafts }, { issuer }) => {
    drafts.putKey(compositeKey(issuer, requestId()), {
      title: event.title,
      told: event.told,
      expanded: event.expanded,
    });
  },
);

const edit = handler<Edit, Pick<Notices, "notices">>((event, { notices }) => {
  notices.putKey(event.id, {
    title: event.title,
    told: event.told,
    expanded: event.expanded,
  });
});

const remove = handler<{ id: string }, Pick<Notices, "notices">>(
  (event, { notices }) => {
    notices.deleteKey(event.id);
  },
);

export default pattern<Notices, View>(({ notices, drafts }) => {
  // FabriChat's manager derives a list from told notices. Each expanded
  // notice here also emits a second occurrence with the same label.
  const items: Kept<Item[]> = notices.toSorted(compareRowKeys).flatMap(
    (row) => {
      if (row.told === false) return [];
      const label = row.title.trim();
      if (row.expanded) {
        return [
          { $key: subRowKey(row, "summary"), label: label },
          { $key: subRowKey(row, "details"), label: label },
        ];
      }
      return [{ $key: subRowKey(row, "summary"), label: label }];
    },
  ).slice(0, 32);
  return {
    items,
    add: add({ notices }),
    draft: draft({ drafts }),
    edit: edit({ notices }),
    remove: remove({ notices }),
  };
});
