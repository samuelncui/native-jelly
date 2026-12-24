// A page's content as it passes under the page's header: blurred more and more towards the top, and
// melting into the page's ground on the way. One quad over the whole strip, in one pass.
//
// The source is the retained backdrop image (the strip drawn at a quarter of the resolution and
// filtered, gfx.rs's `blur_snapshot_direct`), which has ONE blur radius. The radius grows with height
// here: four taps whose distance rises from nothing to `u_reach` at the top. At the bottom edge the
// strip has no coverage at all, so the sharp content shows and there is no line to see.
//
// `v_p.y` runs down from the strip's centre. `u_cover` and `u_rise` are both (offset, slope) in it.
precision mediump float;
varying highp vec2 v_cuv;
varying highp vec2 v_p;
uniform sampler2D u_tex;
uniform highp vec2 u_cover;   // coverage: 0 at the bottom edge, 1 where the blur has taken over
uniform highp vec2 u_rise;    // height: 0 at the bottom edge, 1 at the top
uniform highp vec2 u_reach;   // the taps' reach at the top, in texture coordinates
uniform highp float u_across; // 1 / the strip's width
uniform vec3 u_ground_l;      // the page's ground at the strip's left and right ends
uniform vec3 u_ground_r;
uniform float u_alpha;        // the whole effect's opacity
uniform float u_source_alpha;
uniform vec3 u_source_ground;
void main(){
  float cover = clamp(u_cover.x + u_cover.y * v_p.y, 0.0, 1.0);
  float rise = clamp(u_rise.x + u_rise.y * v_p.y, 0.0, 1.0);
  highp vec2 r = u_reach * rise;
  vec3 c = texture2D(u_tex, v_cuv + r).rgb + texture2D(u_tex, v_cuv - r).rgb
         + texture2D(u_tex, v_cuv + vec2(r.x, -r.y)).rgb + texture2D(u_tex, v_cuv + vec2(-r.x, r.y)).rgb;
  c = mix(u_source_ground, c * 0.25, u_source_alpha);
  vec3 ground = mix(u_ground_l, u_ground_r, v_p.x * u_across + 0.5);
  // The ground's share: a third where a row at rest ends, two thirds behind the middle of the
  // header's controls, nearly all from their upper edge up.
  float veil = rise * (2.0 - rise);
  c = mix(c, ground, veil * veil * (3.0 - 2.0 * veil));
  gl_FragColor = vec4(plx_dither(c), cover * u_alpha);
}
