## Summary

If a session with limits, for example an agent's, asks a model something, what the answer starts now has the same limits. Until now it ran with everything the person may do.

This closes SIDE-122, takes over #11154, and carries out change 9.3a of `docs/plans/runtime-layers/09-other-spaces.md`, except for one case that the plan names. It is built on #11150 and on #11168 and merges after them.

## What was wrong

The server remembered only the person for whom a request waits. The answer can make events due, for example an `agent()` call, or a call with a key for each user. They ran with the person's full access and recorded no delegate. So they could do what the agent may not, for example write in a space that its grant does not cover or with a role that it does not have. They also ran after the person had withdrawn the agent's access, and nobody could see later that an agent had caused them.

If the limited session had ended before such an event ran, the event didn't run at all, because the server knew only the session's number and not its limits.

## What changes

- The server stores the limits of a session with the work that they apply to: the spaces, the role, the verbs, the bound on reads, and which delegations it had, with their end. It stores no key and no signature, so nobody can open a session with them.
- A waiting request, a waiting event and a waiting rule each keep these limits, in the same database. They are written in the transaction of the commit or before it, so a failed commit can leave a record too many, and never one too few. They hold for the answer, for a retry, after the session has ended, after a restart, and where a space is restored or moved.
- The stored form has a version. A server that cannot read it runs nothing with these limits. It never uses the person's full access instead. The value of the answer stays, and the next act of the person evaluates the follow-up events again, as every act does. If that act comes from a session with all of the person's access, the events run with it.
- A request keeps the limits also if a handler made it, a merge of a branch made it, a view of a limited session made it, or the answer to an earlier request led to it.
- **A withdrawn delegation stops what waits.** Work of a delegate, such as an agent, is refused with the reason `session` once its delegation has expired or was revoked. If the server cannot tell whether it was revoked, the work waits. The server looks again after 30 seconds, 1, 2 and 4 minutes, and then every 10 minutes. When the space of the person who delegated is created on this server or moved to it, the server looks at once and starts again with the short pauses. A lookup reads the server's own records. It sends nothing over the network, opens no space that waits, and evaluates no rule. The rules run again when there is an answer. The wait ends at the latest when the delegation expires, by default after at most 30 days. What runs as the creator of an instance does not wait. The check is in one place (`Verified::kept_withdrawn`). Berni has been asked whether such work should finish instead.
- **A person's own device has no such limits.** What it started goes on after the tab has closed, after the device was unlinked, and after its link has expired. The same holds for a session that can also read as somebody else, but the work cannot.
- After an answer the server deletes the record of who waited for it, and the limits that nothing names any more. What a failed commit or a stopped server leaves goes when the space opens next.
- The bound on reads applies as in the session itself: where somebody receives a value (IDENT-14). A handler can still move the person's private text between the person's own rows. The label stays with the text, and the agent does not see it.
- The person's own role is checked when the work runs. If the person has lost access by then, the work stops there.
- What runs names the delegate, so a person can see later that an agent caused the change.

**Which layer decides.** The kernel: the limits of a delegation belong to the session's access (IDENT-14, IDENT-20, VIEW-90). That accepted work goes on after a session has ended follows Berni's answer of December 25 to question 9 of the decisions page. No refusal is added. The refusal of #11168 for a call whose session has ended goes away, except where a delegation was withdrawn.

## What a person notices

- What an agent started goes on after the agent has disconnected, until the person withdraws its access.
- What a person started in a tab goes on after they close it.
- A step after an answer can no longer do what the agent itself may not do.

## Stores from before this change

- A request that waits during the update names only the person. What its answer starts runs once as before, with the person's access.
- A waiting event or rule of a limited session names the number of that session. Its limits are unknown after the restart, so it doesn't run, as after every restart until now.

**After a rollback.** The previous server ignores the new tables and columns. A waiting rule and a waiting request name limits that it takes for a session that isn't open, or for a person without a role, so it doesn't run what waits. A waiting event was already marked as one of a limited session, and after a start it isn't run either. In a space where everybody may write, an event for each user can run for the unknown person. It has nobody's personal access, and nobody sees what it writes for its user. If a person acts on the previous server while a rule waits, that server replaces the writer and leaves the limits of the one before. This server then sees that the limits have another name and does not use them. I checked the previous server by reading the published version 430e8f536f. The test with the previous deployment, there and back, is ordered.

## Not covered

Both are on `main` today.

- SIDE-527: a call from one space to another still fails if its session ends, or the server restarts, before the call runs. That is the next pull request.
- SIDE-539: If a person writes on a branch in a session that covers only some spaces, roles or verbs, and somebody else merges the branch, what the answer to its requests starts has the person's full access. The record of a branch names a delegate, but no other limits.

## Tests

- `what_follows_an_answer_keeps_the_limits_of_the_session_that_asked`, with the session open, with the session ended, after a restart, after the person was removed from the space, with limits that the server cannot read, and where the person asks the same.
- `a_waiting_rule_runs_with_the_limits_of_a_session_that_has_ended`
- `the_limits_of_a_session_outlast_it`, also through the queue of rules, after an earlier server has replaced the writer, and for an unknown version
- `work_ends_with_the_delegation_and_not_with_the_link_of_a_device`
- `opening_a_space_forgets_who_waited_for_an_answer`
- `a_rule_of_a_creator_does_not_wait_for_word_about_a_delegate`
- `the_server_asks_ever_less_often_about_a_delegation`
- `a_run_starts_after_its_space_has_parked_without_word_about_a_delegate`

From #11154, with changed expectations where a session has ended:

- `an_answer_starts_an_agent_within_the_limits_of_the_session`: with the session open, ended, after a restart, with the delegation revoked, and while nobody can say whether it was
- `a_request_keeps_the_limits_of_the_session_that_made_it`: a handler, a handler on a branch, a merge, and a view
- `an_answer_works_for_the_first_who_may_write`

Tests of #11168 that change: `a_held_run_of_an_agent_starts_after_its_session_has_ended` expected a refusal before. `a_held_run_of_an_agent_is_refused_after_its_delegation_was_revoked` is new. The two tests for events that a commit left use a revoked delegation now.

@TESTS@

🤖 Generated with [Claude Code](https://claude.com/claude-code)
