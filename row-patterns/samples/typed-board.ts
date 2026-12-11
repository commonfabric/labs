import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type Integer,
  type LocalRelation,
  requestId,
  require,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Task {
  title: string;
  priority: Integer;
  done: boolean;
}

interface State {
  tasks: PerSpace<LocalRelation<Task, "writer">>;
}

interface Revise extends Task {
  id: string;
}

interface Remove {
  id: string;
}

interface View {
  tasks: (Task & { $key: string })[];
  add: Verb<Task>;
  revise: Verb<Revise>;
  remove: Verb<Remove>;
}

const add = handler<Task, State>((event, { tasks }, { issuer }) => {
  const title = event.title.trim();
  require(title !== "");
  tasks.putKey(compositeKey(issuer, requestId()), {
    title: title,
    priority: event.priority,
    done: event.done,
  });
});

const revise = handler<Revise, State>((event, { tasks }) => {
  const title = event.title.trim();
  require(title !== "");
  require(tasks.hasKey(event.id));
  tasks.putKey(event.id, {
    title: title,
    priority: event.priority,
    done: event.done,
  });
});

const remove = handler<Remove, State>((event, { tasks }) => {
  require(tasks.hasKey(event.id));
  tasks.deleteKey(event.id);
});

export default pattern<State, View>(({ tasks }) => ({
  tasks: tasks.toSorted((left, right) =>
    (right.priority - left.priority) || compareRowKeys(left, right)
  ).slice(0, 5).map((task) => ({
    $key: rowKey(task),
    title: task.title,
    priority: task.priority,
    done: task.done,
  })),
  add: add({ tasks }),
  revise: revise({ tasks }),
  remove: remove({ tasks }),
}));
