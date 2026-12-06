// GPU cursor-driven specular lighting pass for oly-ui controls.
//
// Renders true 2D radial surface sheen + rounded-rect SDF specular rim catchlight
// with smooth near-field proximity reveal in a single instanced D3D11 draw call.
// Compatible with D3D11 Feature Level 10_1+ (vs_4_1 / ps_4_1).

#define MAX_SPECULAR_ITEMS 64

cbuffer SpecularFrame : register(b0)
{
  // xy = viewport width, height in physical px; zw = unused.
  float4 u_viewport;
  // xy = smoothed cursor pos in physical px; z = global energy (0..1); w = scale factor.
  float4 u_cursor;
};

struct SpecularItem
{
  // [x, y, w, h] in physical px.
  float4 rect;
  // [corner_radius_px, rim_width_px, sheen_strength, rim_strength]
  float4 shape;
  // [tint_r, tint_g, tint_b, press_boost (0..1)]
  float4 color;
  // [sheen_radius_px, proximity_px, mode (0=convex, 1=well, 2=knob), intensity_gate (0..1)]
  float4 style;
};

cbuffer SpecularBatch : register(b1)
{
  SpecularItem u_items[MAX_SPECULAR_ITEMS];
};

struct VsOut
{
  float4 position : SV_Position;
  float2 px : TEXCOORD0;
  nointerpolation uint idx : TEXCOORD1;
};

float rounded_rect_sdf(float2 point_px, float2 size_px, float radius)
{
  float r = min(radius, min(size_px.x, size_px.y) * 0.5);
  float2 p = point_px - size_px * 0.5;
  float2 q = abs(p) - (size_px * 0.5 - r);
  float outside = length(max(q, 0.0));
  float inside = min(max(q.x, q.y), 0.0);
  return outside + inside - r;
}

VsOut specular_vs(uint vertex_id : SV_VertexID, uint instance_id : SV_InstanceID)
{
  SpecularItem item = u_items[instance_id];
  float2 corners[4] = {
    float2(0.0, 0.0), float2(1.0, 0.0), float2(0.0, 1.0), float2(1.0, 1.0)
  };
  float2 c = corners[vertex_id];
  // Pad quad by 2px on each side for crisp SDF antialiasing.
  float pad = 2.0;
  float2 pos_px = item.rect.xy - pad + c * (item.rect.zw + pad * 2.0);
  float2 ndc = float2(
    (pos_px.x / max(u_viewport.x, 1.0)) * 2.0 - 1.0,
    1.0 - (pos_px.y / max(u_viewport.y, 1.0)) * 2.0
  );

  VsOut o;
  o.position = float4(ndc, 0.0, 1.0);
  o.px = pos_px;
  o.idx = instance_id;
  return o;
}

float4 specular_ps(VsOut input) : SV_Target
{
  SpecularItem item = u_items[input.idx];
  float gate = saturate(item.style.w) * saturate(u_cursor.z);
  if (gate <= 0.001)
  {
    discard;
  }

  float2 size_px = max(item.rect.zw, float2(1.0, 1.0));
  float radius = item.shape.x;
  float rim_w = max(item.shape.y, 0.75);
  float sheen_strength = item.shape.z;
  float rim_strength = item.shape.w;
  float press = saturate(item.color.w);
  float sheen_rad = max(item.style.x, 8.0);
  float prox_px = max(item.style.y, 1.0);
  float mode = item.style.z;

  float2 local = input.px - item.rect.xy;
  float sdf = rounded_rect_sdf(local, size_px, radius);
  float aa_w = max(fwidth(sdf), 0.75);
  float cov = smoothstep(aa_w, -aa_w, sdf);
  if (cov <= 0.001)
  {
    discard;
  }

  // Distance from cursor to this control's rounded rect (<= 0 when inside).
  float2 cursor_local = u_cursor.xy - item.rect.xy;
  float sdf_cursor = rounded_rect_sdf(cursor_local, size_px, radius);
  float prox = smoothstep(prox_px, 0.0, max(sdf_cursor, 0.0));
  if (prox <= 0.001)
  {
    discard;
  }

  float inside = max(-sdf, 0.0);
  float2 to_cursor = u_cursor.xy - input.px;
  float dist = length(to_cursor);
  float2 dir_to_cursor = (dist > 0.001) ? (to_cursor / dist) : float2(0.0, -1.0);

  // Outward SDF normal for directional rim catchlight.
  float2 n2 = float2(
    rounded_rect_sdf(local + float2(0.5, 0.0), size_px, radius)
      - rounded_rect_sdf(local - float2(0.5, 0.0), size_px, radius),
    rounded_rect_sdf(local + float2(0.0, 0.5), size_px, radius)
      - rounded_rect_sdf(local - float2(0.0, 0.5), size_px, radius)
  );
  float n_len = length(n2);
  n2 = (n_len > 0.0001) ? (n2 / n_len) : float2(0.0, -1.0);

  // Layer 1: Specular Rim Catchlight along the inner border facing the cursor.
  float rim_band = smoothstep(0.0, aa_w, inside) * smoothstep(rim_w + aa_w * 0.6, rim_w * 0.25, inside);
  float rim_rad = sheen_rad * (mode > 0.5 && mode < 1.5 ? 0.95 : 0.78);
  float rim_spot = exp(-(dist * dist) / (rim_rad * rim_rad));
  float dir_align = 0.52 + 0.48 * saturate(dot(n2, dir_to_cursor));
  float rim_a = rim_band * rim_strength * rim_spot * dir_align * prox * (1.0 + 0.28 * press);

  // Layer 2: True 2D Radial Surface Sheen inside the control.
  float inside_gate = (mode > 0.5 && mode < 1.5)
    ? smoothstep(prox_px * 0.55, -2.0, sdf_cursor)
    : smoothstep(prox_px * 0.30, -3.0, sdf_cursor);
  float eff_rad = sheen_rad * (1.0 - 0.16 * press);
  float radial = exp(-(dist * dist) / (eff_rad * eff_rad));
  // Subtle broad halo + tighter specular core for crisp optical luster.
  float core_rad = eff_rad * 0.46;
  float core = exp(-(dist * dist) / (core_rad * core_rad));
  float sheen_profile = (mode > 1.5)
    ? (0.45 * radial + 0.55 * core)
    : (0.72 * radial + 0.28 * core);
  float sheen_a = sheen_strength * sheen_profile * inside_gate * (1.0 + 0.35 * press);

  // Combine rim + surface sheen without exceeding 1.0.
  float total_a = saturate(rim_a + sheen_a * (1.0 - rim_a * 0.5)) * cov * gate;
  float3 rgb = saturate(item.color.rgb);
  return float4(rgb, total_a);
}
