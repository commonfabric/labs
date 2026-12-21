// @ts-check
/// <reference path="./scene.d.ts" />
// A WebGL 2 compositor for an ordered pass list, point data and reactive strings.
// Material source, colors, placement, typography and overlays belong to the scene.
class Surface {
  /** @param {HTMLElement} host @param {SceneData} asset @param {(node:SceneNode)=>void} activate */
  constructor(host, asset, activate) {
    this.host = host;
    this.activate = activate;
    this.canvas = document.createElement("canvas");
    host.append(this.canvas);
    const gl = this.canvas.getContext("webgl2", {
      alpha: false,
      antialias: false,
      preserveDrawingBuffer: true,
    });
    if (!gl) {
      throw Error(
        "WebGL 2 is unavailable. Try a browser with graphics acceleration enabled.",
      );
    }
    this.gl = gl;
    this.asset = asset;
    this.layout = asset.design.layout;
    this.passes = asset.design.passes.map((p) => this.program(p));
    /** @type {Map<number, ScenePoint>} */
    this.data = new Map();
    /** @type {number[]} */
    this.ids = [];
    this.zoom = 1;
    this.pan = [0, 0];
    this.hover = 0;
    this.time = 0;
    this.pause = matchMedia("(prefers-reduced-motion: reduce)").matches;
    this.touch();
    this.canvas.addEventListener(
      "webglcontextlost",
      () => fail("The graphics context was lost. Reopen the view."),
    );
    this.observer = new ResizeObserver(() => this.resize());
    this.observer.observe(host);
    this.resize();
    /** @param {number} now */
    this.frame = (now) => {
      if (this.disposed) return;
      if (!this.pause) {
        this.time += Math.min(0.1, (now - (this.last || now)) * .001);
        this.dirty = true;
      }
      this.last = now;
      if (this.dirty) {
        this.draw();
        this.dirty = false;
      }
      requestAnimationFrame(this.frame);
    };
    requestAnimationFrame(this.frame);
  }
  /** @param {ScenePass} pass */
  program(pass) {
    const gl = this.gl, program = gl.createProgram();
    for (
      const [type, file] of [[gl.VERTEX_SHADER, pass.vertex], [
        gl.FRAGMENT_SHADER,
        pass.fragment,
      ]]
    ) {
      if (typeof type !== "number" || typeof file !== "string") {
        throw Error("Invalid shader");
      }
      const s = gl.createShader(type);
      if (!s) throw Error("Shader unavailable");
      gl.shaderSource(s, this.asset.files[file]);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
        throw Error(file + " " + gl.getShaderInfoLog(s));
      }
      gl.attachShader(program, s);
      gl.deleteShader(s);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      throw Error(gl.getProgramInfoLog(program) ?? "Link failed");
    }
    /** @type {Record<string, WebGLUniformLocation | null>} */
    const loc = {};
    for (
      let i = 0;
      i < gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS);
      i++
    ) {
      const u = gl.getActiveUniform(program, i);
      if (!u) throw Error("Missing uniform");
      loc[u.name] = gl.getUniformLocation(program, u.name);
    }
    return { ...pass, program, loc };
  }
  resize() {
    const w = this.w = this.host.clientWidth,
      h = this.h = this.host.clientHeight;
    const ratio = Math.min(2, devicePixelRatio, 2400 / Math.max(1, w, h));
    this.canvas.width = Math.max(1, w * ratio);
    this.canvas.height = Math.max(1, h * ratio);
    this.embedded = getComputedStyle(this.host).position !== "absolute";
    this.small = w < this.layout.compactAt || h < 500;
    this.dirty = true;
  }
  /** @param {SceneNode[]} nodes */
  update(nodes) {
    this.ids = nodes.map((n) => n.value);
    const incoming = new Set(nodes.map((n) => n.value));
    for (const [id, pt] of this.data) {
      if (!incoming.has(id)) {
        this.gl.deleteTexture(pt.tex);
        pt.hit.remove();
        this.data.delete(id);
      }
    }
    for (const n of nodes) {
      let item = this.data.get(n.value);
      if (!item) {
        const hit = document.createElement("button");
        item = {
          hit,
          tex: this.gl.createTexture(),
          since: -100,
          node: n,
          x: 0,
          y: 0,
          active: 0,
        };
        this.data.set(n.value, item);
        this.host.append(hit);
        hit.onpointerenter = hit.onfocus = () => {
          this.hover = n.value;
          this.dirty = true;
        };
        hit.onpointerleave = hit.onblur = () => {
          this.hover = 0;
          this.dirty = true;
        };
        hit.onclick = () => {
          if (!this.moved && item) this.activate(item.node);
        };
        hit.onkeydown = () => {
          this.moved = false;
        };
      } else if (
        item.node.size !== n.size || item.node.style !== n.style ||
        item.node.text !== n.text
      ) {
        item.since = this.time;
      }
      item.node = n;
      item.hit.title = n.text;
      item.hit.disabled = !n.action;
      item.hit.setAttribute("aria-label", n.text + " · " + n.key);
      item.hit.setAttribute("aria-pressed", String(n.style === "active"));
    }
    this.dirty = true;
  }
  touch() {
    const h = this.host;
    h.onpointerdown = (e) => {
      this.moved = false;
      this.drag = [e.clientX, e.clientY, ...this.pan];
    };
    h.onpointermove = (e) => {
      if (!this.drag) return;
      const [x, y, px, py] = this.drag;
      if (Math.hypot(e.clientX - x, e.clientY - y) > 5) this.moved = true;
      if (this.moved) {
        h.setPointerCapture(e.pointerId);
        this.pan = [px + e.clientX - x, py + e.clientY - y];
        this.dirty = true;
      }
    };
    h.onpointercancel = h.onpointerup = () => this.drag = null;
    h.onwheel = (e) => {
      if (e.ctrlKey || (!this.small && !this.embedded)) {
        e.preventDefault();
        this.magnify(Math.exp(-e.deltaY * .0018));
      }
    };
  }
  /** @param {number} amount */
  magnify(amount) {
    const [min, max] = this.layout.zoom;
    this.zoom = Math.max(min, Math.min(max, this.zoom * amount));
    this.dirty = true;
  }
  /** @param {string} key */
  tool(key) {
    if (key === "home") {
      this.zoom = 1;
      this.pan = [0, 0];
    }
    if (key === "plus") this.magnify(1.18);
    if (key === "minus") this.magnify(1 / 1.18);
    if (key === "pause") this.pause = !this.pause;
    this.dirty = true;
  }
  // Shape with the platform's font fallback, then sample the texture in the
  // pattern's fragment program. Re-upload only when the text or metrics change.
  /** @param {ScenePoint} pt @param {ScenePass} pass @param {number} width @param {number} height */
  label(pt, pass, width, height) {
    const n = pt.node, gl = this.gl;
    gl.bindTexture(gl.TEXTURE_2D, pt.tex);
    const sig = JSON.stringify([
      n.text,
      n.key,
      n.style,
      width,
      height,
      this.small,
    ]);
    if (pt.sig === sig && pt.pass === pass) return;
    pt.pass = pass;
    pt.sig = sig;
    const c = document.createElement("canvas");
    c.width = width * 2;
    c.height = height * 2;
    const g = c.getContext("2d");
    if (!g) throw Error("Label canvas unavailable");
    g.scale(2, 2);
    g.textAlign = "center";
    g.textBaseline = "middle";
    g.font = this.small ? pass.smallFont : pass.font;
    const max = width - 6;
    /** @type {string[]} */
    const lines = [];
    const limit = this.small ? pass.smallLines : pass.lines;
    const chars = Array.from(n.text.trim().replace(/\s+/gu, " "));
    while (chars.length && lines.length < limit) {
      const rest = chars.join("");
      if (g.measureText(rest).width <= max) {
        lines.push(rest);
        break;
      }
      const last = lines.length === limit - 1;
      let lo = 0, hi = chars.length;
      while (lo < hi) {
        const mid = (lo + hi + 1) >> 1;
        if (
          g.measureText(chars.slice(0, mid).join("") + (last ? "…" : ""))
            .width <= max
        ) lo = mid;
        else hi = mid - 1;
      }
      const boundary = chars.lastIndexOf(" ", lo);
      const count = !last && boundary > lo * .55 ? boundary : Math.max(1, lo);
      lines.push(chars.splice(0, count).join("").trimEnd() + (last ? "…" : ""));
      while (chars[0] === " ") chars.shift();
    }
    g.fillStyle = n.style === "active" ? pass.highlight : pass.color;
    g.shadowColor = pass.shadow;
    g.shadowBlur = pass.blur;
    const step = this.small ? pass.smallLine : pass.line;
    let y = step * .62;
    for (const text of lines) {
      g.fillText(text, width * .5, y, max);
      y += step;
    }
    g.font = this.small ? pass.smallSecondary : pass.secondary;
    g.fillStyle = pass.muted;
    g.fillText(n.key, width * .5, y + 1, max);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, c);
  }
  draw() {
    const gl = this.gl, w = this.w, h = this.h, layout = this.layout;
    if (!w || !h) return;
    gl.viewport(0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight);
    gl.clear(gl.COLOR_BUFFER_BIT);
    const [top, right, bottom, left] = this.embedded
      ? this.asset.design.embeddedInsets
      : this.small
      ? layout.mobileInsets
      : layout.insets;
    const positions = this.small ? layout.mobile : layout.points;
    const [amp, speed] = layout.motion;
    const [hw, hh] = this.small ? layout.smallHit : layout.hit;
    for (const [id, p] of this.data) {
      const pos = positions[layout.byOrder ? this.ids.indexOf(id) : id - 1] ||
        [(id * .618) % 1, (id * .412) % 1];
      p.x = left + (w - left - right) * (.5 + (pos[0] - .5) * this.zoom) +
        this.pan[0] + amp * Math.sin(id * 5 + this.time * speed);
      p.y = top + (h - top - bottom) * (.5 + (pos[1] - .5) * this.zoom) +
        this.pan[1] + amp * Math.cos(id * 4 + this.time * speed);
      p.active = +(p.node.style === "active");
      p.hit.style.cssText = "width:" + hw + "px;height:" + hh +
        "px;transform:translate(" + (p.x - hw / 2) + "px," + (p.y - hh * .34) +
        "px)";
    }
    /**
     * @param {ReturnType<Surface["program"]>} pass
     * @param {number} x
     * @param {number} y
     * @param {number} a
     * @param {number} b
     * @param {number} [ang]
     * @param {ScenePoint | null} [item]
     */
    const draw = (
      pass,
      x,
      y,
      a,
      b,
      ang = 0,
      item = null,
      seed = 0,
      sel = 0,
    ) => {
      const u = pass.loc;
      if (u.center) gl.uniform2f(u.center, x, y);
      if (u.extent) gl.uniform2f(u.extent, a, b);
      if (u.rotation) gl.uniform1f(u.rotation, ang);
      if (u.seed) gl.uniform1f(u.seed, seed);
      if (u.selected) gl.uniform1f(u.selected, sel);
      if (u.weight) gl.uniform1f(u.weight, item?.node.size || 0);
      if (u.change) {
        gl.uniform1f(
          u.change,
          this.pause ? 100 : this.time - (item?.since ?? -100),
        );
      }
      if (u.hover) gl.uniform1f(u.hover, +(this.hover === seed));
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    };
    for (const pass of this.passes) {
      gl.useProgram(pass.program);
      const u = pass.loc;
      if (u.resolution) gl.uniform2f(u.resolution, w, h);
      if (u.shift) gl.uniform2f(u.shift, this.pan[0], this.pan[1]);
      if (u.time) gl.uniform1f(u.time, this.time);
      if (pass.blend === "opaque") gl.disable(gl.BLEND);
      else {
        gl.enable(gl.BLEND);
        if (pass.blend === "add") gl.blendFunc(gl.ONE, gl.ONE);
        else {gl.blendFuncSeparate(
            gl.SRC_ALPHA,
            gl.ONE_MINUS_SRC_ALPHA,
            gl.ONE,
            gl.ONE_MINUS_SRC_ALPHA,
          );}
      }
      switch (pass.primitive) {
        case "screen":
          draw(pass, w / 2, h / 2, w, h);
          break;
        case "edge":
          for (const [a, b] of layout.edges) {
            const f = this.data.get(layout.byOrder ? this.ids[a - 1] : a),
              t = this.data.get(layout.byOrder ? this.ids[b - 1] : b);
            if (!f || !t) continue;
            const dx = t.x - f.x, dy = t.y - f.y;
            draw(
              pass,
              (f.x + t.x) * .5,
              (f.y + t.y) * .5,
              Math.hypot(dx, dy),
              pass.width,
              Math.atan2(dy, dx),
              null,
              a + b,
              Math.max(f.active, t.active),
            );
          }
          break;
        case "point":
        case "label":
          for (const [id, p] of this.data) {
            const [a, b] = this.small ? pass.smallExtent : pass.extent;
            const [ox, oy] = (this.small ? pass.smallOffset : pass.offset) ||
              [0, 0];
            if (pass.primitive === "label") this.label(p, pass, a, b);
            draw(pass, p.x + ox, p.y + oy, a, b, 0, p, id, p.active);
          }
          break;
        default:
          throw Error("Unknown draw primitive");
      }
    }
  }
  dispose() {
    this.disposed = true;
    this.observer.disconnect();
    for (const p of this.data.values()) this.gl.deleteTexture(p.tex);
    for (const p of this.passes) this.gl.deleteProgram(p.program);
  }
}

Object.assign(globalThis, { Surface });
