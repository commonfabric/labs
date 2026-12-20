/**
 * Selects the UMD build because the sandbox runs a classic script and the
 * ES module build of Zustand reads `import.meta`.
 */

module.exports = require("npm:@xyflow/react@12.11.5");
