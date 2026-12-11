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
  rowKey,
  subRowKey,
} from "@commonfabric/pattern-language/prototype";

interface Notice extends Statement {
  title: string;
  told: boolean;
  expanded: boolean;
}

interface Notices {
  notices: PerSpace<LocalRelation<Notice, "issuer", "issuer">>;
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
  noticeId: string;
  label: string;
}

interface View {
  items: Item[];
  add: Verb<Input>;
  edit: Verb<Edit>;
  remove: Verb<{ id: string }>;
}

const add = handler<Input, Notices>((event, { notices }, { issuer }) => {
  notices.putKey(compositeKey(issuer, requestId()), {
    title: event.title,
    told: event.told,
    expanded: event.expanded,
  });
});

const edit = handler<Edit, Notices>((event, { notices }) => {
  notices.putKey(event.id, {
    title: event.title,
    told: event.told,
    expanded: event.expanded,
  });
});

const remove = handler<{ id: string }, Notices>((event, { notices }) => {
  notices.deleteKey(event.id);
});

export default pattern<Notices, View>(({ notices }) => {
  // FabriChat's manager derives a list from told notices. Each expanded
  // notice here also emits a second occurrence with the same label.
  const items: Kept<Item[]> = notices.toSorted(compareRowKeys).flatMap(
    (row) => {
      if (row.told === false || row.title.trim() === "") return [];
      const label = row.title.trim();
      if (row.expanded && row.told) {
        return [
          {
            $key: subRowKey(row, "summary"),
            noticeId: rowKey(row),
            label: label,
          },
          {
            $key: subRowKey(row, "details"),
            noticeId: rowKey(row),
            label: label,
          },
        ];
      }
      return [{
        $key: subRowKey(row, "summary"),
        noticeId: rowKey(row),
        label: label,
      }];
    },
  ).slice(0, 32);
  return {
    items,
    add: add({ notices }),
    edit: edit({ notices }),
    remove: remove({ notices }),
  };
});
