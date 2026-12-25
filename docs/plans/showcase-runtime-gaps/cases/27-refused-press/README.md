# A refused press takes the page away

The pattern of this case is private. The confirmer keeps it and runs the case on a handed-over commit. It holds a list of texts,
each with a list of the people who signed it. A press moves a person from one list to another.

`race.sh` opens the page as two people and turns both to sentence 3. It then stops the server's process, lets the first person
press "Sign other words" and the second "Agree to these words", and continues the process. Both presses then arrive together.
The first press moves the second person's words from one list to another. The server refuses the second press, which is right.

Result on `eaf2a5ecd3`, two of two runs: the second person's page is replaced by "This action is not allowed by the space's
policy. Pattern subscription refused". The server writes only `Refused event: … reason=evidence`.

The script uses a test server and helpers on the machine of the confirmer. Its steps are what matters.
