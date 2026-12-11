import {
  handler,
  type Kept,
  pattern,
  type PerSpace,
  type Statement,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compareText,
  compositeKey,
  keptChildren,
  type LocalRelation,
  requestId,
  require,
  rowKey,
  template,
} from "@commonfabric/pattern-language/prototype";
import {
  Card,
  type ChildState,
  clear,
  complete,
  type TaskView,
} from "./nested-task-card.child.tsx";

interface Section extends Statement {
  title: string;
}

interface Task extends Statement {
  board: string;
  placement: string;
  title: string;
}

interface Board extends ChildState {
  boards: PerSpace<LocalRelation<Section, "issuer">>;
  tasks: PerSpace<LocalRelation<Task, "issuer">>;
}

type BoardEdit = { id: string; title: string };
type TaskAdd = { board: string; title: string };
type TaskMove = { id: string; board: string };
type Remove = { id: string };

interface Visible {
  sections: Kept<{ $key: string; title: string }[]>;
  shown: Kept<TaskView[]>;
}

interface Verbs {
  addBoard: Verb<{ title: string }>;
  renameBoard: Verb<BoardEdit>;
  removeBoard: Verb<Remove>;
  addTask: Verb<TaskAdd>;
  moveTask: Verb<TaskMove>;
  removeTask: Verb<Remove>;
  complete: Verb<Remove>;
  clear: Verb<Remove>;
}

const addBoard = handler<{ title: string }, Pick<Board, "boards">>(
  (event, { boards }, { issuer }) => {
    boards.putKey(compositeKey(issuer, requestId()), { title: event.title });
  },
);

const renameBoard = handler<BoardEdit, Pick<Board, "boards">>(
  (event, { boards }) => {
    require(boards.hasKey(event.id));
    boards.putKey(event.id, { title: event.title });
  },
);

const removeBoard = handler<Remove, Pick<Board, "boards">>(
  (event, { boards }) => {
    boards.deleteKey(event.id);
  },
);

const addTask = handler<TaskAdd, Pick<Board, "boards" | "tasks">>(
  (event, { boards, tasks }, { issuer }) => {
    require(boards.hasKey(event.board));
    tasks.putKey(compositeKey(issuer, requestId()), {
      board: event.board,
      placement: requestId(),
      title: event.title,
    });
  },
);

const moveTask = handler<TaskMove, Pick<Board, "boards" | "tasks">>(
  (event, { boards, tasks }) => {
    require(boards.hasKey(event.board));
    require(tasks.hasKey(event.id));
    tasks.putKey(event.id, {
      board: event.board,
      placement: requestId(),
      title: tasks.field(event.id, "title")!,
    });
  },
);

const removeTask = handler<Remove, Pick<Board, "tasks">>((event, { tasks }) => {
  tasks.deleteKey(event.id);
});

export default pattern<Board, Visible & Verbs & { [UI]: unknown }>((
  { boards, tasks, progress },
) => ({
  sections: boards.toSorted((a, b) =>
    compareText(a.title, b.title) || compareRowKeys(a, b)
  ).map((board) => ({ $key: rowKey(board), title: board.title })),
  shown: tasks.toSorted(compareRowKeys).map((task) => ({
    $key: rowKey(task),
    board: task.board,
    placement: task.placement,
    title: task.title,
  })),
  addBoard: addBoard({ boards }),
  renameBoard: renameBoard({ boards }),
  removeBoard: removeBoard({ boards }),
  addTask: addTask({ tasks, boards }),
  moveTask: moveTask({ tasks, boards }),
  removeTask: removeTask({ tasks }),
  complete: complete({ progress }),
  clear: clear({ progress }),
  [UI]: template((view: Visible, _verbs: Verbs) => (
    <section aria-label="Task boards">
      {view.sections.map((board) => (
        <section key={board.$key} aria-label={board.title}>
          <h2>{board.title}</h2>
          {keptChildren(view.shown, board.$key, "board", "placement").map((
            task,
          ) => (
            <Card
              key={task.$key}
              item={task}
              inputs={{ boardTitle: board.title }}
            />
          ))}
        </section>
      ))}
    </section>
  )),
}));
