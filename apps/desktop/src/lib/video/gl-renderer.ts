import type { I420Packet } from './header'

const VERTEX = `#version 300 es
in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = vec2((a_pos.x + 1.0) * 0.5, 1.0 - (a_pos.y + 1.0) * 0.5);
  gl_Position = vec4(a_pos, 0.0, 1.0);
}`

const FRAGMENT = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_y;
uniform sampler2D u_u;
uniform sampler2D u_v;
out vec4 color;
void main() {
  float y = (texture(u_y, v_uv).r - 0.0627451) * 1.1643836;
  float u = texture(u_u, v_uv).r - 0.5019608;
  float v = texture(u_v, v_uv).r - 0.5019608;
  color = vec4(
    clamp(y + 1.5960268 * v, 0.0, 1.0),
    clamp(y - 0.3917623 * u - 0.8129676 * v, 0.0, 1.0),
    clamp(y + 2.0172321 * u, 0.0, 1.0),
    1.0
  );
}`

export function yuvToRgb(y: number, u: number, v: number): [number, number, number] {
  const yy = (y / 255 - 0.0627451) * 1.1643836
  const uu = u / 255 - 0.5019608
  const vv = v / 255 - 0.5019608
  const c = (x: number) => Math.round(Math.min(1, Math.max(0, x)) * 255)
  return [c(yy + 1.5960268 * vv), c(yy - 0.3917623 * uu - 0.8129676 * vv), c(yy + 2.0172321 * uu)]
}

const RGB_FRAGMENT = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_rgb;
out vec4 color;
void main() {
  color = vec4(texture(u_rgb, v_uv).rgb, 1.0);
}`

function compile(gl: WebGL2RenderingContext, type: number, src: string) {
  const s = gl.createShader(type)!
  gl.shaderSource(s, src)
  gl.compileShader(s)
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? 'shader error')
  return s
}

/** A WebGL2 context with a full-canvas quad and one linear texture per sampler. */
function setup(canvas: HTMLCanvasElement, fragment: string, samplers: string[]) {
  const gl = canvas.getContext('webgl2', {
    alpha: false,
    antialias: false,
    depth: false,
    desynchronized: true,
    preserveDrawingBuffer: false,
  })
  if (!gl) throw new Error('WebGL2 is not available')
  const prog = gl.createProgram()!
  gl.attachShader(prog, compile(gl, gl.VERTEX_SHADER, VERTEX))
  gl.attachShader(prog, compile(gl, gl.FRAGMENT_SHADER, fragment))
  gl.linkProgram(prog)
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog) ?? 'link error')
  gl.useProgram(prog)
  const buf = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, buf)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW)
  const loc = gl.getAttribLocation(prog, 'a_pos')
  gl.enableVertexAttribArray(loc)
  gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0)
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1)
  const textures = samplers.map((name, i) => {
    const tex = gl.createTexture()!
    gl.activeTexture(gl.TEXTURE0 + i)
    gl.bindTexture(gl.TEXTURE_2D, tex)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
    gl.uniform1i(gl.getUniformLocation(prog, name), i)
    return tex
  })
  return { gl, textures }
}

/**
 * Decoded WebCodecs frames on a WebGL2 canvas. In WebKit a WebGL canvas reaches the screen one refresh sooner than
 * a 2D canvas with `drawImage` (docs/PERFORMANCE.md).
 */
export class FrameRenderer {
  private readonly gl: WebGL2RenderingContext
  private readonly texture: WebGLTexture

  constructor(private readonly canvas: HTMLCanvasElement) {
    const { gl, textures } = setup(canvas, RGB_FRAGMENT, ['u_rgb'])
    this.gl = gl
    this.texture = textures[0]
  }

  draw(frame: VideoFrame) {
    const { gl } = this
    const w = frame.displayWidth
    const h = frame.displayHeight
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w
      this.canvas.height = h
      gl.viewport(0, 0, w, h)
    }
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, frame)
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
  }

  /** Draws the last frame again, e.g. right before reading the canvas (the drawing buffer is not kept). */
  redraw() {
    if (this.canvas.width && !this.gl.isContextLost()) this.gl.drawArrays(this.gl.TRIANGLE_STRIP, 0, 4)
  }

  destroy() {
    if (!this.gl.isContextLost()) this.gl.deleteTexture(this.texture)
  }
}

export class I420Renderer {
  private readonly gl: WebGL2RenderingContext
  private readonly textures: WebGLTexture[]
  private width = 0
  private height = 0

  constructor(private readonly canvas: HTMLCanvasElement) {
    const { gl, textures } = setup(canvas, FRAGMENT, ['u_y', 'u_u', 'u_v'])
    this.gl = gl
    this.textures = textures
  }

  draw(p: I420Packet) {
    const { gl } = this
    const cw = Math.ceil(p.width / 2)
    const ch = Math.ceil(p.height / 2)
    const resize = p.width !== this.width || p.height !== this.height
    if (resize) {
      this.width = p.width
      this.height = p.height
      this.canvas.width = p.width
      this.canvas.height = p.height
      gl.viewport(0, 0, p.width, p.height)
    }
    const planes: [Uint8Array, number, number][] = [
      [p.y, p.width, p.height],
      [p.u, cw, ch],
      [p.v, cw, ch],
    ]
    planes.forEach(([data, w, h], i) => {
      gl.activeTexture(gl.TEXTURE0 + i)
      gl.bindTexture(gl.TEXTURE_2D, this.textures[i])
      if (resize) gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, w, h, 0, gl.RED, gl.UNSIGNED_BYTE, data)
      else gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, w, h, gl.RED, gl.UNSIGNED_BYTE, data)
    })
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
  }

  /** Draws the last frame again, e.g. right before reading the canvas (the drawing buffer is not kept). */
  redraw() {
    if (this.width && !this.gl.isContextLost()) this.gl.drawArrays(this.gl.TRIANGLE_STRIP, 0, 4)
  }

  destroy() {
    if (this.gl.isContextLost()) return
    this.textures.forEach((t) => this.gl.deleteTexture(t))
  }
}
