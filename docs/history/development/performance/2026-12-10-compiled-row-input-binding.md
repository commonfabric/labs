---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Measure the first registered Common Fabric component binding against the same authored form with a native field."
---

# Cold Checklist form with the registered input

Two independently installed Checklist artifacts had the same executable plan
and lock. One template used a native text field and the other used the real
registered Lit `cf-input`. Both were mounted from the normal compiled client.
Each trial opened a new Chromium context on a disposable local server. For
eight rounds the order was native, component, component, native. A frame
observer recorded the first authoritative authored view whose inner input
had a nonzero bounding box. Script sizes below count response bodies;
the gzip column compresses each observed script separately.

| Field | Cold contexts | First usable input median | Range | Script bytes | gzip estimate |
| --- | ---: | ---: | ---: | ---: | ---: |
| Native input | 16 | 27.75 ms | 24.8–65.2 ms | 53,225 | 14,638 |
| Registered cf-input | 16 | 33.10 ms | 28.9–37.7 ms | 121,559 | 35,604 |

The component form loaded 20,966 more estimated gzip bytes. Direct tests of
the four starter workloads observed zero requests for the optional component
bundle. The trial used loopback, an already running process and one machine.
It did not measure a phone, WAN delivery, a production cache policy or other
components. The earlier M8.3 test covered composition, reset, one event per
gesture, the same mounted custom element through a write and convergence to a
separate reader. Those requirements and the separate first-screen budget guide
which component to bind next.
