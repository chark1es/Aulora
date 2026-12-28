// Puts something behind the person in front of a camera, in a thread beside the page, so
// that neither waits for the other. Only finished pictures leave it. Until the person has
// been found once, all of a picture is covered, and if anything fails, nothing more comes.
//
// The page begins it with the program that finds the person, what to put behind them, and
// either the two ends of a camera's stream, or nothing. Then it hands over one picture
// after the other and gets each back.
const WIDTH = 256;
const HEIGHT = 144;
/** Whoever sends more has it scaled down again anyway, and the work grows with it. */
const MOST = 1280;
/** The blur is made on a copy of a quarter of the size, which is as smooth. */
const PART = 4;
/** How often it is blurred, and how far each time. */
const STRENGTH = { light: [2, 1], strong: [4, 1.6] };

const CORNERS = (flipped) => `#version 300 es
out vec2 at;
void main() {
  // One triangle that covers everything.
  vec2 corner = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  at = ${flipped ? "vec2(corner.x, 1.0 - corner.y)" : "corner"};
  gl_Position = vec4(corner * 2.0 - 1.0, 0.0, 1.0);
}`;

const BLUR = `#version 300 es
precision mediump float;
uniform sampler2D picture;
uniform vec2 reach;
in vec2 at;
out vec4 color;
void main() {
  // Five looks between the pixels make a curve over nine.
  color = texture(picture, at) * 0.2270270270
    + texture(picture, at + reach * 1.3846153846) * 0.3162162162
    + texture(picture, at - reach * 1.3846153846) * 0.3162162162
    + texture(picture, at + reach * 3.2307692308) * 0.0702702703
    + texture(picture, at - reach * 3.2307692308) * 0.0702702703;
}`;

const TOGETHER = `#version 300 es
precision mediump float;
uniform sampler2D picture;
uniform sampler2D mask;
uniform sampler2D behind;
in vec2 at;
out vec4 color;
void main() {
  float person = smoothstep(0.35, 0.75, texture(mask, at).r);
  color = vec4(mix(texture(behind, at).rgb, texture(picture, at).rgb, person), 1.0);
}`;

const even = (side) => Math.max(2, Math.round(side / 2) * 2);

/** The largest part of a picture that has the form of the camera's, from its middle. */
function cut(picture, width, height) {
  const scale = Math.min(picture.width / width, picture.height / height);
  const [wide, high] = [width * scale, height * scale];
  return [(picture.width - wide) / 2, (picture.height - high) / 2, wide, high];
}

class Cover {
  constructor(program, behind) {
    this.program = program;
    this.behind = behind;
    this.canvas = new OffscreenCanvas(2, 2);
    const gl = this.canvas.getContext("webgl2", { alpha: false, antialias: false, depth: false });
    if (!gl) throw new Error("no WebGL 2");
    this.gl = gl;
    this.canvas.addEventListener("webglcontextlost", () => fail(new Error("the graphics are gone")));
    this.small = new OffscreenCanvas(WIDTH, HEIGHT).getContext("2d", { willReadFrequently: true });
    this.blur = this.link(BLUR, false);
    // What is drawn on a canvas begins at the bottom, and a picture at the top.
    this.together = this.link(TOGETHER, true);
    [this.picture, this.mask, this.image] = [0, 0, 0].map(() => this.texture());
    this.nobody = new Uint8Array(WIDTH * HEIGHT);
    this.targets = [];
  }

  link(source, flipped) {
    const { gl } = this;
    const made = gl.createProgram();
    for (const [kind, text] of [
      [gl.VERTEX_SHADER, CORNERS(flipped)],
      [gl.FRAGMENT_SHADER, source],
    ]) {
      const shader = gl.createShader(kind);
      gl.shaderSource(shader, text);
      gl.compileShader(shader);
      gl.attachShader(made, shader);
    }
    gl.linkProgram(made);
    if (!gl.getProgramParameter(made, gl.LINK_STATUS)) throw new Error("the graphics refuse this");
    return made;
  }

  texture() {
    const { gl } = this;
    const made = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, made);
    for (const [what, how] of [
      [gl.TEXTURE_MIN_FILTER, gl.LINEAR],
      [gl.TEXTURE_MAG_FILTER, gl.LINEAR],
      [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE],
      [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE],
    ]) {
      gl.texParameteri(gl.TEXTURE_2D, what, how);
    }
    return made;
  }

  /** A camera can change its size, as a phone does that is turned. */
  fit(width, height) {
    const scale = Math.min(1, MOST / Math.max(width, height));
    const [wide, high] = [even(width * scale), even(height * scale)];
    if (this.canvas.width === wide && this.canvas.height === high) return;
    [this.canvas.width, this.canvas.height] = [wide, high];
    const { gl } = this;
    for (const { texture, frame } of this.targets) {
      gl.deleteTexture(texture);
      gl.deleteFramebuffer(frame);
    }
    this.part = [even(wide / PART), even(high / PART)];
    this.targets = [0, 0].map(() => {
      const texture = this.texture();
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, ...this.part, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
      const frame = gl.createFramebuffer();
      gl.bindFramebuffer(gl.FRAMEBUFFER, frame);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
      return { texture, frame };
    });
    if (!this.behind.blur) this.paint(wide, high);
  }

  /** What stands behind the person instead: a picture, or soft colours. */
  paint(width, height) {
    const canvas = new OffscreenCanvas(width, height);
    const pen = canvas.getContext("2d");
    const { picture, colors } = this.behind;
    if (picture) {
      pen.drawImage(picture, ...cut(picture, width, height), 0, 0, width, height);
    } else {
      const across = pen.createLinearGradient(0, 0, width, height);
      colors.forEach((color, at) => across.addColorStop(at / (colors.length - 1), color));
      // A light in one corner, so that it looks like a room and not like a wall.
      const [x, y] = [width * 0.75, height * 0.2];
      const light = pen.createRadialGradient(x, y, 0, x, y, width * 0.6);
      light.addColorStop(0, "rgba(255, 255, 255, 0.22)");
      light.addColorStop(1, "rgba(255, 255, 255, 0)");
      for (const style of [across, light]) {
        pen.fillStyle = style;
        pen.fillRect(0, 0, width, height);
      }
    }
    this.fill(this.image, canvas);
  }

  fill(texture, source) {
    const { gl } = this;
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
  }

  /** Looks for the person, unless this picture is left out for a slow computer. */
  look(frame) {
    const { cover_is_due, cover_look, cover_mask, cover_picture, memory } = this.program;
    if (cover_is_due()) {
      this.small.drawImage(frame, 0, 0, WIDTH, HEIGHT);
      const { data } = this.small.getImageData(0, 0, WIDTH, HEIGHT);
      const at = cover_picture();
      new Uint8Array(memory.buffer, at, data.length).set(data);
      cover_look();
    }
    const at = cover_mask();
    return at ? new Uint8Array(memory.buffer, at, WIDTH * HEIGHT) : this.nobody;
  }

  /** Draws with `program` on `frame`, from these textures. */
  run(program, frame, [width, height], textures, reach) {
    const { gl } = this;
    gl.bindFramebuffer(gl.FRAMEBUFFER, frame);
    gl.viewport(0, 0, width, height);
    gl.useProgram(program);
    Object.entries(textures).forEach(([name, texture], unit) => {
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindTexture(gl.TEXTURE_2D, texture);
      gl.uniform1i(gl.getUniformLocation(program, name), unit);
    });
    if (reach) gl.uniform2f(gl.getUniformLocation(program, "reach"), ...reach);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.activeTexture(gl.TEXTURE0);
  }

  blurred([times, far]) {
    const [width, height] = this.part;
    const [first, second] = this.targets;
    let from = this.picture;
    for (let time = 0; time < times; time += 1) {
      this.run(this.blur, first.frame, this.part, { picture: from }, [far / width, 0]);
      this.run(this.blur, second.frame, this.part, { picture: first.texture }, [0, far / height]);
      from = second.texture;
    }
    return from;
  }

  /** Draws one picture on the canvas. False if this computer can't keep up. */
  draw(frame, width, height) {
    const began = performance.now();
    const { gl } = this;
    this.fit(width, height);
    const mask = this.look(frame);
    this.fill(this.picture, frame);
    gl.bindTexture(gl.TEXTURE_2D, this.mask);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, WIDTH, HEIGHT, 0, gl.RED, gl.UNSIGNED_BYTE, mask);
    const { blur } = this.behind;
    const behind = blur ? this.blurred(STRENGTH[blur]) : this.image;
    const whole = [this.canvas.width, this.canvas.height];
    this.run(this.together, null, whole, { picture: this.picture, mask: this.mask, behind });
    return !this.program.cover_took(performance.now() - began);
  }
}

let cover;
let over = false;

function end(what) {
  if (over) return;
  over = true;
  postMessage(what);
}

const fail = (error) => end({ failed: String(error?.message ?? error) });

/** From one end of a stream to the other, as long as the camera gives pictures. */
async function carry({ readable, writable }) {
  const [reader, writer] = [readable.getReader(), writable.getWriter()];
  while (!over) {
    const { done, value: frame } = await reader.read();
    if (done) return;
    try {
      if (!cover.draw(frame, frame.displayWidth, frame.displayHeight)) return end({ slow: true });
      await writer.write(new VideoFrame(cover.canvas, { timestamp: frame.timestamp }));
    } finally {
      frame.close();
    }
  }
}

async function begin({ program, behind, stream }) {
  const reply = await fetch(program);
  if (!reply.ok) throw new Error("the program isn't there");
  const { instance } = await WebAssembly.instantiate(await reply.arrayBuffer());
  cover = new Cover(instance.exports, behind);
  // The first look is slow, and nobody should wait for it with the camera on.
  instance.exports.cover_picture();
  postMessage({ ready: true });
  if (stream) await carry(stream);
}

onmessage = ({ data }) => {
  if (data.program) {
    begin(data).catch(fail);
    return;
  }
  const { frame } = data;
  try {
    if (over) return;
    if (!cover.draw(frame, frame.width, frame.height)) {
      end({ slow: true });
      return;
    }
    const done = cover.canvas.transferToImageBitmap();
    postMessage({ done }, [done]);
  } catch (error) {
    fail(error);
  } finally {
    frame.close();
  }
};
