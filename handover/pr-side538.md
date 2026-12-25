## Summary

A space no longer takes a new plan in which the handler that receives the answer to a request has state or effects (SIDE-538).

The server runs this handler without the session that made the request. If the handler could act, an agent with limited access could make a request, and the handler of its answer would then act with all the access of its person.

No pattern can do this. Our compiler writes the handler itself for `fetch`, `agent` and requests from derived values, gives it no state and no effects, and no author can name another one. But a space also takes plans that somebody else publishes and that it verifies without compiling them again. The verifier checked only the type of the handler's argument.

## Which layer decides what

The verifier owns the question, because it is the boundary for plans that our compiler did not make. The check is in `admit_new`, the rules for a plan that enters a space. The compiler applies the same function to every plan that it makes.

**Refusal added:** one, for a new plan with such a handler (`InvalidBinding`). It carries out IDENT-14: the access of a session with a chain is limited by each link. **Refusals removed:** none.

A person notices nothing. A space that already has such a plan still opens, and the plan still runs there.

**Older servers and pages.** The compiler makes the same plans as before, so it cannot make one that the published browser module or an older server refuses. No plan that a space already has is refused. So this needs no file in `compiler/plan-changes`.

## Specification

EFFECT-88 is new, and EFFECT-18 refers to it.

## Tests

- `a_new_plan_has_no_receiver_with_state_or_effects`: a plan whose receiver has an effect and one whose receiver has state still verify, and neither is admitted as new.
- Every test that compiles a pattern checks that the compiler's own plans pass.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
