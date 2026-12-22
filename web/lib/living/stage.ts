import { DOTS } from "./lattice";

const VERTEX = `#version 300 es
precision highp float;
layout(location=0) in vec3 aSpot;
layout(location=1) in vec4 aTint;
layout(location=2) in float aGlow;
uniform vec4 uView;
uniform vec3 uDraw;
out vec4 vTint;
out float vRadius;
void main() {
  vec2 at = (aSpot.xy - uView.xy) / uView.zw;
  float halo = uDraw.y;
  float strength = halo > 0. ? aGlow * uDraw.z : 1.;
  vRadius = aSpot.z * uDraw.x * (1. + halo);
  vTint = vec4(aTint.rgb, aTint.a * strength);
  gl_Position = vec4(at.x * 2. - 1., 1. - at.y * 2., 0., 1.);
  gl_PointSize = vTint.a < .004 ? 0. : 2. * vRadius + 2.;
}`;

const FRAGMENT = `#version 300 es
precision highp float;
uniform vec3 uDraw;
in vec4 vTint;
in float vRadius;
out vec4 color;
void main() {
  float far = length(gl_PointCoord - .5) * (2. * vRadius + 2.);
  float edge = clamp(vRadius + .5 - far, 0., 1.);
  float fade = uDraw.y > 0. ? pow(max(0., 1. - far / max(vRadius, .001)), 2.) : edge;
  float a = vTint.a * fade;
  color = vec4(vTint.rgb * a, a);
}`;

const STRIDE = 8 * 4;
const HALO = 4.2;
const HALO_STRENGTH = 0.34;

function shader(gl: WebGL2RenderingContext, type: number, source: string): WebGLShader {
  const made = gl.createShader(type)!;
  gl.shaderSource(made, source);
  gl.compileShader(made);
  return made;
}

export class Stage {
  private readonly view: WebGLUniformLocation | null;
  private readonly draws: WebGLUniformLocation | null;
  private width = 0;
  private height = 0;
  private ratio = 1;

  private constructor(private readonly gl: WebGL2RenderingContext, program: WebGLProgram) {
    this.view = gl.getUniformLocation(program, "uView");
    this.draws = gl.getUniformLocation(program, "uDraw");
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, DOTS * STRIDE, gl.DYNAMIC_DRAW);
    for (const [slot, size, offset] of [[0, 3, 0], [1, 4, 12], [2, 1, 28]]) {
      gl.enableVertexAttribArray(slot);
      gl.vertexAttribPointer(slot, size, gl.FLOAT, false, STRIDE, offset);
    }
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.clearColor(0, 0, 0, 0);
  }

  static on(canvas: HTMLCanvasElement): Stage | null {
    const gl = canvas.getContext("webgl2", { alpha: true, antialias: false, depth: false, powerPreference: "low-power" });
    if (!gl || gl.isContextLost()) return null;
    const program = gl.createProgram();
    gl.attachShader(program, shader(gl, gl.VERTEX_SHADER, VERTEX));
    gl.attachShader(program, shader(gl, gl.FRAGMENT_SHADER, FRAGMENT));
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return null;
    return new Stage(gl, program);
  }

  resize(width: number, height: number, ratio: number): void {
    if (width === this.width && height === this.height && ratio === this.ratio) return;
    this.width = width;
    this.height = height;
    this.ratio = ratio;
    const canvas = this.gl.canvas as HTMLCanvasElement;
    canvas.width = Math.round(width * ratio);
    canvas.height = Math.round(height * ratio);
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
    this.gl.viewport(0, 0, canvas.width, canvas.height);
  }

  clear(): void {
    this.gl.clear(this.gl.COLOR_BUFFER_BIT);
  }

  draw(dots: Float32Array, top: number, glow: boolean): void {
    const { gl } = this;
    this.clear();
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, dots);
    gl.uniform4f(this.view, 0, top, this.width, this.height);
    if (glow) {
      gl.uniform3f(this.draws, this.ratio, HALO, HALO_STRENGTH);
      gl.drawArrays(gl.POINTS, 0, DOTS);
    }
    gl.uniform3f(this.draws, this.ratio, 0, 0);
    gl.drawArrays(gl.POINTS, 0, DOTS);
  }
}
