# Lobby test map

Run `cf test patterns/product/lobby`. The scenarios in `main.test.tsx` cover the
roster and policy assertions in `patterns-legacy/product/lobby/lobby.test.tsx`.

- `arrivals` covers selected and missing Home profiles, whitespace rejection,
  duplicate joins, two people with the same name, open removal, the public count
  and both participant projections. The matching Home profile supplies a name. A
  person without one can enter a fallback. Only the authenticated principal
  identifies a participant. External links and verified identity cells are
  outside this principal-based roster.
- `policy` covers locking down the lobby, denied changes, promotion, removing an
  admin and their role, preserving the last role across leave and rejoin,
  reopening and owner recovery. The native runner signs reviewed button presses
  and checks that direct calls without gesture evidence cannot change the policy
  or add or remove roles.
- `bootstrap` checks a writer taking responsibility, demotion, a departed
  administrator, a nonparticipant, and an outsider with no access to the lobby.
  An owner can reopen an unattended lobby even without joining.

The browser's layout and the Home profile resolver need a mounted space. The
native tests supply the Home binding explicitly.
