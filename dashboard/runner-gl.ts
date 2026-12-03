/**
 * Draws the runners page's balls with WebGL: every ball in one draw call, a
 * square of two triangles for each, which its fragment shader cuts to a
 * circle with a smooth edge, cuts its generation's pattern out of it, and,
 * for a ball in a heap, cuts it to the rounded box of its pool, so that a
 * board of thousands of balls takes a fraction of a frame. Where WebGL 2 is
 * not available, or cannot be set up, it draws the same balls with a 2D
 * context, a path for each color.
 *
 * Everything here runs in the browser, handed to it by name by
 * runners-page.ts, so the class uses only its own members.
 */

/** A rounded box a ball is clipped to, in pixels on the canvas. */
export interface Clip {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly radius: number;
}

/**
 * Draws circles on a canvas: `add()` each, then `draw()` them all, which
 * clears what was drawn before. A WebGL context lost while the page is open
 * is set up again when the browser restores it.
 */
export class BallRenderer {
  #canvas: HTMLCanvasElement;
  #gl: WebGL2RenderingContext | null = null;
  #program: WebGLProgram | null = null;
  #buffer: WebGLBuffer | null = null;
  #viewport: WebGLUniformLocation | null = null;
  #scale: WebGLUniformLocation | null = null;
  #data = new Float32Array(12 * 256);
  #count = 0;
  #colors = new Map<string, readonly [number, number, number]>();
  #fallback: { x: number; y: number; r: number; color: string; generation: number; clip: Clip | null }[] = [];

  /** Constructs an instance that draws on `canvas`. */
  constructor(canvas: HTMLCanvasElement) {
    this.#canvas = canvas;
    const gl = canvas.getContext("webgl2", {
      premultipliedAlpha: true,
      antialias: false,
      preserveDrawingBuffer: true,
    });
    if (gl === null) return;
    if (!gl.isContextLost() && !this.#tryPreparing(gl)) return;
    this.#gl = gl;
    // A context the browser takes away, as after the GPU resets, is asked
    // back, and set up again once it is restored.
    canvas.addEventListener("webglcontextlost", (event) => event.preventDefault());
    canvas.addEventListener("webglcontextrestored", () => this.#tryPreparing(gl));
  }

  /**
   * Helper for the constructor, which sets up `gl`, and returns whether it
   * could. WebGL that cannot draw, as when a driver refuses the shaders,
   * gives way to the 2D context, on a canvas of its own, since a canvas keeps
   * the context it first gave.
   */
  #tryPreparing(gl: WebGL2RenderingContext): boolean {
    try {
      this.#prepare(gl);
      return true;
    } catch (error) {
      console.error("runners page: drawing with WebGL failed:", error);
      const canvas = this.#canvas;
      const fresh = document.createElement("canvas");
      for (const { name, value } of canvas.attributes) fresh.setAttribute(name, value);
      canvas.replaceWith(fresh);
      this.#canvas = fresh;
      this.#gl = null;
      return false;
    }
  }

  /** Whether it draws with WebGL. */
  get accelerated(): boolean {
    return this.#gl !== null;
  }

  /**
   * Adds a circle centered at `x`, `y` on the canvas with radius `r`, in
   * `color`, as `#rrggbb`, drawn as `BallRenderer.path()` draws a ball of
   * `generation`, and cut to `clip` when given.
   */
  add(x: number, y: number, r: number, color: string, generation: number, clip: Clip | null): void {
    if (this.#gl === null) {
      this.#fallback.push({ x, y, r, color, generation, clip });
      return;
    }
    if ((this.#count + 1) * 12 > this.#data.length) {
      const grown = new Float32Array(this.#data.length * 2);
      grown.set(this.#data);
      this.#data = grown;
    }
    let rgb = this.#colors.get(color);
    if (rgb === undefined) {
      const value = parseInt(color.slice(1), 16);
      rgb = [(value >> 16 & 255) / 255, (value >> 8 & 255) / 255, (value & 255) / 255];
      this.#colors.set(color, rgb);
    }
    const data = this.#data;
    const at = this.#count * 12;
    data[at] = x;
    data[at + 1] = y;
    data[at + 2] = r;
    data[at + 3] = rgb[0];
    data[at + 4] = rgb[1];
    data[at + 5] = rgb[2];
    data[at + 6] = clip ? clip.x : -1e6;
    data[at + 7] = clip ? clip.y : -1e6;
    data[at + 8] = clip ? clip.x + clip.width : 1e6;
    data[at + 9] = clip ? clip.y + clip.height : 1e6;
    data[at + 10] = clip ? clip.radius : 0;
    data[at + 11] = generation;
    this.#count++;
  }

  /**
   * Clears the canvas, sized to `width` by `height` pixels at `scale` device
   * pixels a pixel, and draws every circle added since the last call.
   */
  draw(width: number, height: number, scale: number): void {
    const canvas = this.#canvas;
    const pixelsWide = Math.round(width * scale);
    const pixelsHigh = Math.round(height * scale);
    if (canvas.width !== pixelsWide || canvas.height !== pixelsHigh) {
      canvas.width = pixelsWide;
      canvas.height = pixelsHigh;
    }
    const gl = this.#gl;
    if (gl === null) {
      this.#drawFallback(width, height, scale);
      return;
    }
    gl.viewport(0, 0, pixelsWide, pixelsHigh);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    if (this.#count > 0 && this.#program !== null) {
      gl.useProgram(this.#program);
      gl.uniform2f(this.#viewport, width, height);
      gl.uniform1f(this.#scale, scale);
      gl.bindBuffer(gl.ARRAY_BUFFER, this.#buffer);
      gl.bufferData(gl.ARRAY_BUFFER, this.#data.subarray(0, this.#count * 12), gl.STREAM_DRAW);
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, this.#count);
    }
    this.#count = 0;
  }

  /**
   * Helper for `draw()`, which draws the circles with the 2D context, those
   * of each color as one path. No ball's outline winds a negative number of
   * times round any point, so filled together they cover what each covers.
   */
  #drawFallback(width: number, height: number, scale: number): void {
    const context = this.#canvas.getContext("2d")!;
    context.setTransform(scale, 0, 0, scale, 0, 0);
    context.clearRect(0, 0, width, height);
    const groups = new Map<Clip | null, Map<string, Path2D>>();
    for (const ball of this.#fallback) {
      let colors = groups.get(ball.clip);
      if (colors === undefined) {
        colors = new Map();
        groups.set(ball.clip, colors);
      }
      let path = colors.get(ball.color);
      if (path === undefined) {
        path = new Path2D();
        colors.set(ball.color, path);
      }
      path.addPath(BallRenderer.path(ball.x, ball.y, ball.r, ball.generation));
    }
    for (const [clip, colors] of groups) {
      context.save();
      if (clip) {
        context.beginPath();
        context.roundRect(clip.x, clip.y, clip.width, clip.height, clip.radius);
        context.clip();
      }
      for (const [color, path] of colors) {
        context.fillStyle = color;
        context.fill(path);
      }
      context.restore();
    }
    this.#fallback = [];
  }

  /**
   * Helper for the constructor, which compiles the shaders and describes
   * each circle's twelve numbers to them: where its center is, its radius,
   * its color, its clip's edges and corner radius, and its generation. The
   * fragment shader cuts the same pattern out of a ball that
   * `BallRenderer.path()` does.
   */
  #prepare(gl: WebGL2RenderingContext): void {
    const vertex = `#version 300 es
      layout(location = 0) in vec3 circle;
      layout(location = 1) in vec3 color;
      layout(location = 2) in vec4 clipEdges;
      layout(location = 3) in vec2 clipRadius;
      uniform vec2 viewport;
      uniform float scale;
      out vec2 local;
      out vec2 page;
      out float radius;
      out vec3 tint;
      out vec4 edges;
      out float corner;
      out float generation;
      void main() {
        vec2 corners[4] = vec2[](vec2(-1, -1), vec2(1, -1), vec2(-1, 1), vec2(1, 1));
        vec2 offset = corners[gl_VertexID] * (circle.z + 1.0 / scale);
        page = circle.xy + offset;
        local = offset;
        radius = circle.z;
        tint = color;
        edges = clipEdges;
        corner = clipRadius.x;
        generation = clipRadius.y;
        gl_Position = vec4(page / viewport * vec2(2, -2) + vec2(-1, 1), 0, 1);
      }`;
    const fragment = `#version 300 es
      precision highp float;
      uniform float scale;
      in vec2 local;
      in vec2 page;
      in float radius;
      in vec3 tint;
      in vec4 edges;
      in float corner;
      in float generation;
      out vec4 result;
      void main() {
        float inside = clamp((radius - length(local)) * scale + 0.5, 0.0, 1.0);
        float pattern = 1.0;
        if (generation >= 0.5 && generation < 1.5) {
          pattern = clamp((length(local) - radius * 0.5) * scale + 0.5, 0.0, 1.0);
        } else if (generation >= 1.5) {
          float ring = min(max(radius * 0.2, 1.0), radius * 0.5);
          float rim = clamp((length(local) - radius + ring) * scale + 0.5, 0.0, 1.0);
          float right = clamp(local.x * scale + 0.5, 0.0, 1.0);
          float below = clamp(local.y * scale + 0.5, 0.0, 1.0);
          float filled = generation < 2.5 ? 1.0 - right : right * below + (1.0 - right) * (1.0 - below);
          pattern = max(rim, filled);
        }
        vec2 middle = (edges.xy + edges.zw) * 0.5;
        vec2 extent = (edges.zw - edges.xy) * 0.5 - vec2(corner);
        vec2 beyond = abs(page - middle) - extent;
        float outside = length(max(beyond, 0.0)) + min(max(beyond.x, beyond.y), 0.0) - corner;
        float clipped = clamp(0.5 - outside * scale, 0.0, 1.0);
        float alpha = inside * clipped * pattern;
        if (alpha <= 0.0) discard;
        result = vec4(tint * alpha, alpha);
      }`;
    const compile = (type: number, source: string) => {
      const shader = gl.createShader(type)!;
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
        throw new Error(`a runner board shader did not compile: ${gl.getShaderInfoLog(shader)}`);
      }
      return shader;
    };
    const program = gl.createProgram()!;
    gl.attachShader(program, compile(gl.VERTEX_SHADER, vertex));
    gl.attachShader(program, compile(gl.FRAGMENT_SHADER, fragment));
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      throw new Error(`the runner board's shaders did not link: ${gl.getProgramInfoLog(program)}`);
    }
    this.#program = program;
    this.#viewport = gl.getUniformLocation(program, "viewport");
    this.#scale = gl.getUniformLocation(program, "scale");
    this.#buffer = gl.createBuffer();
    const vertexArray = gl.createVertexArray();
    gl.bindVertexArray(vertexArray);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.#buffer);
    const stride = 12 * 4;
    const attribute = (location: number, size: number, offset: number) => {
      gl.enableVertexAttribArray(location);
      gl.vertexAttribPointer(location, size, gl.FLOAT, false, stride, offset * 4);
      gl.vertexAttribDivisor(location, 1);
    };
    attribute(0, 3, 0);
    attribute(1, 3, 3);
    attribute(2, 4, 6);
    attribute(3, 2, 10);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
  }

  //
  // Static members
  //

  /**
   * Returns the outline of a ball of `generation` centered at `x`, `y` with
   * radius `r`, to fill by the nonzero rule. Generation 0 is a plain disc.
   * Generation 1 is a ring, with a hole half as wide as the ball.
   * Generation 2 is the left half of the disc, and generation 3 and later
   * its top-left and bottom-right quarters, each with a thin ring round the
   * whole circle, so that it still reads as one ball. The ring is a tenth of
   * the ball's width or a pixel, whichever is wider, and at most a quarter of
   * the ball's width.
   */
  static path(x: number, y: number, r: number, generation: number): Path2D {
    const path = new Path2D();
    const circle = (radius: number, backwards: boolean) => {
      path.moveTo(x + radius, y);
      path.arc(x, y, radius, 0, 2 * Math.PI, backwards);
    };
    const sector = (from: number) => {
      path.moveTo(x, y);
      path.arc(x, y, r, from, from + (generation === 2 ? Math.PI : Math.PI / 2));
      path.closePath();
    };
    circle(r, false);
    if (generation === 1) circle(r / 2, true);
    if (generation >= 2) {
      circle(r - Math.min(Math.max(r / 5, 1), r / 2), true);
      sector(generation === 2 ? Math.PI / 2 : Math.PI);
      if (generation >= 3) sector(0);
    }
    return path;
  }
}
