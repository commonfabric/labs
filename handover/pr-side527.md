## Summary

A call from one space into another now keeps the limits of the session that made it, also if that session has ended or the server has restarted before the call runs. Until now such a call was refused as `unavailable`.

This closes SIDE-527. It is built on #11482.

## What was wrong

A call waits if the other space can't take it at once. The server recorded that the session had limits, but not which. It took them from the open session. If an agent disconnected, or the server restarted, before the call ran, the call was refused, although the same call by the person's own session ran.

## What changes

- The limits of the session are stored with the waiting call, in the form of #11482, and removed with the call.
- If the session has ended, the call runs with these limits and with the access that the person has at that time.
- A call of an agent whose delegation has expired or was revoked in the meantime is refused, now with the reason `session` instead of `unavailable`. A reply that comes from the log says `policy`, because the log does not store the newer reasons yet (`ReasonClass::recorded`). If the server cannot tell whether it was revoked, the call waits, with the pauses of #11482. This is the rule of #11482.
- A session of the person that can also read as somebody else (IDENT-24) cannot do so once it has ended. Its call then runs with the person's own access.

**Which layer decides.** The kernel: IDENT-14, IDENT-20, XSPACE-70. One refusal goes away and none is added.

## What a person notices

What an agent started in another space also happens if the agent has disconnected in the meantime.

## Stores from before this change, and a rollback

A call that waits during the update has no stored limits and is refused as `unavailable`, as after every restart until now. The previous server ignores the new table `outgoing_limits` and refuses such a call in the same way. It can leave a row behind, which no other call can use, because the numbers of calls are never used again.

## Tests

- `a_waiting_call_by_an_agent_keeps_its_limits_after_a_restart`: the call runs if the agent's grant covers both spaces, and is refused if it covers only the calling one, or if the delegation was revoked before the restart.

@TESTS@

🤖 Generated with [Claude Code](https://claude.com/claude-code)
