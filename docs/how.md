# How it works

In the [bakery example](common/patterns/compiled.md), two people can see
the batch count. One of them has permission to record a batch. Follow
that button from source to the other person's screen.

## From source to a plan

The author declares the count in space scope, binds a handler to a
button and reads the count in a view. The [compiler](specs/compiled-row-runtime/03-compiler-and-plan.md)
can identify the state the handler updates and the column the view reads.
It emits a plan that the engine verifies. The view includes a template
with a place for the number. The browser can change that number without
receiving a copy of the space.

## From a click to a committed row

The client sends an [invocation](specs/compiled-row-runtime/20-invocation-and-outcomes.md)
over a signed session. The sequencer orders it with the other events in the
space. The engine checks authority and runs the handler. A successful
[commit](specs/compiled-row-runtime/06-store-and-commit.md) makes the new
count visible. Two accepted increments in sequence each read the result
of the preceding work. A refused attempt leaves the count unchanged.

## From a row to each viewer

Each client subscribes to a projection. [Label decisions](specs/compiled-row-runtime/08-labels-and-policy.md)
constrain which data a viewer can receive. The [renderer](specs/compiled-row-runtime/09-client-and-rendering.md)
applies the delta to the template. A reader can see the increment without
gaining permission to invoke the writer's handler.

Test both people with [actor scenarios](development/pattern-tests.md).
To verify the browser, open the instance on a [local deployment](development/LOCAL_DEV_SERVERS.md)
and check the count after a reload. The [conformance statement](specs/compiled-row-runtime/conformance-statement.md)
identifies the limits of the implemented checks.
