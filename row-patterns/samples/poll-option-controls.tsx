import {
  handler,
  type Kept,
  pattern,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  requestId,
  require,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";
import {
  castVote,
  clearMyVote,
  OptionControls,
  type OptionView,
  type Poll,
  type Target,
} from "./poll-option-controls.child.tsx";

interface OptionName {
  title: string;
}

interface Visibility extends Target {
  visible: boolean;
}

interface View {
  shown: Kept<OptionView[]>;
  options: OptionView[];
}

interface Actions {
  add: Verb<OptionName>;
  placeMark: Verb<Target>;
  removeMark: Verb<Target>;
  setVisible: Verb<Visibility>;
  removeOption: Verb<Target>;
}

const add = handler<OptionName, Pick<Poll, "options">>(
  (event, { options }, { issuer }) => {
    const title = event.title.trim();
    require(title !== "");
    options.putKey(compositeKey(issuer, requestId()), {
      title: title,
      visible: true,
    });
  },
);

const setVisible = handler<Visibility, Pick<Poll, "options">>(
  (event, { options }) => {
    require(options.hasKey(event.id));
    options.putKey(event.id, {
      title: options.field(event.id, "title")!,
      visible: event.visible,
    });
  },
);

const removeOption = handler<Target, Pick<Poll, "options">>(
  (event, { options }) => {
    options.deleteKey(event.id);
  },
);

export default pattern<Poll, View & Actions & { [UI]: unknown }>(
  ({ options, marks }) => ({
    shown: options.filter((row) => row.visible === true).toSorted(
      compareRowKeys,
    )
      .map((row) => ({ $key: rowKey(row), title: row.title })),
    options: options.toSorted(compareRowKeys)
      .map((row) => ({ $key: rowKey(row), title: row.title })),
    add: add({ options }),
    setVisible: setVisible({ options }),
    removeOption: removeOption({ options }),
    placeMark: castVote({ marks }),
    removeMark: clearMyVote({ marks }),
    [UI]: template((view: View, verbs: Actions) => (
      <section>
        <form onSubmit={submit(verbs.add)}>
          <label>
            Option<input name="title" required />
          </label>
          <button type="submit">Add option</button>
        </form>
        {view.shown.map((row) => <OptionControls key={row.$key} item={row} />)}
      </section>
    )),
  }),
);
