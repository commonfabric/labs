# Runtime layers

This document says which part of the runtime decides what, which statements
always hold, and how to change the runtime without breaking them. Read it before
you add, move or remove a check, a refusal, an error reason or a label rule, and
before you write code that behaves differently for another space, another
server, an agent or one particular pattern.

The Contextual Flow Control (CFC) specification defines what labels mean. This
document says where in the runtime each question is decided. The code does not
follow it everywhere yet. [Bring the runtime in line with its
layers](../plans/runtime-layers/README.md) lists the known differences and the
order in which to repair them. Do not implement one statement of this document
alone if the plan lists a step before it. Where a runtime specification under
`docs/specs/` disagrees with this document, the specification needs the fix.

## What protects people

People run programs that they have not read, over their own data, and combine
the results. Two mechanisms make that safe:

- **Labels.** Every value carries who may read it and who or what made it.
  Whatever is computed from the value carries the same limits.
- **Trusted UI.** A pattern declares what a control does, which values it
  releases and to whom. When a person presses the control, the runtime records
  what they saw and what they did. The record is evidence that they meant it.
  Words with which the person asked for the act are evidence too. Trusted UI is
  about acts. It does not limit what a component may draw.

Nothing else protects people from programs. Where a check uses neither a label
nor such evidence, it is one of the supporting checks listed under [The
checks](#the-checks), a limit that keeps the service running, or a mistake.

The runtime fails in two ways. It can show a value to somebody who may not read
it. It can also stop somebody from doing what their data allows. Both are bugs.

In short:

1. A label says who may read a value and who made it. It stays with the value
   everywhere.
2. Only the kernel compares a label with a recipient, and only where somebody
   receives the value. Only the kernel decides whether a write has what the
   field asks for.
3. A limit is lifted only by a release that somebody declared and that has the
   evidence it asks for.
4. Evidence is a press on a control that the person could see, a command that
   they gave, or an instruction that they left standing.
5. Untrusted code has no other way out.
6. Storage, spaces, servers and sessions move values and say who is asking. They
   decide one thing more: a space answers only the people who have a role in it.
7. No pattern, server, operator or kind of session has rules of its own. An
   agent cannot press, so it gives other evidence.
8. A withheld value withholds only itself, and a refusal says its true reason.
9. A refusal that the first six do not require is a bug, as a leak is. A fault,
   an unreachable server, an ended session and a stated limit on cost refuse
   nobody in particular, and have reasons of their own.

## The layers

Patterns are untrusted programs. The runtime does four jobs for them.

| Layer | Its job | It may refuse because | It never |
| --- | --- | --- | --- |
| **Patterns**: everything a person sees, Home and approvals included | Declare fields, labels, controls and releases | whatever the pattern says, in its own words | has a privilege that another pattern cannot have |
| **Infrastructure**: storage, spaces, servers, sessions, transport, files, queues | Say who is asking and which spaces they belong to. Store values and move them with their labels | the person has no role in the space, the session ended, nothing is there, a server is unreachable, two writes conflict, a stated limit is reached | uses a label to decide something, or treats another space or server as less trusted |
| **Engine and compiler** | Compute results and their labels. The compiler applies the same rules early, to help the author | the pattern failed, or a write would be refused for every person on every path | decides who may have a value, has a case for one consumer, or has a rule in the compiler that the engine and the kernel do not have |
| **Kernel**: `runtime/core/kernel/` | Decide whether this recipient may have this value, and whether this write has what the field asks for | a label or a missing piece of evidence, which it names | knows a particular pattern, server, component or service |
| **Edges**: the shell, native apps, page rendering, the command line, the agent harness, requests to the outside | Say who receives a value. Draw what patterns declare. Report what a person did | nothing of its own: it asks the kernel | adds a rule about who may read what, draws a decision that belongs to a pattern, or names a pattern |

## The checks

These checks protect people. The list is complete.

1. **Who is asking.** The signature and the delegation of a session are valid,
   and each event is accepted once. A delegation can cover fewer spaces, a lower
   role, fewer verbs or a limit on what may be read. The runtime applies that
   scope in one place, where it computes the session's access, and computes the
   access again when the delegation changes. A profile is a person of its own
   here. The server that stores a space says who its members are and in which
   role. The other checks use these facts.
2. **May this recipient have this value.** The kernel decides from the value's
   label when a value is delivered to a person or an agent, and when it leaves
   for an address outside. A service that the deployment provides, such as a
   model, may receive a value unless the value's label asks for a guarantee that
   the service does not state. A service whose data others can see, for example
   an API that publishes posts, counts as everyone. So does every other outside
   address, and a log or an error report that an operator reads. A label's own
   rule or a release can still admit such an address (statement 5).
3. **May this value be written here.** The kernel decides from the value's label
   and from the readers, writers and evidence that the field declares. A field
   that declares no writers can be written by the writers of its space. The
   check belongs to each stored write, not to a handler as a whole. Anybody who
   was shown a page may run its handlers, unless the author declares a role for
   the handler. Writing a `PerSession` value needs no role, and writing one's
   own `PerUser` value needs only the role `reader`.
4. **Did a person ask for this.** The record of a press names the instance and
   the version of the plan, and matches what the control displayed. A press on a
   control that was covered or invisible gives no record. For an agent, the
   record names the act and the words that asked for it (statement 9). A record
   authorizes one act, once.
5. **Is there another way out.** Untrusted code runs where it can send nothing
   except through checks 2 and 3. The plan verifier, the sandbox of a guest
   frame or a tool, and the rule that images come from stored files belong here.
   An address that a page loads or that a person follows is a send to that
   address. Where a browser cannot close a way out, that is an open problem with
   a repair of its own, and no reason to withhold data from a component.

These are not in the list: whether an operation crosses a space or a server, who
drew a control, a list of allowed plans, a pattern's name, and whether the
session is an agent, a device or a tab.

If you find a leak that needs another kind of check, change this list first,
with a test that shows the leak, or the act without evidence, between two people
in one space. Timing and counters are open problems in the CFC specification
(§14.3). Do not add a check for them here.

## What always holds

### Data

**1. The kernel decides, and it decides where somebody receives the value.**
Other code does not compare readers, roles or labels to decide who gets a value.
Moving, storing, linking and passing as an argument show the value to nobody,
because the label is still there when somebody reads. Reading from a cache or a
copy is receiving. A decision stands until a fact that it used changes: a
membership, a grant, a delegation or a time. If the kernel cannot express a
question, extend the kernel and the CFC specification.

**2. A label goes wherever its value goes.** This includes variables, lists,
conditions, event arguments, references, files, prompts, other spaces and other
servers. If a format has no place for the label, add the place.

- *Passing on* keeps the value's whole label, including who wrote it, and adds
  the limits of what chose the value: `map`, `filter`, sorting, a condition that
  yields one of its branches, `min`, `max` and `distinct`, a field access, a
  reference, a copy.
- *Computing* joins the limits of everything that the result depends on. This
  includes which rows a list has, how many and in which order (CFC §8.9.2,
  §8.17.6). The result keeps only the evidence that every input has, as CFC
  defines. It does not gain the name of somebody who did not act. Removing white
  space at the ends of a text is the exception: the text still names who wrote it.
- *What decides whether or where something is written* has to be readable by
  everybody who may read that place. Otherwise the engine refuses the write, and
  does so on every branch alike, because it knows this from the plan. A label
  added to the place would not help: that the label changed shows that the write
  happened (CFC §14.3.5). The same holds for a value whose size or cost could
  make the event fail, and for the reason why the person may write there, for
  example because they are on a private list. The author either declares a
  release of the decision (statement 5), or stores the result in a field whose
  readers may know it. Somebody who is on such a list can release that they are
  on it.
- *Only the runtime attaches a label or evidence.* JSON that a pattern wrote is
  data, even if it describes a label. The session of a person states the limits
  of an event argument, as they were delivered to it. The server decides who
  wrote the argument and whether a person pressed. A session that states fewer
  limits gains only what its person could do by typing the value again. The
  session of an agent states the limits of the whole conversation, except for a
  value that the agent releases (statement 9). What a guest frame or a tool
  returns has the limits of everything that it was given, no author and no
  press.
- *Text that a person types* is written by that person and has no limit of its
  own. It takes the limit of the field that stores it. If that limit names "the
  person who stores it", the person is fixed at that moment, and does not become
  whoever reads. In a list with such a limit, the row keeps the readers that it
  got when it was added. What is written into it later has the same readers, and
  a field can limit them further. A text that a click passes along keeps its
  author, and so does a copy.

**3. A value is withheld by itself, and nothing else is.** When a person may not
read one value, or one value is unavailable, the page says so in its place. The
rest of the page, the list and the event continue. A row that a person may not
know about is a different case: the pattern declares whether such rows are left
out (CFC §8.17.2). The declaration stands once, on the collection. Without it,
the place of the list says that it is not shown, and the rest of the page stays.
A total never leaves rows out by itself. The same rule holds for what an agent
reads: in the result of a tool, each row and each field keeps its own label.

A field that declares no readers stores a value whatever limits it has, and the
value keeps them. A field that declares its readers refuses a value that they
may not read, unless a declared release covers it. The declaration hides the
value, and not whether there is one: whoever may know the row sees the default
or "No note yet" until somebody stores a value. So what decides that one appears
has to be something that all of them may read. A value that is cleared for a
reason that somebody may not read stays "not shown" to them.

**4. The place of a value adds one condition: its reader has a role in that
space.** The label decides everything else.

- *Spaces.* A space answers only the people who have a role in it, whatever a
  label says. The server that stores the space checks this where it computes the
  access of a session (check 1). Everybody else gets the answer of a space that
  does not exist, except for an invitation, a verb that anyone may send to and a
  publication for everyone. An entry in the member list can name a group, which
  is looked up and not copied ([plan 16](../plans/runtime-layers/16-groups.md)).
  That a reader needs a role here is not part of a value's label. So somebody
  who copied a private note of their own to another space still reads the copy
  after leaving this one. While the plans are carried out, a copy that a call
  made is an exception: from change 2.4 until change 3.6 it closes.
  A field that declares no readers can be read by the members of its space. A
  value from such a field carries that limit like any other, also in another
  space and on another server. "Everyone" is a declared label, and it differs
  from no declaration. Whether a person is a member is looked up when they read.
  An answer from another server holds for a stated time. Without a valid answer
  the value is unavailable, never readable. A space has no other meaning for
  privacy. `owner` is a role like the others: a declaration can ask for it, and
  it gives no right over data that no declaration states. Patterns manage who
  belongs to a space, usually the pattern at its root. The runtime stores the
  entries. It checks a change of them like other writes, by role and evidence,
  and has no rule of its own about who belongs to a space.
- *Servers* are peers. The same program, people and labels give the same result
  within one instance, between two spaces and between two servers. Distance can
  add waiting and "unavailable". Whether to connect to a server is decided for
  the whole server. A label may ask for a guarantee that a server states.
  Nothing else distinguishes servers.
- *`PerUser` and `PerSession`* give each person or each tab a value of their
  own. They make nothing private, and often that is the purpose. A handler
  copies something that every member of the space may read into a `PerUser`
  field, the person changes it in a view of their own, and another handler
  writes it back for the members. No release is needed, because the value has
  kept its readers. Private data is private because of its label.
- *Home*, the space of a person's identity, has one reader by convention. Its
  pattern offers no way to add another, and what a person shares goes into a
  space of its own. The runtime has no case for it.

### People and evidence

**5. A release is declared, never automatic.** The forms are:

- *An act of the person.* The pattern declares which values a control releases
  and which field receives them. The press releases those values, as they were
  displayed, to the readers of that field, once. If the control appears only
  when such a value is there, the press also releases that it appeared. No
  second question follows. Other evidence that statement 9 accepts releases what
  it names in the same way.
- *A rule in the value's own label* releases the limit that carries the rule to
  the recipient that the rule names, for example a token to the service that
  issued it. A limit that the value has from another source stays.
- *A grant* releases a value until somebody withdraws it.
- *Following a link* sends its address to where it leads. An address that not
  everyone may read opens in three cases: a person wrote it and nothing changed
  it on the way, the page shows the whole address with the link, or a rule
  covers how it was made (CFC §13.13). Following a link also releases that the
  link was there.

A release lifts only the limits that this person may lift. When several people
hold a value, its label says whether one of them is enough. Nothing in the event
and nothing that the handler computes changes the audience. A pattern that
nobody has reviewed can release with one press.

**6. Patterns declare trusted UI, and no pattern is special.** The runtime
verifies what a control displayed and that a person pressed it. It does not
matter which pattern drew the control, or whether that pattern is embedded in
another one: the evidence names the instance that drew it. Such a press can
release data, start an agent, invite a member or send a message, if the person
has the role that the act needs. The act is exactly what the control displayed:
the person and the role invited, the text of the command, the message and its
recipient.

The runtime and the shell do not recognize a pattern by its name, hash, lineage
or fields. Data may name code: a field names the handlers that may write it, a
label may ask for a particular surface, and evidence names the plan that drew
the control.

The program that draws the page or reads the command line is trusted to draw
what the pattern declared and to report what the person did. A native app may
wrap a pattern and use its verbs.

**7. Integrity says who or what made a value. The consumer gives it a role.**
"Ana wrote this" stays true in every list that shows it. It does not make the
text an order to an agent. The agent harness receives values as references with
their labels. It gives each text its role in the prompt from the label alone: a
command only with the evidence that CFC requires for a command, data otherwise.
No code upstream removes evidence because somebody could misread it.

**8. Behind every session is a person.** A device, a tab and a session only show
which person is acting. An agent acts for a person, with that person's access as
the delegation narrows it. There is one difference: its events carry no press,
and what they write is marked as written for the person. Two things refuse such
an event: a field whose declaration asks for a press by name, and an act of
statement 9 that nobody asked for. Every other control, for example "Archive",
works for the agent as in the person's own session.

An event that nobody sent, such as one from a rule or a clock, carries no press
either and names no author. It runs with the access of the person who created
the instance, and for a value that each person has of their own, of that person.
A run of an agent has the access of the person whose event led to it. If it
carries out a standing instruction (statement 9), it has the access of the
person who gave that.

**9. Ask a person only what they can judge, once, and only where it matters.**
Work inside the fabric that shows nothing to anybody new needs no permission.
Some acts need evidence that the person means them: an act that changes
something outside, releases a value, gives somebody else access or takes it from
them, deletes a space, or leaves a standing instruction. For each of them, one
of these is enough:

- *A press* on a control that shows the act. It can name a later time, as "Send
  tomorrow at nine" does.
- *A command*: the person's own words that ask for the act, typed or confirmed
  with a press. "Mail Bob my note about Dana" is enough to send the note. The
  agent decides which act the words ask for. It states the act and the words,
  and the runtime records both, so that the person can see why it happened.
- *A standing instruction* that the person gave and can take back.

If none of them asks for the act, the agent prepares it and the person presses
once. Evidence for one act covers no other act. A question that shows an
identifier or JSON is not evidence of anything.

The runtime believes what an agent's session states about the words, because the
person chose the program when they signed its delegation. This is weaker than a
press: a text that the agent read can mislead it. For now an agent may also
release a value that it read if it states the reason. If it read something
private, it needs such a reason too before it creates, renames or removes
something that people see who may not read what it read. An agent that `agent()`
starts states only a command that its harness verified.

How strong the evidence has to be belongs to the kind of act. It stands in one
place, and is the same for every pattern, component and agent. Later the person
decides it for each kind of act. Do not add a rule for one act anywhere else.

Opening a space to a group gives access, so it needs evidence. A later change of
the group's list needs only what the list declares. Somebody who got into a
space through a group can release that they are in the group, so that they can
write there. That is a release, and it needs evidence like any other.

Every other act needs none, because whoever may call it may do it. This includes
accepting an invitation to a space, leaving a space, withdrawing an invitation,
installing a pattern and following its updates.

### The system

**10. Operators provide infrastructure.** They configure addresses, credentials,
limits and the services of the deployment, and state what each service
guarantees. They do not list readers, plan hashes or trusted patterns. They
cannot see people's data, so nothing waits for an operator to review it. A limit
on cost counts for the one who pays, states its number and when it ends, and
counts what an agent does on a person's words as that person's. Work that runs
while nobody is acting has a smaller limit of its own, so that it never uses up
what people need.

**11. A refusal gives its true reason, and refusing is not the safe default.**
"Not allowed" comes only from checks 1 to 4. Everything else says what it is. A
reason is a value too. It has the label of what decided it, and a person who may
not read it gets "not found". What was refused does not happen later by itself.
Something that will still happen is not a refusal: it says that it waits, and
for what.

**12. Patterns compose without extra rules.** What works in a pattern alone
works when the pattern is embedded, called, or used from another space or
server. That includes several calls in one handler, several new instances from
one event, a call together with a write, a call from a rule, a reference or a
file as an argument, and a verb that has effects. Embedding is a reference in
the template, and the templates are combined. Each person sees what they may
read, and the author does not have to know where the other instance is.

An operation has one implementation. If the runtime chooses between two by a
property of the program or the session, the two differ somewhere, and a person
meets the difference. Do not add a condition to such a choice. Repair the
implementation that is to remain.

## What a refusal may say

| Reason | When | What the person reads, for example |
| --- | --- | --- |
| Label | Check 2 or 3 failed because of readers or declared writers | "This list shows prices to Family, and only you may read this one." In a page, in place of one value: "Not shown to you." |
| Evidence | Check 3 or 4 failed because of evidence | "The page changed while you pressed. Look again and press once more." |
| Role | The person lacks the role that the act needs | "Only an owner can do this." |
| Session | The session or the delegation ended | "You were signed out. Sign in to continue." |
| Not found | Nothing is there, or the person may not know that something is | "This page does not exist, or you cannot open it." |
| Unavailable | A server cannot be reached, or data is on its way | "Waiting for the bakery's server." |
| Conflict | Somebody else changed or is using the same thing | Nothing. The runtime tries again. |
| Limit | A stated number was reached | "Lists can hold 10,000 items." |
| Not supported yet | The infrastructure for the act is not built | "Calls to a pattern on another server do not work yet." |
| Pattern | The pattern refused or failed | The pattern's own words: "Enter a title." |
| Fault | The server failed | "Something went wrong on this server." |

Choose in this order. If the person may not know that the thing exists, say "not
found". If its label keeps it from them, say that. If waiting can change the
result, say "unavailable" and what the runtime is waiting for. Do not use "not
found" for a missing role on something that the person can see, and never use
"unavailable" for something that waiting cannot change. When one part calls
another, the reason of the inner part reaches the person unchanged, if they may
read it.

Two of these reasons can also describe work that is not over (statement 11):

- *Conflict.* The runtime tries again before it answers. The person was not told
  that the act failed, so nothing has to be said while it tries. If it gives up,
  the act is refused and does not run later.
- *Unavailable.* A page that waits for data says so and shows the data when it
  arrives. An act that the runtime keeps and will still carry out says that it
  waits, and for what. An act that ended with this reason is refused: the person
  can repeat it, and the runtime does not.

## Reasons for a restriction that do not hold

These thoughts usually come before a restriction that has to be removed later.

- **"The value leaves its space or its server."** Its label goes with it, and
  decides there as it does here.
- **"The other server might not apply the label."** That is a question about the
  whole server. A check on one operation does not settle it.
- **"The field that receives it declares no readers."** The value keeps its own
  limits in that field.
- **"That it happened reveals something."** The engine already refuses a write
  if its readers may not read what decided about it. A private value elsewhere
  in the same event does not matter.
- **"The field is `PerUser`, so what it holds is private."** The scope says
  whose copy it is. The value has the readers that it had before.
- **"An agent is asking, not the person."** The agent has the access that the
  person gave it, and what it writes says so. For most acts nothing is missing.
  For the rest, the person's words are enough.
- **"The text could be an instruction to an agent."** The harness gives text its
  role from the label. Text without the evidence for a command is data.
- **"Nobody reviewed this pattern, and it declares its own trusted control."**
  The person sees what the control shows. The press releases that, and only from
  the limits that this person may lift.
- **"The author of the calling pattern could misuse the person's access."** The
  called space checks the role of the person who acts, as it does when they call
  the verb there directly. The author gains nothing.
- **"The component or the frame could pass the value on."** What comes out has
  the limits of what went in.
- **"The person could press without thinking."** They press a second question
  the same way.
- **"An operator should allow this first."** An operator cannot see the data and
  cannot judge the case. The label can state what the data needs.
- **"This is not decided yet, and refusing is safe."** A refusal breaks a use,
  and later work builds on it as if it were a rule.

A new refusal because of a label or evidence needs the CFC section that requires
it, and a test that fails without it: a person reads a value that its label
forbids, or acts without the evidence that is asked for, between two people in
one space. A new refusal that keeps the service running needs the resource that
it protects and a number. For both, the pull request says what people can no
longer do.

While a question is open, the behavior that labels already give stays. Describe
the question to the owner as two outcomes that a person would notice, not as a
choice between mechanisms.

## How to make a change

### Before you write code

1. **Describe what a person wanted to do, and what happened instead.** One
   sentence each, without identifiers.
2. **Find the question that was decided wrongly, and the layer that decides
   it.** Use the table of layers and [Where things
   belong](#where-things-belong). Often the symptom appears in one layer and the
   cause is in another.
3. **Test your idea against these four questions.**
   - *One space.* Would the same rule make sense between two instances in one
     space? If not, leave it out.
   - *Own session.* Would you refuse the same act if the person did it in their
     own session? If not, do not refuse it for their agent, tab or device. The
     exception is an act that needs evidence.
   - *Any other.* Does the rule still make sense with another pattern,
     component, consumer or service? If it names one, it is in the wrong layer.
   - *Remove it.* Without this check, who reads a value that its label forbids?
     Or which act happens without the evidence that is asked for, or which value
     names an author who did not write it? If you cannot name the person and the
     value or the act, remove the check.
4. **Look for the mechanism that already admits the act**: a declared release, a
   trusted control, a role, a delegation, or a field that declares who may write
   it. Use it, or repair it.

### The change itself

5. **Repair the layer that owns the question, for every case at once.** Do not
   add a case for the example in the bug report.
6. **Remove what compensated for the bug in the same pull request, and not
   earlier.** Search for checks, lists, settings and special types that exist
   because of it. One that prevents a leak stays until the cause is repaired.
7. **If the change adds a mechanism beside labels and trusted UI, stop and
   return to step 2.** If the correct repair needs much new code for a rare
   case, leave the behavior as it is, and tell the owner what the case is and
   what a person notices. A rare case is no reason to add a refusal.
8. **If infrastructure is missing, build it.** Until it is built, return "not
   supported yet" and name the item in the plan that builds it. Changing only
   the reason of a refusal does not repair it. If the act works in one of the
   five places of step 10, the gap in the other places is a bug, and no reason
   to add a rule here or in a specification.

### Tests and the pull request

9. **Test that the useful act works, and that the wrong person still sees
   nothing.** One test without the other proves little.
10. **Run the same test in five places**: within one instance, between two
    instances in one space, between two spaces on one node, between two nodes
    of one deployment, and between two servers. Write it once, with `places` in
    `runtime/core/server/tests/support/places.rs`. Expect the same result
    everywhere, except that a part that cannot be reached reads "unavailable".
    Record each temporary difference with the change that will remove it,
    as in [the list of failures](../plans/runtime-layers/09-other-spaces.md#today).
    Add a run in which an agent acts for the person.
11. **Say in the description** which layer owns the question, which refusals the
    change adds and removes, and what a person notices.

### Keep it fast

- Decide for each pair of label and recipient, not for each value or at each
  step in between.
- Do work in proportion to the rows that changed.
- Do not evaluate a view a second time to verify the first result. Use a test.
- If the browser and the server both have to decide, both run the kernel. Do not
  write the rule twice.

## Where things belong

| You want to | Do it here | Not here |
| --- | --- | --- |
| Keep a value from somebody | The label that the pattern declares, or the label of the source | A route, a compiler rule, a component's property list, the shell |
| Show who can read a value, or who wrote it | A component that draws what the value's label says | A component that hides values with other labels, or a name copied into another field |
| Let a person share something they see | A declared release on a trusted control | A grant in configuration, a dialog in the shell |
| Let sharing be taken back | A grant that the kernel reads | A copy that is deleted later |
| Keep a draft from other members | A label | `PerUser` |
| Give each person their own selection, filter or draft of something shared | `PerUser` or `PerSession`, without a label | A label, which then needs a release |
| Say who may change a field | The field's declared writers and evidence | A check on the handler as a whole |
| Keep an agent from obeying a mail | The harness, which gives text its role from the label | `map`, conditions, or a rule in the compiler |
| Let a button start an agent | A trusted control that shows the command | A list of surfaces in the harness configuration |
| Make an agent's result readable for certain people | The caller states a limit for the result. Without one, the result carries the limits of what the run read | The harness configuration, a list of what may be read |
| Require a model service that stores nothing | The label on the data asks for the guarantee, and the service's entry states it | A list of spaces or patterns for each service |
| Limit cost or load | A stated limit in infrastructure | Anything that says "policy" |
| Make something work on another server | Infrastructure that passes it along | A rule about what may cross |
| Show another pattern inside yours | A reference in the template | A separate mount with rules of its own |
| Ask a person to approve something that they did not ask for | The pattern that the act belongs to, with a trusted control that shows the finished act. An agent prepares the act there and gives its person a reference | The shell, a permission prompt, a list of proposals |
| Say who belongs to a space, and in which role | The pattern at the root of the space, with the verbs of the space | A dialog in the shell, a rule in the runtime |
| Ask for more evidence before some kind of act | The one place that states what each kind of act needs | A handler, a component, the harness |
| Decide who reads a pattern's source | The label on the source, as for any value | The kind of session, a review step |
| Tell an author about a mistake early | The compiler, with the kernel's own decision and the source line | A rule that only the compiler has |
| Get rid of what a person removed | Storage, which deletes the rows, then the history after the history window, and the backups after a stated time of their own | A mark that hides rows and that nothing deletes later |
| Hide that something exists | The label on its existence, and the reason "not found" | A different error for each case |
| Give Home a capability | A capability that every pattern has | Its hash or lineage in the runtime or the shell |

## Worked examples

**A photo from Home cannot be attached to a post in a group.** The bytes are
stored in the first space, and the write is refused as a policy. *Right:* "Post"
declares that it releases the photo to the group, and the press is the evidence.
Infrastructure makes the bytes available where the post is stored. *Wrong:*
giving the copy the group's label because it was stored there, a better error
message, a special type for files from elsewhere, or a dialog that asks whether
to copy.

**A private note is blank inside a card component.** The renderer withheld it,
because a press on the card could carry the note into an event, and events had
no place for a label. The cause is in the engine: a label got lost. *Right:*
event arguments carry labels, and the same pull request removes the list of
properties that may show private text. *Wrong:* a longer list, or removing the
list first.

**A shopping page for four people has a total, and one item has a private
price.** The three others get no page at all. *Right:* they see the page, the
list and the other items. The author chooses what the total means: a total over
the items that each person can read, which everybody gets, or one total over all
items, which is withheld from those who cannot read every price. *Wrong:*
refusing to store the private price, or refusing the page.
