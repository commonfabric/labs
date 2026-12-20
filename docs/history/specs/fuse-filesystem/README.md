---
status: historical
created: 2026-02-26
archived: 2026-12-15
reason: "The compiled row runtime replaces the Cell-based filesystem projection."
---

# FUSE Filesystem for Common Fabric Spaces

**Status:** Draft

A FUSE filesystem that exposes Common Fabric spaces and cells as a standard
filesystem. Read and write operations on files map to cell reads and writes.
Directory listings reflect space contents and JSON structure traversal.

## Document Map

- [1. Overview and Motivation](1-overview.md)
- [2. Path Scheme and Filesystem Layout](2-path-scheme.md)
- [3. JSON-to-Filesystem Mapping](3-json-mapping.md)
- [4. Read/Write Semantics](4-read-write.md)
- [5. Architecture](5-architecture.md)
- [6. Reactivity and Caching](6-reactivity.md)
- [7. Open Questions](7-open-questions.md)
- [8. Filesystem Projections (`[FS]`)](8-fs-projections.md)
- [9. CFC Annotations](9-cfc-annotations.md)
- [10. CFC Filesystem API Semantics](10-cfc-filesystem-api-semantics.md)
- [11. Entity Lookup, Enumeration, and Performance](11-entity-lookup-enumeration.md)
