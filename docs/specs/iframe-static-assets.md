# Static assets for iframe guests

A pattern ships the guest's code and the assets it needs, such as images,
fonts and audio. The host creates the frame through `cf-iframe`. The browser
enforces the frame's content security policy, and the guest can fetch
nothing from the network. For example, a menu that shows a photograph ships the image with
the pattern instead of fetching it from a web server when the menu opens.

A guest receives application data through the fields and views the pattern
passes to it. The host tracks the labels of everything delivered to the
frame and checks outgoing messages, writes and broadcasts against their
join.

[Guest frames, CLIENT-74 through CLIENT-78](compiled-row-runtime/09-client-and-rendering.md#guest-frames)
defines the boundary and the bridge.
