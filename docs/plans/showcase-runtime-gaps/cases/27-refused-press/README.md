# A refused press takes the page away

`main.tsx` is an older version of One Paragraph without its list of 18 fixed places (see item 28). Install it with a binding
`neighbors` that lists the people who may sign, and call `open` once as the owner.

`race.sh` opens the page as two people and turns both to sentence 3. It then stops the server's process, lets the first person
press "Sign other words" and the second "Agree to these words", and continues the process. Both presses then arrive together.
The first press moves the second person's words from one list to another. The server refuses the second press, which is right.

Result on `eaf2a5ecd3`, two of two runs: the second person's page is replaced by "This action is not allowed by the space's
policy. Pattern subscription refused". The server writes only `Refused event: … reason=evidence`.

The script uses a test server and helpers on the machine of the confirmer. Its steps are what matters.
