# Compiler and plan

Module 03 of [the runtime](README.md). It says how pattern
source becomes a plan: the compiler's stages, every section of a plan, the
representation of function bodies, how a plan is identified, what the
compiler reports, and how the compiler is run over the existing patterns.
Review it with knowledge of compilers, of Rust, and of TypeScript's syntax
and types.

## Scope

The compiler is a Rust crate, `compiler`, in the workspace at
`runtime/core/`, beside the core and outside it (CORE-106). It is not
trusted (D16). What it accepts is defined by
[Pattern language](02-pattern-language.md). What it emits is checked, before
anything runs it, by the plan verifier in
[Core execution](04-core-execution.md), which also defines the meaning of
the function representation through the reference interpreter. This module
defines the format the two agree on.

What a relation, a reference, and an instance are is in
[Data model](05-data-model.md). What each operator means and how a query is
reordered is in [Queries, views, and rules](07-queries-views-and-rules.md).
What a policy means is in [Labels and policy](08-labels-and-policy.md). What
a template means on screen is in
[Client and rendering](09-client-and-rendering.md).

## Design

### Stages

The compiler takes a _bundle_, which is a pattern's modules and its _lock_
(PLAN-91), and emits the pattern's plan, the plan of each sub-pattern the
modules declare, and a list of diagnostics.

| Stage | What it does | What it can report |
| --- | --- | --- |
| 1. Parse and type | Parses each module, resolves every name to its declaration, and gives every expression a type by [the language's typing rules](02-pattern-language.md#types-and-inference) | Syntax errors, names that do not resolve, and type errors |
| 2. Check | Walks every executable body and every declaration, and tests each construct against the language | Every construct outside the language, with its location and a typed rewrite |
| 3. Resolve | Resolves every call and every special function by the declarations stage 1 found, closes the call graph, converts closures to functions with explicit captures, and infers each function's effects through its helpers | Unresolved calls, captures that change, effects where none are allowed |
| 4. Lower | Turns declarations into relations and policies, derived values into operators, bodies into the function representation, and JSX into templates | Shapes that have no operator are lowered to the recomputing form, with a cost notice |
| 5. Derive | Computes each function's declared reads, writes, and effects, each view's inputs, each element's identity, each label derivation, and the static verdict of each sink site | Untraceable identities, and flows the declarations forbid, each with the reads that cause it |
| 6. Emit | Encodes the plan canonically and computes its hash | Nothing |

- **PLAN-1.** A stage that reports an error emits no plan. There is no
  partial plan, no plan with a part left out, and no mode that loads a plan
  with errors.
- **PLAN-2.** The compiler reads a pattern's body symbolically. It never
  runs pattern code, at build time or later.
- **PLAN-3.** The output is a function of the bundle, the compile's
  options, and the compiler's version. Two runs of one version on two
  machines, in two directories, give the same bytes.
- **PLAN-4.** Every name the compiler acts on is resolved to its
  declaration, by lexical scope and by the imports and exports of the
  bundle's modules. A function or a type the language gives special meaning
  is an export of the authoring module, and the compiler recognizes it by
  that declaration, through any chain of imports, exports, and aliases. The
  compiler holds no table of the names a pattern declares, and no behavior
  follows from the spelling of a helper, a type, a relation, or a field
  that a pattern declares, or from the order of declarations.
- **PLAN-5.** The language has one table, in the compiler crate. It lists
  each export of the authoring module, each member of the standard library
  the language supports, and each component a template can bind, with its
  types, the operation of the operation library it lowers to, and whether
  it writes. The checker, the effect inference, the lowering, and the
  census read that one table, and the compiler's command-line program
  prints it in a canonical form. The declarations an author's editor reads,
  in `base/pattern-language/`, are held to the table by T-LANG-20.
- **PLAN-6.** An analysis the compiler performs is consumed by a check or by
  the plan. An analysis whose result nothing reads is removed.
- **PLAN-7.** The plan the compiler emits passes the plan verifier. A plan
  the verifier rejects is a defect in the compiler, and the compiler's test
  suite runs the verifier on everything it emits.

### The compiler as a function

- **PLAN-90.** The compiler is a function of bytes. Its input is a bundle
  and the compile's options. Its output is the plan, the plan of each
  sub-pattern the bundle declares, the lock as the compile changed it, the
  diagnostics, and a debug section for each plan. It reads no file, no
  environment variable, no clock, no network, no store, and no key. A tool
  that compiles files reads them into a bundle first.
- **PLAN-91.** A _bundle_ is what one compile reads: the source modules,
  each named by a _specifier_ and held as the bytes of its text, the
  files that guest declarations name (PLAN-104), each named by a
  specifier and held as its bytes, the specifier of the entry module, and
  the lock. A specifier is a path
  relative to the bundle's root, with `/` between its segments and no
  segment that is `.` or `..`. The bundle holds every module the entry
  module reaches through imports, apart from the authoring module, and no
  other module. An import resolves to a module of the bundle or to the
  authoring module, and to nothing else.
- **PLAN-92.** A bundle has one canonical encoding, specified with the `ir`
  crate: the specifier of each module with the SHA-256 hash of the module's
  bytes, sorted by the bytes of the specifiers, then the files in the
  same form, a list that is empty where the bundle has none, then the
  entry's specifier, then the hash of the lock's bytes. A bundle's
  identity is the SHA-256 hash of that encoding. No byte of a module or
  of a file is changed when it enters a bundle, so two texts that differ
  in a line ending or in a comment are two modules.
- **PLAN-93.** A third-party crate does two jobs in the compiler: it turns
  a module's text into a syntax tree, and it resolves lexical scopes. The
  types, the check, the lowering, and every rule of the language are the
  compiler crate's own code. Each such crate is pinned to an exact version
  (CORE-3), because it decides the bytes of a plan, and the compiler's
  version changes when the pin does.
- **PLAN-94.** Every size in a bundle is checked against a stated limit
  before the compiler allocates for it or parses it: the bytes of a module,
  the bytes of a file, the bytes of the bundle, the number of modules and
  of files, and the depth of nesting
  in a module, which a scan of the module's tokens finds before the parser
  runs. The compiler counts its own work against a stated budget. A bundle
  over a limit, and a compile over its budget, end in an error of the
  class "Limit exceeded". No bundle makes the compiler panic, overflow its
  stack, or run without bound.
- **PLAN-95.** The compiler encodes a plan with the codec of the `ir` crate
  and has no encoder of its own. It calls the plan verifier on the bytes it
  emitted, and the kernel's flow decision (CORE-99), each as one function.
  What it emits for a function's declared reads, writes, and label
  derivations it computes with its own code, so a defect in the compiler
  and a defect in the verifier are two defects.
- **PLAN-96.** Each plan a compile emits has a _source record_: the
  identity of the bundle, the specifier of the module and the name of the
  export that declare the plan's pattern, and the compiler's version. The
  version is a number. Every change after which the compiler can give
  another plan for the same source or refuse it, or the verifier can refuse
  an installed plan, is recorded in the compiler's sources, and the version
  is the number of these records. No record is ever removed, and a revert
  adds one. A bundle that is stored holds the lock the compile returned.
  Compiling a stored bundle again with the version its record names
  therefore changes no lock and gives the plan the record belongs to, byte
  for byte, and anyone who holds the bundle can check that. Two records name no single compiler
  and allow no such check: `0.0.0`, which counts as 0 and as older than
  every other version, and the record of a plan that came with a release,
  which has no version until the server has compiled the bundle itself with
  the same result (LIFE-97).

  A plan whose record names any other version is known to come from its
  source. In a space that holds such a record, the server endorses each
  function that a policy of the plan names, so that an exchange rule can
  require `TransformedBy` of it (LANG-27). It does not endorse the function
  of a handler, whose evidence would also cover what caused the handler to
  run (CFC §5.3.5). Without such a record the server endorses nothing,
  because the plan could name a module that its code does not come from.
  A label that leaves the server does not say which functions made the value,
  because a browser or another server cannot check it.

### The lock

Identifiers that have to stay the same while source changes are kept in a
_lock_. The lock is part of the pattern's bundle (PLAN-91). Where the
source is kept in a repository, the lock is a file beside it, committed
with it.

- **PLAN-8.** The lock records the pattern's _lineage_, which is the
  sequence of plans compiled from one pattern as it changes, and within it
  an identifier for each relation, each field, each allocation site, each
  site that applies a sub-pattern, and each exported output, verb, and
  query.
- **PLAN-9.** A declaration that is new to the lock gets an identifier
  derived from the lineage and the declaration's path within the pattern's
  modules. From then on the lock gives the declaration its identifier, and
  the path does not. Renaming a field with the lock updated keeps the
  field's identifier.
- **PLAN-10.** An identifier that has been in a lock is never given to
  another declaration. A removed field's identifier stays in the lock as
  retired.
- **PLAN-11.** A compile that would change the lock fails unless it is asked
  to update the lock, and the change to the lock is then part of the
  reviewed change. A save returns the lock as the compile changed it to
  whoever saved (LIFE-54). A compiler change that would renumber an
  unchanged pattern fails the same check. A lock can list an input for the
  response of a request that is not a dialog, `response:` and the request's
  name, which the compiler does not make. The input keeps its number while
  the source has a request of that name. A contract with another pattern,
  such as the type of an `InstanceRef`, is named by a hash of its fields, so
  its name changes with them, and with those of a contract inside it. Where
  one such name is gone and one is new, the new contract takes the identifier
  of the earlier one, which stored references have. That holds also where the
  source replaced one contract by an unrelated one. What the contract declares
  goes with it by name. Where more names are gone or new, each new contract
  takes a new identifier. The compiler never asks which contract continues
  which, because a save writes these identifiers anew wherever they are
  stored (LIFE-3).
- **PLAN-12.** A site has a permanent identifier that the lock records
  ([LIFE-4](13-lifecycle-and-migration.md)). The compiler matches a site to
  its entry by the declaration that contains it and by what the site
  allocates or applies. The identifier is never taken from the site's
  position among other sites, a line, or a column, so adding, removing, or
  moving another site in the same declaration changes no site's identifier
  (DATA-64). Where two sites of one declaration cannot be told apart, the
  compiler reports them, and the author says which entry each continues.
  A request, a search, a call of `requireIntegrity`, and a child or an instance
  that is made through a reference are named by the pattern or the handler, by
  every constant, property and attribute whose value contains them, by the lists
  whose `map` contains them, and by what they call. In a handler, the name also
  has the field that is set to the value and the list whose `push` takes it.
  These are the names that the source uses, such as `room.editor`, without the
  parameter that holds the state. A constant that binds a handler, as in
  `const speak = say(s)`, is named by the handler. Any other constant is named
  by its own name and not by what it stands for, so another value for it changes
  no name. A constant that takes several fields out of a value is named by all
  of them. A property name can hold a character that separates the parts of a
  name, such as `/`, and the lock then has the code of that character. Two sites
  with the same name are refused, and a constant for each one gives them names.
  A slice of a list allocates nothing and has no entry.

  A `fetch` in a handler is named by its place in the same way, and by its
  method and its address. A sink is bound to such a call (FOLLOW-36), so another
  address in the source is another call. A constant counts by the text that it
  holds, also in a template, a sum or either side of a conditional. A field of
  the state and a parameter count by their name: `{.hook}` is a field, and
  `{@.text}` a field of the event. Every other expression counts as it is
  written, without its layout and comments, as in `page - 1`, `urlOf(id)` and
  `s.hooks.at(0)?.url`. In it, each variable stands for what the source gives
  it: a constant for its value, a `let` for every value that is assigned to it,
  the variable of a loop for the list, and a list, a map or a set of the handler
  for every `push`, `set`, `add` and `delete` in the handler. Four other things
  in the source can change the address and leave the name: what a caller passes
  to a parameter, the body of a function, the content of a constant record, and
  when the handler assigns or changes a value. A query can hold a key that the
  lock must not repeat, so the name shows an address only up to the first `?`,
  `&`, `=` or `#`. It also stops after a value that it can show only in part,
  after 120 characters, before a host that can be a name and a password, and
  where the text after a value does not start with `/`. It then ends in a digest
  of the whole address. A key in a path is part of the name. What the name shows
  of an expression can be the name of a variable or a function in it, so another
  name for that one is another call. An address is refused if more than 256
  expressions and constants stand in each other.
  Such a call has no result for a constant to hold. Two calls with the same name
  need a function each, declared in the handler.

  All calls of `push` that add to one list in a handler are one site, named by
  the handler and the list. The list can also have a name that the handler takes
  from its state, as in `({ title }, { items })`. The site numbers the rows that
  an event adds (DATA-17), so a list can have a `push` in both branches of an
  `if`. Another `push` changes neither the entry in the lock nor a row that
  exists.
  All places in a handler that create one pattern, bind its inputs or read its
  result are one site in the same way, named by the handler and the pattern.

  A lock can also number these sites by their order. Such a lock says
  which entry a site continues only together with the source that it was made
  from. A server has that source and gives the entries their names when it
  saves the next one. A save that may not change the lock compares the names
  in the same way and fails if a site would continue the entry of another. It
  also fails if the lock has two numbers for one site, which the call of a
  handler that two patterns run can have.

  Without that source, or when the compiler cannot compile it, the author
  decides about each numbered entry. A space that does not have the pattern yet
  takes the source and the lock together if they give the plan that the caller
  names.

What a change to the lock does to stored rows is decided by
[Lifecycle and migration](13-lifecycle-and-migration.md).

### The plan

A plan is one value with these sections. Every section is read by the core,
and each has a test that runs a plan using it from source to result.

```rust
struct Plan {
    header: Header,
    types: Vec<TypeDef>,
    relations: Vec<Relation>,
    inputs: Vec<Input>,
    queries: Vec<Query>,
    constants: Vec<Constant>,
    functions: Vec<Function>,
    handlers: Vec<Handler>,
    rules: Vec<Rule>,
    effects: Vec<EffectNode>,
    templates: Vec<Template>,
    sub_plans: Vec<SubPlanUse>,
    policies: Vec<Policy>,
    labels: Vec<LabelDerivation>,
    interface: Interface,
    debug: Option<DebugInfo>, // outside the hash
}
```

| Section | Holds | Read by |
| --- | --- | --- |
| Header | The format version, the language version, the execution profile, and the lineage | The loader, which refuses a version or a profile it does not implement |
| Types | Every row type, record, union, and function signature the plan uses, each once | The verifier, for every edge |
| Relations | For each row type the pattern owns: its identifier, its kind (record or statement), its scope, its fields, its owner column if it is state owned by a row, its declared policies, whether a row-set read may skip, and the indexes the queries ask for | The store, the verifier |
| Inputs | For each input: its type, its kind (value, reference, or query), for a reference the fields the plan reads and the fields it writes through it, and for a wish its source and the export's name (PLAN-99) | Binding, the write check |
| Queries | Operator graphs for derived values, for the lookups handlers make, and for rule triggers | The executor |
| Constants | Regular expressions, large constant values, and the JSON shape of a type, each once. A JSON shape holds the field names and literal values that the type table omits. A function names a constant by index. | The verifier, which checks each regular expression against the supported subset and compiles it once at installation, and checks each JSON shape against its type |
| Functions | Bodies in the function representation | The reference interpreter, the executor |
| Handlers | For each handler: its function, its event and result types, its state, field by field, as a field, a collection, or an input of the instance, or as open (PLAN-98), whether it is an exported verb, whether it is bound (PLAN-97), and its declared reads, writes, creations, effects, and sends | The sequencer, the verifier |
| Rules | For each rule: its trigger query, its handler, whether it fires for every occurrence or for the latest state, its principal, which is a principal or that of an issue (VIEW-90), and its budget | The rule engine |
| Effect nodes | For each effect: the sink's name, the request function, the response type, whether it is repeatable, and the handler that receives the response | The outbox |
| Templates | Element trees with holes, regions, keyed lists, component bindings, and event bindings. Each event binding lists the lookups its handler performs, the session-scope fields it reads, and whether it can be predicted ([CLIENT-49](09-client-and-rendering.md) to CLIENT-53). | The client, the server when it fills a first frame, and the verifier (CORE-101) |
| Sub-plan uses | For each site that applies a sub-pattern: the sub-plan's hash, or for a site that applies a pattern reference its interface and where it reads the reference (PLAN-88), the bindings of its inputs, and whether it is applied once or per row of a query. A value library that a handler uses in several places has bindings here only if all of them pass the same ones. An instance that a handler creates or binds has none here, because the operation in the handler holds them | Instance creation, the executor |
| Policies | The portable policy representation of every declaration | The kernel |
| Label derivations | For each operator output column, each element's existence, each handler write, each effect request, and each function result: an expression over the labels of its inputs | The verifier, the executor |
| Interface | What the plan exports and what it costs | Binding, installation, the gates |
| Debug | Source locations, names, and the compiler's version | Diagnostics only |

- **PLAN-13.** The header states a format version and the _execution
  profile_ the plan was compiled for, by its hash. The profile is what
  [Core execution](04-core-execution.md) defines (CORE-63). It holds no
  Unicode, time zone, or other data version (CORE-113).
  The core refuses to install a plan whose format or profile it does not
  implement.
- **PLAN-14.** Every edge between operators, every exported output, every
  query parameter, and every handler argument carries its type from the
  types section. A row type names its fields by field identifier, with each
  field's type and whether it may hold no value. The verifier can therefore
  check a whole plan, and not one function at a time.
- **PLAN-15.** A function reads and writes a field by its field identifier.
  The plan holds no storage position. The store maps identifiers to
  positions for the stored version of each row
  ([Store and commit](06-store-and-commit.md)).
- **PLAN-16.** A convention the core depends on, such as which field of a
  statement is its subject, is a declared property of the relation. The
  core never finds a field by its name or by its position.
- **PLAN-17.** There is one representation of a view, the template, and the
  server and the client both read it.
- **PLAN-18.** Every event binding in a template names a handler that is in
  the plan, a verb reference among the view's values, or a field reference
  (LANG-56), with arguments whose types match the event type of what it
  names. A binding may state a condition, a boolean value of the view, which
  is how a conditional event attribute is emitted. A binding to a
  handler that is not in the plan is a compile error.
- **PLAN-97.** A handler's entry is marked _bound_ exactly when an event
  binding of the plan's templates, a `verb.bind` instruction, or an input
  binding of a sub-plan use names the handler (PLAN-98). The mark is separate
  from the mark of an exported verb, and a handler may have both, one, or
  neither. The verifier computes the mark from the templates and the
  functions, and rejects a plan whose stated mark differs. There is no
  second table of handlers that a view may fire and no second kind of
  identifier for them: an event names a handler of the instance's plan,
  and the two marks say who may send to it (CORE-108).
- **PLAN-98.** A field of a handler's state is either fixed by the plan,
  as a field, a collection, or an input of the instance the handler
  belongs to, or _open_, and bound where the handler is applied. A
  binding of an open field is a reference, or, where a `verb.bind` in a
  handler makes it, a value of the field's type. An exported verb has no
  open field. An event binding that names a handler lists, for each open
  field, the row of an enclosing list that it binds, and the client
  names that row as it names a row in an argument. `verb.bind` and an
  input binding of a sub-plan use give a binding for each open field,
  and the verb reference they make holds those bindings. The verifier
  checks each binding's type against the field's, checks that
  `send.verb` is given an event of the reference's event type, and
  rejects a `VerbRef` as the type of a field of a row type, of an event,
  or of a parameter of a pure function.
- **PLAN-100.** An event binding of a template is marked _reviewed_
  when its control declares an action for a protected handler. The
  literal action, nearest surface and ordered integrity declarations in
  the template must match a complete policy for that handler (LANG-121).
  A reviewed binding states its disclosure
  set as holes of the template, and states for each argument whether the
  server computes it from rows or the person entered it (CLIENT-67). The
  handler's entry states that it writes under evidence, and the interface
  states it for an exported verb. The verifier computes the mark from the
  policies and the templates and rejects a plan whose stated mark
  differs. It also rejects a disclosed value that fills no hole, an
  argument that reads a view value outside the disclosure set
  (LANG-122), and a write to a field under a write policy by a handler
  the policy does not name.
- **PLAN-99.** An input's entry may state a wish: `space` or `home`, and
  the name of an export (DATA-91). The entry states the shape the plan
  asks for, as every input's entry does, and no instruction resolves a
  wish: a function reads a wished input as it reads any input. The
  verifier rejects a wish on anything but an input, a wish from `home` on
  an input with a space or a session scope, and a plan that reads a
  wished input as rows without handling a refusal and an unavailable
  source (XSPACE-39).
- **PLAN-19.** A plan refers to another plan only by hash, in a sub-plan
  use. Installing a plan installs the plans it uses. The same sub-plan used
  at two sites is stored once. A handler's `createSpace` site marks its
  sub-plan use as the root of a new space (SPACE-4). The verifier requires
  a linked plan and no supplied bindings. The site cannot stand for a
  pattern reference or a template application.
- **PLAN-88.** A site that applies a pattern reference names no plan. It
  states the interface it asks for: the inputs it supplies and the exports
  it reads. The plan applied is the one the reference names when the site
  runs, which the space holds already (DATA-72). The verifier checks the
  site against its own stated interface, and the core checks the named
  plan against that interface when the site first applies it (DATA-74).
  The named plan can be another program's, whose identifiers say nothing
  about those of the plan with the site. The core therefore decides each
  policy of the named plan, such as the integrity an input requires, by
  that plan's own definition of it.
  A site is applied per row of a query, or once, where its owner is the
  instance. It states where it reads the reference: an input, a field of
  the instance's state, or a field of the row. The verifier rejects a
  site whose reference is computed, and one that supplies an input or
  reads an export its interface does not state.

#### Queries

A query is a directed acyclic graph of operators with typed parameters and
one typed output.

```rust
struct Query {
    params: Vec<Param>,          // each supplied by the caller or the core
    nodes: Vec<Operator>,        // in dependency order
    output: NodeId,
    viewer_dependent: bool,
    inputs: Vec<ViewInput>,      // everything the result depends on
    identity: ElementIdentity,   // which stored rows an element comes from
    row_set_mode: RowSetMode,    // strict, or skip where the relation allows
}

enum Operator {
    Scan { relation: RelationId },
    Input { input: InputId },                    // a bound collection or query
    Lookup { from: NodeId, field: FieldId },     // by reference
    Filter { from: NodeId, pred: FunctionId },
    Map { from: NodeId, f: FunctionId },
    Join { left: NodeId, right: NodeId, on: JoinKeys, kind: JoinKind },
    Group { from: NodeId, key: FunctionId, aggregates: Vec<Aggregate> },
    Window { from: NodeId, order: Vec<OrderKey>, offset: Param, count: Param },
    Union { of: Vec<NodeId> },
    PerRow { from: NodeId, sub_plan: SubPlanUseId },
    // A sub-pattern per row, of the plan a reference column names.
    PerRowRef { from: NodeId, pattern: FieldId, site: RefSiteId },
    // Instances of plans the reader does not name, read through an
    // interface, with one evaluation per distinct plan (DATA-44).
    Members { from: NodeId, interface: InterfaceId },
    Apply { of: Vec<NodeId>, f: FunctionId },    // the recomputing form
}
```

- **PLAN-20.** The compiler emits operators in the order the source states.
  It reorders nothing. Reordering is done by the core, under the conditions
  [Queries, views, and rules](07-queries-views-and-rules.md) gives, so that
  it is inside what the recomputation test checks. A plan may ask for a
  query to be maintained incrementally. The verifier accepts the request
  only for a composition that module admits, and any other query is
  recomputed.
- **PLAN-21.** A query parameter is supplied by the caller, or it is
  _bound by the core_: the viewer, the current date, a time bucket of a
  stated period, or the owning row of a sub-pattern applied per row. A
  caller cannot supply a parameter that the core binds.
- **PLAN-22.** A left join's output type records whether a match existed,
  apart from the matched row's fields.
- **PLAN-23.** An order is a list of keys, each a field or a derived column
  with a direction, followed by row identity as the last key. An order is
  therefore total.
- **PLAN-24.** `Apply` passes its input collections to a pure function as
  arrays. It is the form of every derived value that has no other operator,
  and it is always correct. The compiler attaches a cost notice to it when
  an input has no bound.
- **PLAN-25.** A query's `inputs` list every relation any of its operators
  or functions reads, directly, through a reference field, or through a
  binding, with the parameters the core binds: the viewer, the date, and a
  time bucket. The verifier checks the list against the functions' declared
  reads.
- **PLAN-26.** A query's `identity` says, for each element of its output,
  which stored rows the element came from: the input row for a filter, a
  map, or a window, the pair for a join, and the grouping value for a group.
  A query that feeds a `PerRow` with state and has no such trace is a
  compile error ([Data model](05-data-model.md#state-owned-by-a-row)).
- **PLAN-27.** A read that asks to skip withheld rows over a relation whose
  type does not allow it is a compile error. The compiler checks every
  relation the read reaches, on either side of a join, whatever the
  relation's kind.

#### Lowering derived values

The compiler recognizes these shapes. A shape it does not recognize becomes
an `Apply`.

| Source shape | Operator |
| --- | --- |
| `rows.filter(p)` | `Filter`. Where `p` compares a field with a parameter or a captured value, the core can serve it from an index. |
| `rows.map(f)` | `Map` |
| `rows.find((r) => r === ref)`, where the predicate compares the row with a reference and nothing else | A point read (CORE-103). No `Filter` and no `Window` |
| `rows.find(p)` | `Filter`, then a `Window` of one in the collection's order. The result may be absent. |
| `rows.some(p)`, `rows.every(p)`, `rows.includes(x)` | `Group` with an existence aggregate |
| `rows.length`, `rows.filter(p).length` | `Group` with a count |
| A count, a sum, a minimum, or a maximum of a filtered collection inside a `map` over another collection, where the filter compares a field with the outer row | `Group` on that field, left-joined to the outer collection, with the aggregate's value for an empty group |
| `rows.reduce((sum, r) => sum + r.n, zero)` over `bigint` or decimal | `Group` with a sum. A sum of `number` is an `Apply`, because adding and removing floating-point terms does not give the value a fresh sum gives. |
| `rows.toSorted(compare).slice(a, b)`, where `compare` compares fields in turn | `Window` |
| `rows.filter(p).toSorted(compare).slice(a, b)`, and the same with no `slice`, where `p` compares fields for equality with parameters or captured values | `Filter`, then `Window`. The core answers both as one key range of the index on those fields and the order (PLAN-101), so the rows that pass the filter are not sorted |
| `[...new Set(rows.map((r) => r.field))]` | `Group` on the field with no aggregate, which is a distinct (VIEW-1) |
| `rows.filter(p).toSorted(compare)[0]` inside a `map` over another collection, where `p` compares a field with the outer row for equality | `Group` on that field with a _first-row_ aggregate in the order of `compare`, left-joined to the outer collection, absent for an empty group (VIEW-88) |
| `rows.slice(a, b)` | `Window` in the collection's order |
| `row.field.other`, where `field` is a reference | `Lookup` |
| `outer.flatMap((o) => inner.filter((i) => i.key === o.key))`, and a `find` on equality inside a `map` | `Join` |
| `[...a, ...b]`, `a.concat(b)` | `Union` |
| `rows.map((row) => <Sub ... />)`, and a pattern applied inside `map` | `PerRow` |
| A call of an input typed as a function from parameters to rows | `Input`, with the arguments as its parameters |
| A read of a collection whose type is an interface (LANG-62) | `Members`, with the interface |
| `rows.map((row) => <row.kind ... />)`, where `row.kind` is a pattern reference | `PerRowRef`, with the site's interface (LANG-89) |
| `<state.editor ... />` outside a `map`, and a call of a pattern reference in a pattern function | `ApplyRef`, with the site's interface (LANG-89) |
| A read of rows typed `RequiresIntegrity<T, R>` | The read's row mode, with `label.meets` deciding which rows are withheld (LANG-91, LABEL-92) |
| A guard such as `isPending(x)` or `hasIntegrity<R>(x)` | A guarded input of the computation (VIEW-81) |
| `rows.flatMap(f)`, where `f` reads only its row | `Map` that gives one row per element of `f`'s result, each with a sub-key (DATA-41) |
| `const name: Kept<T> = expression` | The expression's query, with a kept derived relation that holds its result (VIEW-19, LANG-83) |
| `searchText(rows, query, options)`, and a `slice` of it | `TextSearch` over the call site's text index, then a `Window`. Over a map or a filter of a collection, the index is the collection's, with the map composed into the fields and the filter's comparisons as parts ([Search](15-search.md#computed-collections)) |
| `nearest(rows, key, target)`, and a `slice` of it | `Nearest` over the call site's vector index, then a `Window`, with maps and filters as for `searchText` ([Search](15-search.md#computed-collections)) |

- **PLAN-28.** A recognized shape and its `Apply` form give the same value
  for every input. The compiler's tests run both on generated rows and
  compare them.
- **PLAN-106.** Where a callback over rows does work that does not depend
  on the row, and that work reads or walks a collection, the plan
  calculates it once for each use of the operator, when the first row
  arrives. An operator that receives no row does none of it. Each row
  gets the same values as if it did the work itself, and every value
  keeps the evidence it would have there. A row's label joins the label
  of everything the shared work read. If that work fails, so does the
  operator, and it reports this failure before one in a row. In a view, only
  the values that use the failed work are unavailable (VIEW-79). Work under a
  condition that depends on the row stays with the row. A function has at
  most 64 parameters, and a row that uses more results than that receives
  the others in one record. A value in the record can also take the label
  of what the shared work read for the others. A record cannot hold a list
  of rows. All the work stays with the row where too many of the results
  are such lists, and where the compiler has used up its fixed allowance
  for this analysis. A notice then points to the list.
- **PLAN-101.** The plan declares one index for each of these, and the
  store keeps it (STORE-6):

  | What reads it | The index's key, after its visibility class |
  | --- | --- |
  | A window | The fields its filters compare for equality, then its order keys |
  | A filter, a `find` or a `some` by equality that no order follows, in a view or in a handler | The fields compared |
  | A first-row aggregate | The grouping field, then the order keys |
  | A lookup of rows by a reference they hold | The reference column, which is the inverse index of STORE-6 |

  Where one declaration's key is a prefix of another's, and the plan
  shows that the two keys give every row the same visibility class
  (STORE-73), the plan declares the longer one and both read it.
  Otherwise it declares both: the class of the longer key holds the
  labels of fields the shorter one does not compare, and a reader of the
  shorter key would be refused, or would miss, a row it may find
  (LABEL-37). The plan's interface lists the reads that deployed verifiers
  accept in `index_reads`. For compound filters, optional fields, boolean
  tests and projections of a filter without a window, the server finds an
  ordered index in the relation by its key. These reads do not appear in
  the CLI listing. The results script reports the bytes an index adds for
  each row (STORE-33). A filter that compares no
  field for equality, and an order over a computed value, declare no index
  here. They are the cases of VIEW-17 and VIEW-19.

  A filter compares a field for equality when it tests a boolean field or its
  negation, and when it compares an optional field with `undefined`, because
  the rows without a value have a range of their own (CORE-91). Tests joined
  with `&&`, and filters that follow each other, give one key with up to four
  distinct fields. A condition that reads no row leaves the key unchanged.
  The core runs the whole filter on the rows of the range.

  Patterns of one source that share a list keep its rows in one table, so
  each plan declares the ordered indexes that any of them needs on that
  list, under the same numbers. Whoever writes a row then gives it a class
  in each index (STORE-73), also in those that only another pattern reads.
  A key that is a prefix of a key in another of these plans stays an index of
  its own, so that a read of one pattern never depends on the reads of another.
  The store names an index by its number, so a new number builds the index
  again. An index gets one only where its own stands for something else in
  another of these plans, and then the entry's index keeps the number unless
  the other one is the index of a search, which the lock numbers.
- **PLAN-29.** A derived value that reads the viewer is a query with the
  viewer as a bound parameter and is marked `viewer_dependent`. The part of
  it that does not read the viewer is a separate query, so the core can
  share that part across viewers.

### The function representation

A function body is carried in a typed form with structured control flow.
Its meaning is the reference interpreter's
([Core execution](04-core-execution.md)).

```rust
struct Function {
    kind: FunctionKind,       // Pure, or Handler
    params: Vec<TypeId>,
    result: TypeId,
    locals: Vec<TypeId>,      // mutable, each with one type
    body: Block,
    reads: Vec<FieldUse>,     // relation and field
    writes: Vec<FieldUse>,
    creates: Vec<RelationId>,
    removes: Vec<RelationId>,
    effects: Vec<EffectNodeId>,
    sends: Vec<HandlerRef>,
    context: ContextUse,      // which context values a handler reads
    calls: Vec<FunctionId>,
}

enum Type {
    Bool, Number, Int, Decimal { scale: u8 }, String, Bytes,
    Principal, Time, Date, Opaque, Unit, Null,
    Blob,                              // a blob reference (EFFECT-56)
    Enum(Vec<String>),                 // a union of string literals
    Record(Vec<(FieldName, TypeId)>),
    Array(TypeId),
    Optional(TypeId),
    Nullable(TypeId),
    Union(Vec<(Tag, TypeId)>),
    Row(RowTypeId),                    // a reference to a row
    FieldRef(RowTypeId, FieldId),
    VerbRef(TypeId),                   // the type of the event it takes
    Collection(RowTypeId),
    QueryRef(SignatureId),
    Map(TypeId, TypeId), Set(TypeId),  // local to one function
}
```

- **PLAN-30.** Every instruction that produces a value produces one value,
  with one static type, and that value is never redefined. A value that
  differs by path is a parameter of the block where the paths meet, and the
  parameter has a type. This is the only way two paths give one value.
- **PLAN-31.** Every block, `if`, `switch`, and loop states the types of
  the values that enter it and the types of the values it gives. A branch
  states its target, and its arguments have the target's types. A function
  is therefore verified in one forward pass, with no fixed point.
- **PLAN-32.** Control flow is structured: a block, a two-armed `if`, a
  `switch` on an enum or a union tag, a loop, a branch to an enclosing block
  or loop, a return, and a fault. There is no jump to an arbitrary
  instruction. Every construct of the source that chooses a path lowers to
  one of these: `if`, the conditional operator, `&&`, `||`, `??`, optional
  chaining, `switch`, every loop, `break`, `continue`, an early `return`,
  and `throw`.
- **PLAN-33.** A local is a mutable slot with one type. It is read and
  written by `local.get` and `local.set`, and the verifier checks that it is
  assigned on every path before it is read. Locals carry the variables a
  source function reassigns.
- **PLAN-34.** A record, a string, and an array received as an argument or
  read from a row are immutable values. An array, a `Map`, or a `Set` that a
  function creates is mutable inside that run. Returning it, writing it to a
  row, or passing it to a call that keeps it copies its contents, so nothing
  mutable outlives the run that created it or is shared between two runs.
  Inside the run, every name, record and array that holds such an array refers
  to the same one, and a helper gets the same one too, so each sees its changes
  as in JavaScript (LANG-154).
- **PLAN-35.** The representation has no function values. A closure in the
  source becomes a function with its captured values as leading parameters.
  A call names its target by index, and the plan's call graph is in the
  functions' `calls`.
- **PLAN-36.** No instruction turns a string, a number, or bytes into a
  reference. A reference enters a function as a parameter, as the result of
  reading a row or a query, or as the result of creating a row.
- **PLAN-37.** A `Pure` function contains no instruction that writes,
  creates, removes, sends, enqueues, or reads the context. The viewer, the
  date, and a time bucket reach a pure function as arguments, from the
  bound parameters of the query that calls it. A `Handler` function may
  contain every instruction.
- **PLAN-38.** Each numeric type has its own instructions. No instruction
  takes operands of two numeric types. A conversion is its own instruction,
  and one that can lose information states what it does: fault, round by a
  stated rule, or saturate.

The instructions, by group:

| Group | Instructions |
| --- | --- |
| Constants | A constant of any value type. A `Number` constant is its bits, with one canonical not-a-number. |
| Numbers | Arithmetic, comparison, and negation for `Number`, for `Int` with a fault on overflow and on division by zero, and for `Decimal` with a stated rounding. Conversions between them. |
| Booleans | `not`, and comparison. `&&` and `||` are control flow. |
| Library | `lib(op, args)`: one operation of the operation library, by its identifier in the execution profile. Every string, regular-expression, date, and formatting operation is one of these. A regular expression, or the JSON shape of a parsed, decoded or written value, is named by its index in the constants section. |
| Records | `record.new`, `record.get`, `record.with` |
| Optionals | `opt.none`, `opt.some`, `opt.is_some`, `opt.get`, which the verifier accepts only where `opt.is_some` was tested on the path |
| Unions and enums | `union.new`, `union.tag`, `union.get` inside the matching arm of a `switch`, `enum.eq` |
| Arrays, maps, sets | `array.new`, `array.len`, `array.get` with a fault or an absent result out of range as the source form requires, `array.push`, `array.pop`, `array.shift`, `array.set`, which appends at the length and faults at any other position without an element, `array.slice`, `array.concat`, and the same for `Map` and `Set`. The array methods that take a callback are lowered to loops. |
| References | `ref.eq`. `row.get(row, field)` and `row.exists(row)` read through a row reference. `field.get(ref)` reads through a field reference. |
| Queries | `query(id, args)`: runs a query of the plan with arguments and gives its rows as an array, or one row that may be absent |
| Writes | `row.create(relation, record)`, `row.set(row, field, value)`, `row.remove(row)`, `field.set(ref, value)`, `coll.append`, `coll.insert`, `coll.move`, `coll.remove`, `instance.create(use, bindings)` |
| Pattern references | `pattern.ref(use)` gives a reference to a plan the plan names. `pattern.bind(ref, bindings)` gives one with more inputs bound, and faults on an input already bound. `instance.create_ref(site, ref, bindings)` makes an instance of the plan a reference names (PLAN-88). `label.meets(value, requirement)` tests the integrity a value carries (LANG-91). `reason.of(input)` gives a guarded input's reason (VIEW-81). |
| Events and effects | `send(handler, event)`, `enqueue(effect, request)`, `request(rule, rows, owner)`, which reads the response to a request of a derived value (PLAN-121), and `send.member(instance, verb, event)`, which sends an event to a verb of an interface for an instance held by reference, checked against the verb's event type (LANG-85), and `send.verb(ref, event)`, which sends one through a verb reference (DATA-79). `verb.bind(handler, bindings)` gives a verb reference to a handler of the plan, and `verb.member(instance, verb)` gives one to a verb of an interface for an instance held by reference (PLAN-98). |
| Context | `ctx.principal`, `ctx.time`, `ctx.random`, `ctx.owner`, in a handler only |
| Control | `block`, `if`, `switch`, `loop`, `br`, `br_if`, `return`, `fault(reason)`, `invalid_value`, `local.get`, `local.set`, `call(function, args)` |

- **PLAN-39.** `fault(reason)` ends the run with the fault "failed
  assertion", which is one of the fixed faults that
  [Core execution](04-core-execution.md) lists. It is what `throw` lowers
  to. The reason is a string value and is an observation with a label.
  A compiler check for an absent required value or a field missing from
  the selected union variant ends the run with `invalid_value`. This exit
  has no operand. Only an explicit `throw` supplies handler text.
- **PLAN-40.** No construct ends a branch's contribution to the branch
  label. The representation has no field that says so, and the rule of the
  reference interpreter, that the branch label never shrinks (D12), is the
  only rule for the reference interpreter, the executor, and the static
  flow check (LABEL-31). In a view, the compiler therefore computes a
  property that takes public data only before the other expressions of its
  page or list row, where each value it reads, also in the conditions
  around it, is public by its declaration. All expressions that use a
  list, a `Map` or a `Set` need whatever used it up to the last instruction
  that could change it, or they keep their places. An instruction that
  could change it makes it unavailable by a failure too (VIEW-79). A
  property can leave an arm of a condition for a copy of the arm that holds
  only what it needs, unless both would change a collection from before the
  condition. A statement that can end the function of a page or a list row
  runs before all of this, because each value shows that it did not end the
  function. With it moves what it needs, and what used one of its collections
  before a change that it can see. If it cannot run first, or if it
  stands in an arm of a condition, nothing changes its place there.
- **PLAN-41.** A handler's reads see the state its predecessors in the batch
  left, with its own writes applied. Its writes, the identifiers it mints,
  the order keys it takes, the events it sends, and the effects it enqueues
  are staged, and they take effect together when the run ends without a
  fault. A fault discards all of them.
- **PLAN-42.** A run is not suspended and resumed. A function is entered
  once and runs to its result or its fault inside the core, and rows it
  needs that are not in memory are loaded inside the same entry. No state of
  a run has to be kept across a return to the host.
- **PLAN-43.** Fuel is charged at fixed points: on entering a block, for the
  instructions in it up to the next control instruction; on each iteration
  of a loop; on each call; and inside a library operation or a query, by the
  bytes or rows it processes. The cost of each instruction is a table in the
  execution profile. A run with the same inputs is charged the same fuel in
  both builds.
- **PLAN-44.** Recursion is permitted and is bounded by fuel and by a call
  depth in the execution profile. A call to a function in a cycle is
  checked as any call is, against the callee's declared types, reads,
  writes, and label derivation (PLAN-45), so the verifier iterates to no
  fixed point (CORE-30). A call chain in a diagnostic lists a function of a
  cycle once.

### Label derivations and declared effects

- **PLAN-45.** For each function the compiler emits, and the verifier
  checks, the fields it reads and writes, the relations it creates rows in
  and removes rows from, the effects it enqueues, the handlers it sends to,
  and the context values it reads. Each is the union over the function's
  body and the functions it calls.
- **PLAN-46.** For a handler, the declared writes through each input
  reference are the writes the plan states for that input
  ([Labels and policy](08-labels-and-policy.md#writes-through-a-reference)).
- **PLAN-47.** A label derivation is an expression over labels:

  ```rust
  enum LabelExpr {
      Declared(PolicyId),          // a declared policy
      Param(u32),                  // the label of an argument
      Field(RelationId, FieldId),  // the label of a field that is read
      Existence(RelationId),       // the label of whether a row exists
      Context(ContextValue),
      Join(Vec<LabelExpr>),
      Dynamic,                     // computed by the reference rule
  }
  ```

- **PLAN-48.** For a query, the derivation of each output column is kept
  apart from the derivation of each element's existence and order. The
  second joins the labels of every predicate, join key, order key, and
  reference followed
  ([Labels and policy](08-labels-and-policy.md#projections)).
- **PLAN-49.** A derivation the compiler cannot state exactly is `Dynamic`.
  The compiler never emits a derivation narrower than the join of what the
  function reads in order to pass a check. Whether a static derivation is
  accepted is the verifier's decision and not the compiler's.
- **PLAN-50.** Every declaration of policy in the source reaches the
  policies section as the portable policy representation, with every atom
  parameter, every alternative of a clause, and each of authorship,
  represented principal, and authorized writers as its own entry. A
  declaration the compiler cannot carry exactly is an error.

### Static flow checking

The compiler reports a flow that a pattern's declarations forbid, at the
line that causes it, while the author is still looking at that line. It
decides nothing. The kernel decides every flow
([Labels and policy](08-labels-and-policy.md#where-checks-run)). This
analysis asks the kernel before the code runs and says which reads led to
the answer.

A _sink site_ is a place in a body where information leaves a run: a write
to a field, the creation or removal of a row, a send to a verb, an enqueued
effect request, a `throw`, and the result of an exported query or view.

An invented example. A taster's notes are confidential to that taster, and
the shelf is readable by everyone in the space.

```tsx
// Shown for illustration only.
const markTasted = handler<{ flavor: Flavor }, State>(
  ({ flavor }, { notes, shelf }, { issuer }) => {
    const note = notes.find((n) =>
      n.issuer === issuer && n.flavor === flavor
    );
    const card = shelf.find((c) => c.flavor === flavor);
    if (note !== undefined && card !== undefined) card.status = "tasted";
  },
);
```

The value written is a constant, and anyone may read it. Whether the write
happens is decided by a lookup among confidential rows, so a reader of the
shelf learns whether the note exists. The compiler reports:

```text
error: this write to a field anyone in the space may read reveals whether
       a confidential row exists
  shelf.tsx:7:51  card.status = "tasted"
                  the write
  shelf.tsx:3:18  notes.find(...)
                  decides whether the write runs; readable by the note's
                  taster only
  help: write to a field whose readers are the note's readers, or decide
        from a value that readers of the shelf may read
```

- **PLAN-76.** For each sink site the compiler computes three label
  derivations, each a `LabelExpr` (PLAN-47): of the _value_ that leaves, of
  the _destination_ the site selects, which is the reference, the key, or
  the row the write goes to, and of _whether the site runs_, which is the
  branch label at the site (LABEL-29, LABEL-30): the join over every
  condition, value of a `switch`, lookup, loop bound, `break`, `continue`,
  early return, and `throw` on a path to it. A path to a site in a loop can
  go through earlier passes of the loop, so the label includes what those
  passes read. Those reads are in the record of the site, but they do not
  refuse a write when it is compiled, because the first pass reaches the
  site without them. This is sound because admission checks every write of
  an event against the branch label at its end, which includes the reads of
  all passes.
- **PLAN-77.** Each term of a derivation keeps its _influences_: the source
  location of the read that contributed the term, which of the three
  derivations it entered, and the chain of calls between the read and the
  site. The analysis follows calls into helpers as effect inference does
  (PLAN-45), so a lookup inside a helper is named at its own line, with the
  calls that lead from the handler to it.
- **PLAN-78.** Each sink site gets one _static verdict_:

  | Verdict | When | Result |
  | --- | --- | --- |
  | Refused | Every term of the three derivations and the destination's label are declared, and the kernel refuses the flow | A diagnostic, as PLAN-80 says |
  | Allowed | The same, and the kernel allows the flow | The site compiles, and its pairs are known before the handler runs (LABEL-21) |
  | Decided at run time | Paths disagree, the final batch can change the verdict, or a term is `Dynamic` or depends on a row's label, a grant, the acting principal, the label of an argument, a time such as an expiry, or the recipient of a sink | The site compiles, the check runs at commit, and the site's influences are kept to explain a refusal (PLAN-82) |

  A write's reaching paths describe the assignment. Admission can also
  depend on subsequent observations. If the batch replaces a collaborative
  text, its label contributes too. A write to a shared field whose readers
  or list limit name the acting person can depend on the replaced value's label
  at run time (LABEL-131). An early return can commit the batch.
  A fault abandons it. A static allowance must cover the observations at
  admission on every normal completion that includes the write.

- **PLAN-87.** A field has two declared labels, and the analysis keeps them
  apart, as the authoring types define them. The _declared floor_ is what
  `Confidential` gives: every value read from the field carries at least
  it. The _write ceiling_ is the floor joined with what
  `MaxConfidentiality` allows: a value written to the field has a label
  that flows to it. A flow into a field is checked against the write
  ceiling, and "the destination's label" in PLAN-78 and PLAN-84 means that.
  A relation whose floor is public and whose ceiling is a team's label
  takes a value with the team's label.
- **PLAN-79.** The verdict is the kernel's. The compiler passes the
  derivations and the declared policies, in the portable policy
  representation, to the kernel's flow decision
  ([CORE-99](04-core-execution.md#the-entry-points)) and reports the
  answer. The compiler holds no rule about which label flows to which.
- **PLAN-80.** A site is an error when the kernel refuses it on every path
  that reaches it. The error names the site, each influence the refusal
  depends on with its kind, its location, and its chain of calls, the
  readers of the source and of the destination in the words of the author's
  declarations, and at least one rewrite: a destination whose readers are
  the source's readers, or a decision taken from a value the destination's
  readers may read. A site refused on some paths and allowed or undecided
  on others gets a notice naming a refused path. The analysis cannot tell
  whether that path can run. When a later observation makes the kernel
  refuse an earlier staged write at completion, a notice at that write
  identifies the observation. A loop has a path without a pass, unless its
  first pass always runs or its test is known. Where the number of passes is
  not known, one path stands for each number of further passes. The kernel
  can refuse a site on that path, but the path never shows that a site is
  allowed.
- **PLAN-81.** No annotation in source turns a flow diagnostic off. A flow
  is permitted only by a policy declaration to which the CFC specification
  gives that meaning, and such a declaration reaches the kernel like any
  other (PLAN-50).
- **PLAN-82.** The influences of every sink site are written to the plan's
  debug section, keyed by function and instruction. They take no part in
  execution or in the plan hash (PLAN-60). A refusal at run time records
  the function and instruction of its site
  ([LABEL-88](08-labels-and-policy.md#observations)), and a tool that has
  the debug section shows for it the same locations a compile error would
  have named.
- **PLAN-89.** The plan's interface states, for each handler and each
  collection bound to it, whether the handler reads the collection as a
  set, by point reads, or not at all (CORE-104), and the compiler's report
  shows it beside the handler's influences. A handler bound to a list that
  it reads only by point reads has the same verdicts, read set, and write
  set as the same handler given the row's reference.
- **PLAN-83.** A static verdict removes no check. A check is skipped at run
  time only where the verifier accepted the derivation (CORE-47). A plan
  compiled with this analysis turned off, or by another compiler, is
  allowed and refused at run time exactly as one compiled with it.
- **PLAN-84.** For a query or a view, the analysis covers what the result
  reveals apart from its values: which rows are members, their order, and
  their count. The source is PLAN-48's derivation of existence and order.
  The sink is the declared label of an exported output, a write by a rule
  or a handler that read the result, or an effect request computed from it.
  The influences are the predicates, the join keys, the order keys, the
  references followed, and the bounds of a window or an aggregate.
  An output is no write. If its type declares no readers, the compiler
  refuses no flow into it. The output carries the label of what it shows,
  and the kernel decides for each reader.
- **PLAN-85.** The analysis is part of the checker (PLAN-67). It needs type
  checking, resolution, and label derivation, and it needs no lowering and
  no engine. It reports on every body the checker accepts, so a handler is
  checked even when another body of its module is not yet in the language.
  A check without diagnostics does not establish an allowance. The checker
  can skip path enumeration when no fixed read floor can force a refusal.
  The detailed report identifies bodies where syntax or precision limits
  prevented a complete analysis. In such a body a site is an error when the
  kernel refuses it for the reads of all paths to it, taken together.
- **PLAN-86.** The compiler's flow decision is the kernel's and no other
  (PLAN-79). The native compiler checks patterns written in the
  compiled-row language (LANG-99).

### The interface

The interface is what another plan, a binding, or an installation needs to
know about a plan without reading its body.

- **PLAN-51.** The interface lists each exported output with its row type
  and its label derivation, each exported query with its parameters, each
  verb with its event type, the names of its arguments, its result type, its
  declared effects, and the requirements a caller has to meet, and each
  minimum interface the plan provides.
- **PLAN-103.** A row type records the scope of each field, and `presence` is
  one of the four. For a presence field the plan states the type of its value,
  its declared label, and its default. Each handler lists the presence fields
  it writes, beside the session-scope fields it reads (CLIENT-53), and each
  view marks the stage that reads a room's entries, which is its last
  (CLIENT-55). The verifier rejects a plan in which a rule, a stage that the
  server evaluates, an export, an index, or a handler that writes a stored
  field reads a room's entries. It rejects a presence field whose
  requirement names a handler or whose type LANG-130 excludes, and an
  instruction that writes an entry other than the session's own.
- **PLAN-104.** A guest declaration (LANG-133) adds its files to the bundle:
  the document, the script, and every file under the assets directory, each
  with its bytes unchanged. The compiler does not evaluate a guest's code or
  rewrite its bytes. It checks that each file is in the bundle and within the
  limits of PLAN-94, that the document and the script are valid UTF-8, and
  that the script parses as a classic browser script without module syntax
  (matching the inline `<script>` element a host builds). A tool that compiles
  files
  reads the declared files into the bundle with the modules (PLAN-90), so a
  check, a save, and a release carry a guest as its author built it, and no
  step of the engine builds one. The template holds a _guest node_ for each
  place a guest is placed. A guest node states each input with its type, each
  verb with its event type and the bound handler or field reference its
  attribute names (PLAN-97), each presence member with its field, whether
  `self` and `participants` are given and with which fields, the grants the
  declaration states, the version of the bridge
  ([CLIENT-98](09-client-and-rendering.md#guest-frames)), and each file with
  its specifier, its SHA-256 hash, its size, and its media type, which a fixed
  table gives from the specifier's extension. A plan's hash therefore covers a
  guest's code and its grants. The gesture names that plan hash
  (CLIENT-70). The verifier
  rejects a guest node whose bindings do not have the types the node states,
  whose verb binding is neither a bound handler nor a field reference, whose
  list names a file twice, or whose grants hold a name LANG-133 does not list.
  The check of a pattern prints, for each guest node, everything the guest is
  given, may send, and is granted.
- **PLAN-105.** An event issued once (LANG-136) is three parts of a plan that
  the plan marks as one _issue_: the derived value that computes the event and
  the key, the marker relation, and the rule
  ([EFFECT-61](10-effects-and-agents.md)). The verifier checks an issue as a
  whole. The issue states its scope. The rule's trigger is that derived value
  with the marker excluded. It reads no session-scope or presence field, and
  in the space scope no user-scope field. The rule fires for the latest state
  and has the principal that VIEW-90 gives an issue. Its handler writes the
  marker and sends one event to the verb the issue names, and does nothing
  else. The marker is owned by the instance or the row the call belongs to.
  For an `agent` call the issue also names the result's type and the response
  relation, and the handler's one request is to the harness's sink
  (EFFECT-62). A plan in which any other rule has the principal of an issue,
  or in which a derived value requests from a sink that is not repeatable, is
  rejected.
- **PLAN-121.** The value of a request in a derived position
  ([LANG-65](02-pattern-language.md)) is an instruction, `request(rule,
  rows, owner)`. It names the rule that sends the request, the stored rows
  that the request is made from, and the row it belongs to where the call is
  inside a `map` ([LANG-150](02-pattern-language.md)). The request's payload
  is computed only by the rule's own query, whose parameters from a caller are
  all references to stored rows. No instruction can state a payload. The
  verifier checks the type of each row, that the result has the type of the
  rule's responses, and that the function declares its read of the response
  relation. An installed plan can instead read a response through an input of
  its view, for which the server has no value and sends no request. The view
  then shows the default of that input, a pending response, until the pattern
  is compiled again.
- **PLAN-102.** An exported output whose value is a collection of rows is
  a view of those rows whether or not its expression ends in a `map`. An
  export of `rows.toSorted(compare).slice(a, b)`, or of a filter of a
  collection, has the collection's row type, and a client reads it by a
  window and subscribes to it as it does to any view
  ([READ-14](19-interface-and-reads.md)). It is never exported as one
  array value, so its length is not bounded by the elements a value may
  hold. A sort, a filter and a cut keep the identity of each row, so a
  reader of the same lineage that asks for references to these rows gets
  them (DATA-34).
- **PLAN-52.** For each exported query and each verb, the interface states
  counts of work: whether its work grows with the rows returned, with the
  changes since the last read, or with the size of a relation; the number of
  reference hops; the number of other spaces it reads; and the number of
  sequential round trips a client needs before its first result, which is
  one.
- **PLAN-53.** A count that grows with the size of a relation appears in the
  interface, so a gate can refuse a plan that has one on a path with a
  target.
- **PLAN-54.** Two versions of a plan are compared by their interfaces.
  Whether an upgrade keeps the promises of the earlier version is computed
  from the two, as
  [Designing verbs so they can change](../../history/plans/verb-evolution.md) asks.

### Plan identity

- **PLAN-55.** A plan has one canonical encoding, specified with the `ir`
  crate and independent of any compiler: sections in a fixed order, lists in
  the order this module gives them meaning, maps sorted by key bytes, each
  integer in one minimal form, each `Number` constant as its bits, and
  strings in the stored encoding of CORE-80, with no normalization. That
  encoding gives an unpaired surrogate bytes of its own, so two string
  constants that the language tells apart never have the same bytes. An
  encoder that replaces an unpaired surrogate, as the platform's UTF-8
  encoder does, is not used. A decoder refuses bytes that are not
  canonical.
- **PLAN-56.** A plan's identity is the SHA-256 hash of the canonical
  encoding of every section except `debug`. It covers what executes, the
  policies, the interface, the format version, and the execution profile.
  Re-encoding a plan in a different plan format gives it a new identity.
  A store upgrade preserves the canonical bytes of each plan still named
  by retained history (STORE-71).
- **PLAN-57.** The hash does not cover a file name, a file path, a
  diagnostic, a comment, a source location, or the compiler's version. The
  same source compiled under two paths has one hash.
- **PLAN-58.** The core computes the hash of a plan when it installs the
  plan and whenever it loads it from a store. It uses a plan only under the
  hash it computed. A hash that arrives with a plan is a claim and is
  compared, never trusted.
- **PLAN-59.** Nothing in a plan is called signed unless it carries a
  signature that something verifies.
- **PLAN-60.** Debug information is a separate section with its own hash,
  linked to the plan by the plan's hash. A plan runs the same with it and
  without it.

### Diagnostics

A diagnostic is an error or a notice. An error stops the build. A notice
reports a cost, a possible flow refusal, or an event that waits for the server,
and allows the build to proceed.

| Class | Reported when | Kind |
| --- | --- | --- |
| Outside the language | A statement, an expression, a declaration, or a JSX form is not in the language | Error |
| Unsupported method | A standard-library member is not in the table | Error |
| Unresolved type | A type is `any`, is asserted without proof, or is one the typing rules give an expression no type for (LANG-99) | Error |
| Type error | An expression's type is not assignable where it is used (LANG-104) | Error |
| Syntax error | A module's text does not parse as TypeScript and JSX | Error |
| Limit exceeded | A module, a bundle, a depth of nesting, or the compile's work is over a stated limit (PLAN-94) | Error |
| Unresolved name | A call, an identifier, a field, a component, an event target, or an import does not resolve | Error |
| Unresolved policy | A policy value does not resolve to a constant, or cannot be carried exactly | Error |
| Mixed numbers | An operation has operands of two numeric types | Error |
| Invalid presence or nullability | A required field has no value or default, a nonnullable field receives `null`, or a nullable expression is an order key without narrowing (LANG-96, CORE-91) | Error |
| Ambiguous absence | A field that may hold no value is read through a row that may not exist | Error |
| Write to a copy | An assignment to a binding destructured from a row | Error |
| Built identity | A reference would be made from data, or `issuer` or an identifier is assigned | Error |
| Effect in a derived value | A derived value, directly or through a helper, writes, sends, or enqueues an effect that is not repeatable | Error |
| Clock or randomness | `Date.now` outside a handler, `Math.random` or a timer anywhere; the event's time read in a derived value | Error |
| Changing capture | A closure captures a variable assigned after the closure is created | Error |
| Untraceable identity | A sub-pattern with state is applied to elements that cannot be traced to stored rows | Error |
| Forbidden skip | A read asks to skip withheld rows over a relation that does not allow it | Error |
| Requirement that cannot hold | A view gives an array that it makes to an input that requires a claim about one value, such as an author (LANG-91) | Error |
| Refused flow | A sink site's value, destination, or whether it runs carries a declared label that the kernel does not let flow to the site's declared destination, on every path to the site | Error |
| Blank control | A text control's `value` is a private field that the control never shows (CLIENT-62) | Error |
| Flow refused on a path | Some reaching paths are refused and others allowed or undecided, or a later observation causes a refusal at completion | Notice |
| Handler of a part that cannot run | A page draws a sub-pattern with a handler that uses a field which the sub-pattern would store or which the page passes (DATA-36). The notice excludes an omitted session field, an omitted scalar field with a default or an optional value, and a stored field passed directly from the page to a part that the server can compose. | Notice, until a page can draw such a sub-pattern |
| Lock change | The compile would change the lock | Error, unless asked to update |
| Recomputed over an unbounded collection | An `Apply` has an input with no bound | Notice |
| No index | A filter or an order has no index to serve it | Notice |
| Event without a prediction | The client cannot predict the handler of an event binding ([CLIENT-50](09-client-and-rendering.md)) | Notice |

- **PLAN-61.** Every path through the compiler's lowering ends in an emitted
  node or in an error with a location. No path returns a placeholder: not
  an empty string, not a null constant, not a default operand, not the left
  operand of an operator it does not know, not a guessed field position,
  not a different target, and not a fixed value for the time.
- **PLAN-62.** The lowering is written so that the Rust compiler checks
  this: each `match` over the kinds of a syntax node names every kind and
  has no wildcard arm. A kind that a new version of the parser adds
  therefore fails the build until it is lowered or made an error.
- **PLAN-63.** An error names the construct, gives the file, line, and
  column, and where one exists gives the typed rewrite that is in the
  language.
- **PLAN-64.** The plan's interface records cost notices as counts of
  work. Every notice of a build appears once in the compiler response and in
  the corresponding plan's debug section (PLAN-60), in the order of their
  places in the source. The compiler manifest records the bundle's count of
  flow notices in `flowNotices` when nonzero. A replayed installation receipt
  need not reproduce compiler notices.
- **PLAN-65.** A JSX attribute, a JSX child, and an event binding are held
  to the same rule as a function body. A style object, an event other than
  a click, and a handler with a block body are each lowered completely or
  are errors.
- **PLAN-66.** There is no node that stands for code the compiler could not
  lower, and no option of the core that loads a plan with such a node.

### The checker

Stage 2 is also a program of its own, the _checker_. It needs no engine and
is the first part of the compiler to exist.

- **PLAN-67.** The checker and the compiler's stage 2 are the same code. A
  module the checker accepts is a module whose every body the lowering
  accepts.
- **PLAN-68.** The checker reports every construct outside the language in
  one run, each with its location, its class, and its typed rewrite.
- **PLAN-69.** The checker's result for a module is accepted or rejected as
  a whole. A module is accepted when every body reachable from its pattern
  is accepted. Counts per function are reported beside the count of whole
  modules and never in its place.
- **PLAN-70.** A test of the checker compares its verdict with the result of
  compiling and running the same input. No test pins a verdict on input the
  lowering cannot compile.

### The census

The language census runs the native compiler over every pattern written in
the language and counts which ones compile to a plan that runs.

- **PLAN-71.** A census has no classifier of its own. Its figures are
  counts of its checker's own results.
- **PLAN-72.** A census counts each executable body exactly once,
  including a handler or a derived value declared inside a pattern
  function. A test asserts the total against an independent count of the
  bodies in a fixture.
- **PLAN-73.** A census fails when it is given no files, and its report
  states which directories it read.
- **PLAN-74.** The census reports acceptance or rejection per module and
  groups rejected constructs by class.
- **PLAN-75.** For each module it accepts, the language census runs the
  plan verifier, so "accepted" means the plan can be installed.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A construct the compiler does not know becomes a null, an empty string, or nothing, and the compile reports no error | PLAN-1, PLAN-61, PLAN-62 | T-PLAN-1, T-PLAN-2 | C-019, C-020, C-031 |
| An unknown field on a row is given a storage position by hashing its name | PLAN-15, PLAN-61 | T-PLAN-1 | C-021 |
| An unknown operator returns its left operand, and a call on an unknown receiver is applied to another relation | PLAN-61 | T-PLAN-1 | C-022, C-023 |
| A clock read with no binding becomes a fixed constant | PLAN-61, the "Clock or randomness" diagnostic | T-PLAN-1, T-LANG-15 | C-024, A-002 |
| JSX values and event attributes the compiler does not know are dropped, and an imported component becomes an empty element | PLAN-18, PLAN-65 | T-PLAN-9 | C-025, B-111 |
| An object literal evaluates to its last property, and a helper with an early return becomes a null | PLAN-32, PLAN-61 | T-PLAN-1 | C-026, C-027 |
| An existing pattern compiles with no diagnostics into a plan with no handlers, and its buttons name handlers that do not exist | PLAN-1, PLAN-18, PLAN-75 | T-PLAN-2, T-PLAN-9 | C-028, C-029 |
| A partly implemented input form emits functions with nothing that uses them | PLAN-1, PLAN-67 | T-PLAN-2 | C-030 |
| A fallback node stands for code that nothing executes, and whether a plan runs depends on a mode | PLAN-66 | T-PLAN-2 | C-032, B-032, A-086, A-087 |
| The compiler's check for writes in derived values misses some write methods, so it passes a plan the verifier refuses | PLAN-5, PLAN-7 | T-PLAN-8 | C-033, B-034, A-001 |
| A coverage figure comes from a second classifier that never calls the compiler | PLAN-67, PLAN-71, PLAN-75 | T-PLAN-12 | C-034, C-035, B-037, B-136, A-093 |
| The census resolves names through a per-file table, classifies a write by its method name, reports 100 percent for no input, and skips nested bodies | PLAN-4, PLAN-5, PLAN-72, PLAN-73 | T-PLAN-12 | B-035, B-036, B-038, B-039 |
| Compiler tests check the shape of the output and never run it | PLAN-28, PLAN-70, PLAN-75 | T-PLAN-2, T-PLAN-3 | C-036 |
| Constructs outside the language have almost no tests | PLAN-61 | T-PLAN-1 | C-037 |
| "No application knowledge in the engine" is tested by a list of forbidden words | PLAN-4 | T-PLAN-4, T-PLAN-11 | C-038, A-022 |
| The compiler supports what the example patterns use and nothing else | PLAN-28 | T-PLAN-1, T-PLAN-11 | C-039 |
| The plan's hash covers a file name and diagnostics, is canonical only for one compiler, and is never recomputed | PLAN-55 to PLAN-58 | T-PLAN-5, T-PLAN-6 | C-040, C-063 |
| A plan called signed carries no signature | PLAN-59 | T-PLAN-6 | C-040, A-071 |
| A plan has no format version, and its execution profile is a placeholder | PLAN-13 | T-PLAN-6 | C-041, A-095 |
| The check on skipping withheld rows looks at one kind of relation, or at the wrong side of a join | PLAN-27 | T-PLAN-7 | C-042, A-003 |
| The compiler computes an analysis that nothing reads, and derives no output label | PLAN-6, PLAN-47, PLAN-48 | T-PLAN-10 | C-043 |
| A projection runs on every row before a window keeps fifty | PLAN-20, and the reordering in [Queries, views, and rules](07-queries-views-and-rules.md) | T-PLAN-3 | C-044 |
| A plan section is emitted and nothing reads it | The plan's table of sections | T-PLAN-14 | C-045 |
| A construct that chooses a path on a confidential value is lowered without the branch being recorded | PLAN-32, and the branch label in [Labels and policy](08-labels-and-policy.md#labels-inside-a-function) | T-PLAN-13 | B-028 |
| A policy given through a constant the compiler cannot resolve is left out | PLAN-50, the "Unresolved policy" diagnostic | T-PLAN-10 | B-029 |
| A mixed integer and floating-point operation has an operand replaced by zero | PLAN-38, PLAN-61 | T-PLAN-1 | B-030 |
| A pattern's own type alias, a helper's name, a relation's name, or the first integer field selects compiler behavior | PLAN-4, PLAN-16 | T-PLAN-4 | B-031, B-033, C-140 |
| Three policy wrappers become one flag, and others are treated as transparent | PLAN-50 | T-PLAN-10 | B-056, B-057, B-055 |
| The verifier can check only one function, because the plan carries no row types across edges | PLAN-14, PLAN-15 | T-PLAN-8 | B-048, C-047 |
| The representation is called single-assignment and redefines registers, so a value keeps an old label across an arm that did not assign it | PLAN-30, PLAN-33 | T-PLAN-13 | C-048, B-049 |
| The representation does not say what a suspended read or a retry preserves | PLAN-41, PLAN-42 | T-PLAN-15 | B-049 |
| An effect reached through a helper is not declared | PLAN-45 | T-PLAN-8 | B-113 |
| A view has two encodings, and its readers disagree about which is used | PLAN-17 | T-PLAN-9 | C-156 |
| A field's meaning changes when a declaration moves, or a compiler change renumbers a pattern | PLAN-8 to PLAN-12 | T-PLAN-16 | A-193 |
| A cost that grows with a relation is accepted without anyone seeing it | PLAN-24, PLAN-52, PLAN-53, PLAN-64 | T-PLAN-17 | A-062, A-076 |
| A language restriction is adopted that gives the runtime no static knowledge | PLAN-45, PLAN-25, PLAN-26 | T-PLAN-8 | A-029 |
| A flow the declarations forbid is found only when an event is refused at run time, and the refusal does not say which read caused it | PLAN-76 to PLAN-82, LABEL-88 | T-PLAN-19, T-PLAN-20, T-LABEL-28 | B-171, B-172 |
| A check done ahead of time and the check done at run time are two implementations of one decision, and they disagree | PLAN-79, PLAN-83, CORE-99 | T-PLAN-21 | B-173, B-053 |
| A query's membership, order, or count carries what its values do not, and no check names the predicate that carried it | PLAN-48, PLAN-84 | T-PLAN-22 | B-174 |
| A site is numbered by its position in a declaration, so adding one above it moves another site's state to it | PLAN-12 | T-LIFE-1 | D-026 |
| Two string constants that differ only in an unpaired surrogate get the same canonical bytes, and two plans get one hash | PLAN-55 | T-PLAN-23 | D-011 |
| A branch's label is dropped at the join on the evidence of a list of assigned values, and an early return, a fault, a value changed in place, or a difference in fuel leaks the condition | PLAN-40 | T-CORE-4 | D-017 |
| A destination has one declared label, so a field whose floor is public and whose ceiling is a team's refuses the team's writes | PLAN-87 | T-PLAN-19 | D-018 |

## Tests

- **T-PLAN-1. Every construct lowers or is an error.** For each syntax kind
  of TypeScript and JSX, and each member of the standard-library types,
  there is a fixture. The fixture compiles and gives its stated value, or
  it fails with an error of the stated class at the stated location. A
  generator of well-typed programs runs the same test on programs nobody
  wrote. The fixtures include an array literal, element access, a `switch`,
  a `try`, a closure, an unknown method, an object literal, a helper with an
  early return, `1 + 0.5`, and a mixed `number` and `bigint` sum.
- **T-PLAN-2. The corpus.** Every pattern in the tree that is written in
  the language is given to the compiler. Each is rejected with errors, or
  its plan passes the verifier. No pattern compiles to
  a plan that does not run. A pattern of the Cell runtime given to the
  compiler is rejected with an error at its first import that is neither a
  module of its bundle nor the authoring module.
- **T-PLAN-3. Shapes equal recomputation.** For each row of the lowering
  table, the recognized operator and the `Apply` form of the same source
  give the same rows, order, and labels on generated collections.
- **T-PLAN-4. Renaming and reordering.** Renaming every helper, type alias,
  row type, and field (with the lock updated), and reordering every
  declaration, gives a plan with the same behavior on a generated sequence
  of events. Giving a pattern's own type the spelling of a policy type
  changes nothing. Importing a function of the authoring module under
  another name, or through an export of one of the pattern's own modules,
  gives the same plan hash.
- **T-PLAN-5. Determinism.** The same source and lock compiled in two
  directories on two machines give identical bytes. Adding a comment or
  moving the file gives the same hash. Changing one instruction gives
  another.
- **T-PLAN-6. Identity at load.** A plan whose bytes were changed after
  hashing, a plan with a non-canonical encoding, a plan with an unknown
  format version, and a plan with an unknown execution profile are each
  refused at installation. A plan runs the same with and without its debug
  section.
- **T-PLAN-7. Skipping.** A read that skips over a relation that forbids it
  fails to compile when the relation is a record, when it is a statement,
  and when it is on either side of a join.
- **T-PLAN-8. The verifier agrees.** Every plan the compiler emits in these
  tests passes the plan verifier. For each declared read, write, creation,
  effect, and send, a fixture that reaches it only through two levels of
  helper declares it. A fixture with a write in a derived value fails in
  the compiler, with each write method in turn.
- **T-PLAN-9. Views.** An unresolved component, an unsupported event
  attribute, a handler with a block body, and a style object each compile
  completely or fail with an error. Every event binding in every emitted
  template names a handler in the plan, a verb reference, or a field
  reference, and each handler so named is marked bound. The server's
  first frame and the client's rendering of one template show the same
  elements. In a list with a conditional button, put `null` first and
  then last (LANG-52). For each order, only the buttons on the selected
  view arms appear, and each submits its own item's value.
- **T-PLAN-10. Policy and labels.** For each CFC authoring type, a fixture
  compiles to the expected canonical policy. A policy through an unresolved
  constant fails. Each query's membership derivation includes the labels of
  its predicates, join keys, and order keys.
- **T-PLAN-11. A pattern from outside.** A set of patterns written by a
  tester from this specification alone, with no knowledge of the compiler's
  source, compiles and passes its pattern tests, or fails with errors the
  specification predicts. Changing only a ranking term in a pattern's
  source, with the same stored rows and the same core, changes the order
  the view returns.
- **T-PLAN-12. The census.** On a fixture with a known number of bodies,
  including nested ones, each census counts each body once. On no files it
  fails. Its counts equal the counts of its checker's results on the same
  files.
- **T-PLAN-13. Branches.** For each construct of PLAN-32, a handler that
  chooses a path on a field the caller may not read, and then writes,
  returns, or faults, passes the paired-worlds test. A local assigned in
  only one arm of such a branch passes it as well.
- **T-PLAN-14. Sections.** For each section of the plan, a pattern that uses
  it is compiled, installed, and run to a result that depends on the
  section.
- **T-PLAN-15. Staging.** A handler that creates three rows, sends an event,
  enqueues an effect, and then faults leaves no row, no identifier, no
  event, and no effect. The same handler, retried as the same event, mints
  the same identifiers.
- **T-PLAN-16. The lock.** Renaming a field without updating the lock fails.
  With the lock updated, stored rows read under the new name. A removed
  field's identifier is not given to a new field. Reformatting a module
  changes no site.
- **T-PLAN-17. Costs.** A derived value with no recognized shape over an
  unbounded collection compiles with a notice, and the plan's interface
  states that its work grows with the relation.
- **T-PLAN-18. Compile time.** The results script reports the time to
  compile and to verify each workload pattern, cold and after a one-line
  change, at one commit.
- **T-PLAN-19. Three flows.** A handler that writes a constant to a field
  everyone may read, only when a confidential row exists, fails to compile,
  and the error names the lookup and the write. A handler whose write the
  declarations permit compiles with no diagnostic. A handler whose write is
  legal for some callers compiles, and for each of a set of callers the
  reference interpreter and the executor give the same decision. Each
  refusal among them records a site whose influences in the debug section
  name the same lookup.
- **T-PLAN-20. Kinds of influence.** One fixture each for a confidential
  value written, a confidential value that selects the destination, and a
  confidential value that decides whether the site runs through an `if`, a
  `switch`, a loop bound, a `break`, a `continue`, an early return, and a
  `throw`. In each, the read is also placed two calls down in a helper.
  Every error names the read's own line and the chain of calls. Renaming
  the helpers changes no report.
- **T-PLAN-21. Static verdicts hold.** Over generated handlers and
  generated declarations, a site the compiler reports as refused is refused
  by the reference interpreter in every generated state that reaches it,
  and a site it reports as allowed is never refused. Compiling the same
  sources with the analysis off changes no outcome of any event.
- **T-PLAN-22. What a query reveals.** A count, a filter, and an order over
  confidential rows, each reaching an output whose type declares a reader who
  may not read the rows, produce a diagnostic that names the aggregate, the
  predicate, or the order key.
- **T-PLAN-23. Strings in the canonical encoding.** Two plans that differ
  only in one string constant, an unpaired surrogate in one and the
  replacement character in the other, have different canonical bytes and
  different hashes, in the compiler, the native build, and the WebAssembly
  build. Each constant decodes to the string it was.
- **T-PLAN-24. The compiler as a function.** A compile run with an empty
  environment, in an empty directory, and with no network gives the bytes
  T-PLAN-5 expects. An import of a specifier the bundle lacks, a specifier
  with a `..` segment, and a module that no import reaches each fail with
  an error that names the import or the module. A module over the size
  limit, a bundle over the module count, an expression nested past the
  depth limit, and a compile past its work budget each end in "Limit
  exceeded", and the process that ran them compiles the next bundle. A
  generator of arbitrary bytes and of mutated modules runs for a stated
  time and causes no panic. A build of the compiler with a wildcard arm
  added to a `match` over syntax kinds fails its lint.

- **T-PLAN-26. Files in a bundle.** A bundle with a guest's document, script,
  and three assets has one identity, and changing one byte of one asset
  changes the identity, the guest node's hash for that file, and the plan's
  hash. A bundle with no guest has the identity it has with an empty list of
  files. A file over the limit and a bundle over the number of files end in
  "Limit exceeded" before the compiler reads a module. Compiling a stored
  bundle again gives the same guest node, byte for byte. Generated plans whose
  guest node binds a verb to an unbound handler, states a type its binding
  lacks, or names a file twice are each rejected by the verifier.
- **T-PLAN-25. Declared indexes.** For each row of PLAN-101's table, a
  source that has the shape compiles to a plan that declares the index
  the row states and no other, and the plan's interface names each with
  its expression. Two shapes whose keys nest declare one index where the
  further fields of the longer key carry the labels of the shorter one's,
  and two where a further field has a label of its own. A
  source whose filter compares no field for equality declares none and
  carries the notice of VIEW-11. Two patterns of a source that read a shared
  list by different keys declare the same indexes, each plan reads the one
  with its own key, and the entry's keep their numbers. A row that an
  instance of either pattern writes is found through the indexes of both.

## Interfaces to other modules

- [Pattern language](02-pattern-language.md) defines what the compiler
  accepts.
- [Core execution](04-core-execution.md) defines the meaning of the function
  representation, the verifier's checks, fuel, and the operation library
  that `lib` instructions name. The `ir` crate holds the plan's types, its
  canonical encoding, and the bundle's.
- [Data model](05-data-model.md) defines relations, references, instances,
  bindings, and the identity of an element.
- [Store and commit](06-store-and-commit.md) stores plans in the `plans`
  table and maps field identifiers to stored positions.
- [Queries, views, and rules](07-queries-views-and-rules.md) defines each
  operator, reorders queries, and checks a view's inputs.
- [Labels and policy](08-labels-and-policy.md) defines the portable policy
  representation, decides whether a static derivation is accepted, decides
  every flow the static check asks about, and says who may see the site of
  a refusal.
- [Client and rendering](09-client-and-rendering.md) defines the template.
- [Effects and agents](10-effects-and-agents.md) defines effect nodes.
- [Lifecycle and migration](13-lifecycle-and-migration.md) defines what a
  change to the lock does and compares two interfaces.
- [Verification](14-verification.md) defines plain evaluation and the
  paired-worlds test.

## Open questions

- **How precise the static check should be about paths.** PLAN-80 makes a
  site an error only when every path to it is refused. Whether a site
  refused on some paths should also stop the build is for the owner, after
  the census shows how many such sites the tree has.
- **Suggested rewrites.** PLAN-80 names two. Whether the compiler should
  also name the policy declaration that would permit the flow, where the
  specification has one, is not decided.
- **What a lineage is.** A lock names its lineage, and a bundle saved with
  no lineage starts one (LIFE-57). The default is that the compiler derives
  the new lineage's identifier from entropy passed as an option of the
  compile, so that the compiler stays a function of its input (PLAN-90).
  Whether a lineage should instead be minted by the space, as a row's
  identity is, has to agree with [Data model](05-data-model.md).
- **The canonical encoding's byte format.** PLAN-55 states its properties.
  The format itself is written with the `ir` crate.
- **Structured control flow against a flat form.** PLAN-32 chooses
  structured control because a branch's extent is then explicit, which the
  verifier and a later compiler to WebAssembly both use. A flat form with
  basic blocks would be smaller to decode.
- **Whether a notice has to be acknowledged.** A cost notice does not stop a
  build. A gate on the interface's counts may be enough.
- **How much of the lowering table is needed.** Each row is one more thing
  to keep equal to recomputation. Rows are added when a count of work on a
  workload requires them.
- **Compile time.** No target is set here. A target, if one is needed,
  belongs in [Targets and measurement](01-targets-and-measurement.md).
- **A WebAssembly build of the compiler.** PLAN-90 leaves the compiler
  nothing of the operating system to depend on, so it can be built for a
  browser or for a JavaScript tool. No requirement asks for that build,
  and neither build of the core contains the compiler (CORE-106).
- **The compiler's limits.** The limits and the budget of PLAN-94 are set
  from the rewritten patterns and the chat extensions, with a stated
  margin, when the compiler first compiles them.
