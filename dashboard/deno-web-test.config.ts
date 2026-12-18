/**
 * Configures the browser `deno-web-test` launches for this package's browser
 * tests. Continuous integration runs as a user that cannot open Chrome's own
 * sandbox, so the flag that turns it off is passed there and nowhere else.
 *
 * The tests read back pixels the runners page draws. Continuous integration
 * runs on machines without a GPU, where Chrome draws 2D canvases on the CPU,
 * and its CPU rasterizer shades a shape's edges differently from its GPU one.
 * Every run draws 2D canvases on the CPU, so a run on a developer's machine
 * draws them as continuous integration does.
 */

const canvasOnCpu = "--disable-accelerated-2d-canvas";

const args = [canvasOnCpu];
if (Deno.env.get("CI")) {
  args.push("--no-sandbox");
  // GitHub's Linux runners have no GPU. Use ANGLE's software driver to run
  // the WebGL draw and context-loss tests with an actual WebGL context.
  if (Deno.build.os === "linux") {
    args.push("--use-gl=angle", "--use-angle=swiftshader");
  }
}

export default {
  args,
};
