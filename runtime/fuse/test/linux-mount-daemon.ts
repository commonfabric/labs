/** Exercises native callbacks against two writable row exports. */
import { main, PROCESS_HOST } from "../mod.ts";
import { MountError } from "../row-mount/mod.ts";

const files = new Map([["/items/first", "one"], ["/items/second", "two"]]);
function read(path: string) {
  const value = files.get(path);
  if (value === undefined) throw new MountError("ENOENT");
  return value;
}

await main(Deno.args, {
  ...PROCESS_HOST,
  openMount: () =>
    Promise.resolve({
      close() {},
      release() {},
      getattr(path) {
        return Promise.resolve(
          path === "/" || path === "/items"
            ? { mode: 0o40500, size: 0 }
            : { mode: 0o100600, size: read(path).length },
        );
      },
      readdir(path) {
        return Promise.resolve(path === "/" ? ["items"] : ["first", "second"]);
      },
      read(path) {
        return Promise.resolve(read(path));
      },
      write(path, input) {
        read(path);
        const value = typeof input === "string"
          ? input
          : new TextDecoder().decode(input);
        files.set(path, value);
        console.log(
          JSON.stringify({ jsonPath: path.slice(1).split("/"), value }),
        );
        return Promise.resolve(input.length);
      },
      listxattr() {
        return Promise.resolve([]);
      },
      getxattr() {
        throw new MountError("ENODATA");
      },
      readlink() {
        throw new MountError("EINVAL");
      },
    }),
});
