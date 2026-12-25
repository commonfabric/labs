## Summary

A press on a control can now start an agent run that changes something. Until now a run that a pattern asked for could only read and answer. This is change 8.5 of the [runtime layers](https://github.com/commonfabric/labs/blob/main/docs/plans/runtime-layers/08-agents.md). #11219 is its first half: it lets every server read what this one writes.

```tsx
interface State {
  order: CommandByAction<Default<string, "">, typeof place, "Order", "Bakery">;
  presses: Default<number, 0>;
}
const place = handler<void, State>((_, state) => {
  state.order = "Order bread";
  state.presses = state.presses + 1;
});

export default pattern((state: PatternState<State>) => {
  const run = agent<{ answer: string }>(
    state.order === "" ? undefined : { prompt: ["Use the tools of this bakery.", state.order], key: state.presses },
  );
  return {
    [UI]: (
      <main data-ui-pattern="Bakery" data-ui-event-integrity="Bakery">
        <button data-ui-action="Order" onClick={place(state)}>Order bread</button>
        <p>{run.pending ? "Working" : ""}</p>
      </main>
    ),
  };
});
```

`docs/common/patterns/compiled.md`, "Let a button start an agent", has the complete example.

## What a person notices

Nothing yet on a deployed server, because none of them passes the requests of `agent()` to a harness. Change 6.7 does that. With a harness, as in the tests:

- Ada presses "Order bread", and the agent that this starts bakes it. Before, the agent answered that it had no command.
- The next day a rule reads the same text and starts a run. That run gives an answer and changes nothing.
- Ada presses "Ask", and the agent that this starts asks a second agent. The second one gets the text as background and changes nothing. This is the first follow-up.
- Ada presses "Approve" in a list of wishes, and a bakery pattern works on the wishes. The bakery's run starts at the next event of the bakery and gets the text as background. With #11068 (same space) and #11112 (another space) the press itself starts that run, and then it has the command. `a_press_alone_gives_the_run_of_another_instance_a_command` is ignored until then, so this path has unit tests and no test from the press to the run.
- Bob's agent quotes what Ada pressed. It does not follow it.
- Ada's agent cannot press for her. The server gives an agent no page, and refuses a press that names none.

## Which layer decides what

| Layer | What it does here |
| --- | --- |
| Pattern | Declares the field in which a press gives a command, with its handler, action and surface |
| Compiler and verifier | Keep the declaration in the plan (`interface.commands`), by handler, action, surface and required evidence. The verifier checks that the field is a text and that a reviewed press calls the handler |
| Engine | Checks at each write who may write the field, as before. Attaches the claim `PromptSlotBound` to a text that the handler stores in such a field, if it equals a text of the verified press. A pattern cannot write the claim. It stays with unchanged copies |
| Server | Knows which press began a chain of events. It sends the claim with a request only if that press began the chain |
| Harness | Gives each part of the prompt its role from the label alone. One press is a command for one run |

**Refusals added:** one, when compiling. `CommandByAction` on a field that is neither a text nor a list whose rows have a text field is an error, because one stored value has one label (LABEL-90) and the claim would have no effect. Nothing is refused at run time.

**Refusals removed:** the harness no longer refuses every changing tool in a run that a pattern asked for.

**Texts of a press:**

- The text that the person typed.
- Each text that the control lists in `discloses`. A text that Ben wrote and Ada's control shows is Ada's command after her press.
- All that the control shows, with each disclosed value in its place. `Order {count} loaves` gives "Order 2 loaves", and neither "Order" nor "loaves". So "Do not {item} order bread" cannot give "order bread". Beside a value that the control does not list, or a component with words of its own, the words give no command.
- The name of the action, only for a control without words: one with a picture, or one that shows only a computed label such as `{name}`.

The name of a control and of its surface are literals. A computed name, or one that no field declares, is an error when the pattern is compiled, and the message names it.

The compiler gives a notice for a declared control whose words give no command, and says why: a value that `discloses` does not list, or something with words of its own.

If a prompt uses a field that a press writes with `TrustedActionWrite`, `cf check` and `cf save` say that the run gets the text as background, and name `CommandByAction`.

## Which runs a press starts

The store already keeps the events that began each chain (`rule_origins`) and the events that used a gesture (`reviewed_origins`). The server follows the chain back when it evaluates the rules of a commit, and stops at the answer to a request (`Store::chain_presses`). So the result is the same after a restart and for a request that waits for its rule's rate. It reads at most 1,000 commits. A cause that waits in the queue of another space carries the press with it.

These runs get the text as background: one that starts when a page is read, after the answer of a request or an agent, after a `send` to another instance, or at a later event. The same holds if the server stops after the commit and before it has queued the cause for another space.

## Limits

- **Two harnesses.** Each harness knows only its own runs. If one press starts two runs in two harnesses, both accept it. The same holds if a second harness takes over a request whose lease has ended. The prompt then says that an earlier run may have acted.
- **Misleading controls.** A pattern declares its own controls, and a press does not prove that the control was visible. The server checks that the person's page contains it. A covered control gives a command too until change 3.3.
- **Other servers.** The claim goes with a text to another server. A rule there cannot use it yet, because no rule can read a value of an instance on another server.
- **Not included.** Standing instructions (8.8), and changes inside the fabric without a command (8.7).

## Specification

[specs#169](https://github.com/commonfabric/specs/pull/169) states the rule: §18.3.1.1, with a Lean model. The owner ruled on December 24 that a press on a declared control that shows a text makes this text a command, only for the run that the press started, and that code which carries out a ruling may land while its specification is open. `Session::commands_in` decides, and has the `SPEC-PENDING` marker.

## Tests

With a real server and a harness (`harness/cf-harness/tests/worker/command.rs`):

- The run of a pressed button changes a row, also after a restart of the server, and when the request first waits for its rule. A second press with the same words is a new command.
- The command is the whole text of the button, a text of another person that the button shows, or a text that the person typed. An edited text, a field that does not declare the button, and another person's press give none.
- One press is a command for one run, and only for a run that the press starts. A later run, the run after an answer, and a run of another instance after a later event get the text as background.
- `an_agent_cannot_press_a_control_for_its_person`: an agent gets no page. It signs what the person's page shows, and the server refuses it because its session received no such page. The same press from the person starts the run.

Unit tests cover the declaration and its errors in the compiler, the words of a control in the plan, the chain of a press and its limit in the store, the upgrade of the rule queue, and the roles that the harness gives.

The complete Rust suite and Clippy passed on 1f741eaa2f. After the last merge of main: @SHORT@.

## Updating a server and going back

The label of a stored text can hold the new claim, and the rule queue gets a column `presses`. The release with #11219 (e9e0837d5d) can read the claim, and it ignores the column. An automatic check used that release and this change in turn, on GitHub:

1. The release made a space, and read a space in which somebody had pressed a control.
2. This change continued with both. A change that waited for a rule kept its press.
3. The release continued with both again, and took the waiting change out of the queue.
4. This change continued once more, with another waiting change.

Nothing was lost or refused in any step. The general check with the previously deployed release passed in both directions too. Both ran on 1f741eaa2f, before the last merge of main.

## Size

The browser gets 194 more bytes with gzip (627,528 instead of 627,334).

🤖 Generated with [Claude Code](https://claude.com/claude-code)
