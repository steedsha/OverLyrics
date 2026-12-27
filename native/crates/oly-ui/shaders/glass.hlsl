// Glass pass shaders: the backdrop-filter chain, once per panel.
//
// A panel is rendered as one chain over an intermediate texture the size of
// the captured scene region (panel + sample margin, clamped to the scene
// bounds). The three passes reproduce, per pixel, the reference chain from
// `glass/mod.rs::composite_glass`:
//
//   pass 0: horizontal Gaussian (sigma = blur_px / 2, R = ceil(3*sigma))
//   pass 1: vertical Gaussian
//   pass 2: saturate -> contrast -> tint -> rim -> rounded shape
//
// All coordinates are in region-local px. The scene capture is a straight
// RGBA8 sample of the already-composed frame: no premultiplication happens on
// either side of the chain, matching the CSS compositor's handling of opaque
// window content. Clamp addressing at the region border matches the CPU
// reference (a Gaussian tail truncated at the capture edge).
//
// The blur passes render into RGBA16F so the two Gaussian stages stay float
// like the CPU reference; only the composite quantises to the output format.
//
// The tint and rim endpoints arrive as float4s so the same shader serves the
// popover (0.36 tint) and the window plate (0.3) without recompiling.

#ifndef GLASS_RADIUS
#define GLASS_RADIUS 9
#endif

cbuffer GlassParams : register(b0)
{
  // xy = region size in px.
  float4 p_region;
  // xy = panel rect position inside the region, zw = panel size in px.
  float4 p_panel;
  // xyz = tint colour 0..1, w = tint opacity.
  float4 p_tint;
  // rgb = rim highlight 0..1, a = rim highlight alpha.
  float4 p_rim_hi;
  // rgb = rim shadow 0..1, a = rim shadow alpha.
  float4 p_rim_lo;
  // x = saturation, y = contrast, z = sigma, w = unused.
  float4 p_tuning;
  // xy = blur direction in texels, z = pass id (0 = blur H, 1 = blur V,
  // 2 = composite), w = unused.
  float4 p_pass;
  // x = lens depth px, y = edge band px, z = directional gloss, w = opacity.
  float4 p_liquid;
  float4 p_light; // normalized pointer xy, energy z
  // Figma Liquid Glass extension (active when p_figma0.x > 0.5):
  // x = mode (0 = legacy, 1 = figma), y = corner_smoothing (0..1), z = depth px, w = refraction (0..1)
  float4 p_figma0;
  // x = dispersion (0..1), y = splay (0..1), z = light_angle rad, w = light_intensity (0..1)
  float4 p_figma1;
  // x = stroke_weight px, y = stroke_top_a, z = stroke_mid_a, w = stroke_bot_a
  float4 p_figma2;
  // x = inner_top_y px, y = inner_top_blur px, z = inner_top_a, w = inner_bot_a
  float4 p_figma3;
  // x = inner_bot_y px, y = inner_bot_blur px, z = fill_alpha, w = opacity
  float4 p_figma4;
  // x = drop1_y px, y = drop1_blur px, z = drop1_a, w = drop2_a
  float4 p_figma5;
  // x = drop2_y px, y = drop2_blur px, z = unused, w = unused
  float4 p_figma6;
};

Texture2D<float4> t_source : register(t0);
Texture2D<float4> t_scene : register(t1);
SamplerState s_source : register(s0);

struct QuadOutput
{
  float4 position : SV_Position;
  float2 uv : TEXCOORD0;
};

// uv(0,0) = top-left of the region; output y down (the composite is consumed
// by the CPU or by another shader, never by the swap chain directly).
QuadOutput quad_vertex(uint vertex_id : SV_VertexID)
{
  float2 corners[4] = {
    float2(0.0, 0.0), float2(1.0, 0.0), float2(0.0, 1.0), float2(1.0, 1.0)
  };
  float2 corner = corners[vertex_id];
  QuadOutput output;
  output.uv = corner;
  output.position = float4(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
  return output;
}

// Rounded-rect signed distance, matching `rounded_rect_sdf` in glass/mod.rs.
float rounded_rect_sdf(float2 point_px, float2 size_px, float radius)
{
  float r = min(radius, min(size_px.x, size_px.y) * 0.5);
  float2 p = point_px - size_px * 0.5;
  float2 q = abs(p) - (size_px * 0.5 - r);
  float outside = length(max(q, 0.0));
  float inside = min(max(q.x, q.y), 0.0);
  return outside + inside - r;
}

// Continuous-corner (squircle / superellipse) SDF matching Figma cornerSmoothing.
float squircle_sdf(float2 point_px, float2 size_px, float radius, float smoothing)
{
  float2 half_sz = size_px * 0.5;
  float r = min(radius, min(half_sz.x, half_sz.y));
  if (smoothing <= 0.001 || r <= 0.5)
  {
    return rounded_rect_sdf(point_px, size_px, r);
  }
  float s = saturate(smoothing);
  float r_eff = min(r * (1.0 + 0.28 * s), min(half_sz.x, half_sz.y));
  float k = 2.0 + 2.4 * s;
  float2 p = abs(point_px - half_sz) - (half_sz - r_eff);
  float2 q = max(p, 0.0);
  float outside = (q.x > 0.0 || q.y > 0.0)
    ? pow(pow(q.x, k) + pow(q.y, k), 1.0 / k)
    : 0.0;
  float inside_d = min(max(p.x, p.y), 0.0);
  return outside + inside_d - r_eff;
}

float drop_shadow_mask(float2 local, float2 size_px, float radius, float smoothing, float off_y, float blur_px)
{
  if (blur_px <= 0.01) return 0.0;
  float d = squircle_sdf(local - float2(0.0, off_y), size_px, radius, smoothing);
  float sigma = max(blur_px * 0.5, 0.5);
  float t = clamp(d / sigma, -16.0, 16.0);
  return 1.0 / (1.0 + exp(1.68 * t));
}

float inner_shadow_mask(float2 local, float2 size_px, float radius, float smoothing, float off_y, float blur_px)
{
  if (blur_px <= 0.01) return 0.0;
  float d = squircle_sdf(local - float2(0.0, off_y), size_px, radius, smoothing);
  float sigma = max(blur_px * 0.5, 0.5);
  float t = clamp(d / sigma, -16.0, 16.0);
  return 1.0 / (1.0 + exp(-1.68 * t));
}

// Pass 0/1: separable Gaussian. Pass 2: the full chain.
float4 glass_fragment(QuadOutput input) : SV_Target
{
  float2 px = input.uv * p_region.xy;
  float4 result;

  if (p_pass.z < 1.5)
  {
    // Separable Gaussian using symmetric recurrence (1 exp() per pixel instead
    // of 2*R+1) and hardware bilinear tap-pairing when step_px == 1.0 (halves
    // texture fetches). Preserves premultiplied RGB and coverage alpha.
    float sigma = max(p_tuning.z, 0.01);
    float2 inv_region = 1.0 / p_region.xy;
    float2 uv_min = 0.5 * inv_region;
    float2 uv_max = 1.0 - uv_min;
    float4 acc = t_source.Sample(s_source, clamp(px * inv_region, uv_min, uv_max));
    float ws = 1.0;
    float span = ceil(3.0 * sigma);
    float step_px = (span > 48.0) ? (span / 48.0) : 1.0;
    int radius = min(48, (int)ceil(span / step_px));
    float a = 0.5 * (step_px * step_px) / (sigma * sigma);
    float r = exp(-a);
    float q = r * r;
    float g = 1.0;
    if (step_px <= 1.0001)
    {
      [loop]
      for (int i = 1; i <= radius; i += 2)
      {
        float w1 = g * r; r *= q; g = w1;
        float w2 = (i + 1 <= radius) ? (g * r) : 0.0;
        if (i + 1 <= radius) { r *= q; g = w2; }
        float w = w1 + w2;
        float dist = (w > 1e-7) ? ((float(i) * w1 + float(i + 1) * w2) / w) : float(i);
        float2 off = p_pass.xy * dist;
        acc += t_source.Sample(s_source, clamp((px + off) * inv_region, uv_min, uv_max)) * w;
        acc += t_source.Sample(s_source, clamp((px - off) * inv_region, uv_min, uv_max)) * w;
        ws += 2.0 * w;
      }
    }
    else
    {
      [loop]
      for (int i = 1; i <= radius; ++i)
      {
        float w = g * r; r *= q; g = w;
        float2 off = p_pass.xy * (float(i) * step_px);
        acc += t_source.Sample(s_source, clamp((px + off) * inv_region, uv_min, uv_max)) * w;
        acc += t_source.Sample(s_source, clamp((px - off) * inv_region, uv_min, uv_max)) * w;
        ws += 2.0 * w;
      }
    }
    result = acc / ws;
  }
  else if (p_figma0.x > 0.5)
  {
    // Figma Liquid Glass physical optical model:
    // squircle SDF -> convex bevel refraction & dispersion -> fill -> directional
    // bevel specular -> dual inner shadows -> gradient inside stroke -> outer drop shadows.
    float2 local = px - p_panel.xy;
    float smoothing = p_figma0.y;
    float radius_px = p_tuning.w;
    float sdf = squircle_sdf(local, p_panel.zw, radius_px, smoothing);
    float aa_w = clamp(fwidth(sdf) * 0.60, 0.55, 0.90);
    float panel_cov = smoothstep(aa_w, -aa_w, sdf);

    // Outer analytical squircle drop shadows (showShadowBehindNode: false).
    // Faded radially along the shadow SDF using a C1-smooth vertical margin blend
    // so asymmetric top/bottom padding never creates a horizontal midline seam.
    float shadow_a = 0.0;
    if (panel_cov < 0.999)
    {
      float pad_l = p_panel.x;
      float pad_t = p_panel.y;
      float pad_r = p_region.x - (p_panel.x + p_panel.z);
      float pad_b = p_region.y - (p_panel.y + p_panel.w);
      float max_r_side = max(min(pad_l, pad_r) - 2.0, 1.0);
      float max_r_top = max(pad_t - 2.0, 1.0);
      float max_r_bot = max(pad_b - 2.0, 1.0);
      float d_panel = max(sdf, 0.0);
      float vy = smoothstep(0.0, max(p_panel.w, 1.0), local.y);
      float avail = lerp(min(max_r_side, max_r_top), min(max_r_side, max_r_bot), vy);
      float radial_fade = smoothstep(avail, avail * 0.25, d_panel);
      float s1 = (p_figma5.z > 0.001)
        ? drop_shadow_mask(local, p_panel.zw, radius_px, smoothing, p_figma5.x, min(p_figma5.y, avail * 1.15)) * p_figma5.z
        : 0.0;
      float s2 = (p_figma5.w > 0.001)
        ? drop_shadow_mask(local, p_panel.zw, radius_px, smoothing, p_figma6.x, min(p_figma6.y, avail * 1.15)) * p_figma5.w
        : 0.0;
      shadow_a = (s1 + s2 * (1.0 - s1)) * radial_fade * p_figma4.w;
    }

    float3 glass_rgb = float3(1.0, 1.0, 1.0);
    float glass_a = 0.0;
    if (panel_cov > 0.001)
    {
      float inside = max(-sdf, 0.0);
      float depth_px = clamp(p_figma0.z, 1.0, min(p_panel.z, p_panel.w) * 0.28);
      // Enlarge the normal SDF corner radius to cover the entire bevel depth so
      // corner quadrants stay C1-smooth instead of forming 45-degree diagonal creases.
      float r_norm = min(max(radius_px, depth_px * 1.05), min(p_panel.z, p_panel.w) * 0.49);
      float2 n2 = float2(
        squircle_sdf(local + float2(1.0, 0.0), p_panel.zw, r_norm, smoothing)
          - squircle_sdf(local - float2(1.0, 0.0), p_panel.zw, r_norm, smoothing),
        squircle_sdf(local + float2(0.0, 1.0), p_panel.zw, r_norm, smoothing)
          - squircle_sdf(local - float2(0.0, 1.0), p_panel.zw, r_norm, smoothing)
      );
      n2 = n2 / max(length(n2), 0.0001);

      float refraction = saturate(p_figma0.w);
      float dispersion = saturate(p_figma1.x);
      float splay = saturate(p_figma1.y);
      float light_angle = p_figma1.z;
      float light_intensity = saturate(p_figma1.w);

      // u = 1 at outer rim, 0 at inside >= depth_px.
      float u = saturate(1.0 - inside / depth_px);
      // Physical convex-lens bevel displacement: flat interior, crisp curved rim.
      float u_smooth = smoothstep(0.0, 1.0, u);
      float dome_slope = u_smooth * (0.18 + 0.96 * pow(u, 1.9));
      float disp_px = refraction * depth_px * 0.27 * dome_slope;

      bool use_clear = p_tuning.z < 0.35;
      float2 uv_min = 0.5 / p_region.xy;
      float2 uv_max = 1.0 - uv_min;
      float3 bg_rgb;
      float bg_a;
      if (disp_px > 0.05)
      {
        float2 tang = float2(-n2.y, n2.x) * (0.45 * smoothstep(0.55, 0.92, u));
        if (dispersion > 0.02)
        {
          // Tight optical RGB chromatic dispersion: preserves crisp dark letter cores
          // with a vivid orange-red / cyan-blue prism rim.
          float spread = dispersion * 0.16;
          float2 uv_r = clamp((px - n2 * disp_px * (1.0 + spread)) / p_region.xy, uv_min, uv_max);
          float2 uv_g = clamp((px - n2 * disp_px) / p_region.xy, uv_min, uv_max);
          float2 uv_b = clamp((px - n2 * disp_px * (1.0 - spread)) / p_region.xy, uv_min, uv_max);
          if (use_clear && u > 0.55)
          {
            float2 dt = tang / p_region.xy;
            float4 cr = 0.5 * (t_scene.Sample(s_source, clamp(uv_r + dt, uv_min, uv_max))
              + t_scene.Sample(s_source, clamp(uv_r - dt, uv_min, uv_max)));
            float4 cg = 0.5 * (t_scene.Sample(s_source, clamp(uv_g + dt, uv_min, uv_max))
              + t_scene.Sample(s_source, clamp(uv_g - dt, uv_min, uv_max)));
            float4 cb = 0.5 * (t_scene.Sample(s_source, clamp(uv_b + dt, uv_min, uv_max))
              + t_scene.Sample(s_source, clamp(uv_b - dt, uv_min, uv_max)));
            bg_rgb = float3(cr.r, cg.g, cb.b);
            bg_a = cg.a;
          }
          else
          {
            float4 cr = use_clear ? t_scene.Sample(s_source, uv_r) : t_source.Sample(s_source, uv_r);
            float4 cg = use_clear ? t_scene.Sample(s_source, uv_g) : t_source.Sample(s_source, uv_g);
            float4 cb = use_clear ? t_scene.Sample(s_source, uv_b) : t_source.Sample(s_source, uv_b);
            bg_rgb = float3(cr.r, cg.g, cb.b);
            bg_a = cg.a;
          }
        }
        else
        {
          float2 uv_g = clamp((px - n2 * disp_px) / p_region.xy, uv_min, uv_max);
          float4 cg = (use_clear && u > 0.55)
            ? 0.5 * (t_scene.Sample(s_source, clamp(uv_g + tang / p_region.xy, uv_min, uv_max))
                + t_scene.Sample(s_source, clamp(uv_g - tang / p_region.xy, uv_min, uv_max)))
            : (use_clear ? t_scene.Sample(s_source, uv_g) : t_source.Sample(s_source, uv_g));
          bg_rgb = cg.rgb;
          bg_a = cg.a;
        }
      }
      else
      {
        float4 c = use_clear ? t_scene.Sample(s_source, input.uv) : t_source.Sample(s_source, input.uv);
        bg_rgb = c.rgb;
        bg_a = c.a;
      }

      bg_a = saturate(bg_a);
      float3 fg_rgb = p_pass.w > 0.5 ? bg_rgb.bgr : bg_rgb;
      if (bg_a > 0.001)
      {
        fg_rgb = saturate(fg_rgb / bg_a);
      }
      else
      {
        fg_rgb = float3(0.0, 0.0, 0.0);
      }

      // Porter-Duff Source-Over in premultiplied space so semi-transparent DWM
      // windows (bg_a < 1.0) stay genuinely translucent instead of turning into
      // opaque black bricks, while opaque scenes (bg_a == 1.0) match identically.
      float3 pm = fg_rgb * bg_a;
      float a = bg_a;

      // Base translucent fill: positive = light porcelain tint, negative = dark smoked-glass tint.
      float raw_fill = p_figma4.z;
      bool is_dark = (raw_fill < 0.0);
      float fill_a = saturate(abs(raw_fill));
      if (!is_dark && bg_a > 0.001)
      {
        // Apple-style Light vibrancy: lift dark covers into luminous tinted glass while
        // preserving hue so dark ink stays >= 7:1 contrast without turning flat white.
        float vib = saturate((fill_a - 0.10) / 0.22);
        if (vib > 0.001)
        {
          float luma = dot(fg_rgb, float3(0.2126, 0.7152, 0.0722));
          float3 chroma = fg_rgb - luma;
          float lifted = lerp(0.58, 0.96, pow(saturate(luma), 0.72));
          float3 vib_rgb = saturate(lifted + chroma * 1.18);
          fg_rgb = lerp(fg_rgb, vib_rgb, vib);
          pm = fg_rgb * bg_a;
        }
      }
      float3 fill_rgb = is_dark ? float3(0.105, 0.106, 0.114) : float3(0.985, 0.992, 1.0);
      pm = fill_rgb * fill_a + pm * (1.0 - fill_a);
      a = fill_a + a * (1.0 - fill_a);

      // Subtle 3D dome depth shading + directional bevel specular lighting.
      float2 L = float2(cos(light_angle), sin(light_angle));
      float key_dir = pow(saturate(dot(n2, -L)), 1.6);
      float opp_dir = pow(saturate(dot(n2, L)), 2.2);
      float bevel = smoothstep(0.0, 1.0, u);
      // Gentle pillowy recession in the flat interior so the bevel reads as raised glass.
      float dome_shade = 1.0 - (is_dark ? 0.055 : 0.032) * (1.0 - bevel) * light_intensity;
      pm *= dome_shade;
      // Keep specular tight along the bevel rim on both dark and light frosted glass
      // so light popovers avoid a hazy milky halo around their perimeter.
      float bevel_pow = is_dark ? 5.0 : 3.2;
      float spec_scale = is_dark ? 0.36 : 0.45;
      float spec_a = (0.09 + 0.28 * key_dir + 0.18 * opp_dir) * pow(bevel, bevel_pow) * light_intensity * spec_scale;
      // Splay internal bevel caustic (prominent on light/clear Prism Warp; omitted as white haze on dark glass).
      if (splay > 0.01)
      {
        float splay_ring = smoothstep(0.22, 0.44, u) * smoothstep(0.76, 0.50, u);
        float splay_side = pow(saturate(dot(n2, -L) * 0.5 + 0.5), 1.8);
        float splay_edge = smoothstep(0.30, 0.44, u) * smoothstep(0.66, 0.48, u);
        // Subtle dark outer refraction trough + bright inner caustic lip (light/clear only).
        pm *= (1.0 - (is_dark ? 0.025 : 0.045) * splay * splay_ring * splay_side);
        if (!is_dark)
        {
          spec_a = saturate(spec_a + splay_edge * 0.22 * splay * splay_side);
        }
      }
      float sa_spec = saturate(spec_a);
      pm = float3(1.0, 1.0, 1.0) * sa_spec + pm * (1.0 - sa_spec);
      a = sa_spec + a * (1.0 - sa_spec);

      // Dual analytical white inner shadows (top highlight + bottom glow).
      float in1 = (p_figma3.z > 0.001)
        ? inner_shadow_mask(local, p_panel.zw, radius_px, smoothing, p_figma3.x, p_figma3.y) * p_figma3.z
        : 0.0;
      float in2 = (p_figma3.w > 0.001)
        ? inner_shadow_mask(local, p_panel.zw, radius_px, smoothing, p_figma4.x, p_figma4.y) * p_figma3.w
        : 0.0;
      float inner_a = saturate(in1 + in2 * (1.0 - in1));
      pm = float3(1.0, 1.0, 1.0) * inner_a + pm * (1.0 - inner_a);
      a = inner_a + a * (1.0 - inner_a);

      // Vertical-gradient INSIDE stroke: specular white on Dark/Clear/Lens; subtle cool-slate
      // hairline on Light frosted surfaces so edges stay crisp over both dark covers and white desktops.
      float sw = p_figma2.x;
      if (sw > 0.05 && inside <= sw + aa_w)
      {
        // Inset the stroke's outer ramp slightly past the AA fringe so dark Light-mode
        // rim strokes never stack on top of black outer shadow coverage along corner arcs.
        float stroke_cov = smoothstep(aa_w * 0.35, aa_w * 1.15, inside)
          * smoothstep(sw + aa_w * 0.5, sw - aa_w * 0.5, inside);
        float ty = saturate(local.y / max(p_panel.w, 1.0));
        float sa = (ty < 0.5)
          ? lerp(p_figma2.y, p_figma2.z, ty * 2.0)
          : lerp(p_figma2.z, p_figma2.w, (ty - 0.5) * 2.0);
        float st_a = saturate(sa * stroke_cov);
        float3 stroke_rgb = (!is_dark && fill_a > 0.15)
          ? float3(0.18, 0.22, 0.28)
          : float3(1.0, 1.0, 1.0);
        pm = stroke_rgb * st_a + pm * (1.0 - st_a);
        a = st_a + a * (1.0 - st_a);
      }

      glass_rgb = (a > 0.0001) ? saturate(pm / a) : float3(0.0, 0.0, 0.0);
      glass_a = saturate(a) * p_figma4.w;
    }

    // Composite glass over outer drop shadow in straight alpha without dark AA seam.
    float g_a = glass_a * panel_cov;
    float s_a = shadow_a * (1.0 - panel_cov) * p_figma4.w;
    float total_a = g_a + s_a;
    float3 out_rgb = (total_a > 0.0001) ? (glass_rgb * g_a) / total_a : float3(0.0, 0.0, 0.0);
    if (p_region.z > 0.5)
    {
      out_rgb = out_rgb.bgr;
    }
    result = float4(out_rgb, total_a);
  }
  else
  {
    // The composite pass: the blurred backdrop is bound as t_source.
    float2 local = px - p_panel.xy;
    float sdf = rounded_rect_sdf(local, p_panel.zw, p_tuning.w);
    float inside = -sdf;
    float4 sampled4 = t_source.Sample(s_source, input.uv);
    float3 sampled = sampled4.rgb;
    float sampled_a = sampled4.a;
    float gloss = 0.0;
    float pointer_spot = 0.0;
    float pointer_key = 0.0;
    if (p_liquid.x > 0.0)
    {
      // The SDF normal follows both straight sides and circular corners.
      float2 n = float2(
        rounded_rect_sdf(local + float2(0.5,0.0), p_panel.zw,p_tuning.w) - rounded_rect_sdf(local - float2(0.5,0.0),p_panel.zw,p_tuning.w),
        rounded_rect_sdf(local + float2(0.0,0.5), p_panel.zw,p_tuning.w) - rounded_rect_sdf(local - float2(0.0,0.5),p_panel.zw,p_tuning.w));
      n = n / max(length(n),0.0001);
      bool is_droplet = p_light.w > 0.5;
      bool is_vertical = p_light.w > 1.5;
      float band_scale = 1.0;
      float2 refract_n = n;
      if (is_droplet)
      {
        // Weight meniscus curvature along the active selector travel axis so
        // horizontal tabs emphasize left/right caps while vertical rails
        // emphasize top/bottom row transitions without smearing side margins.
        float2 axis_w = is_vertical ? float2(0.45, 1.15) : float2(1.12, 0.62);
        refract_n = n * axis_w;
        float rn_len = length(refract_n);
        if (rn_len > 0.0001) { refract_n /= rn_len; }
        band_scale = is_vertical ? (0.58 + 0.52 * abs(n.y)) : (0.64 + 0.44 * abs(n.x));
      }
      float local_band = max(p_liquid.y * band_scale, 2.0);
      float edge = saturate(1.0 - max(inside,0.0) / local_band);
      float e_smooth = smoothstep(0.0, 1.0, edge);
      edge = e_smooth * e_smooth;
      float2 lens_uv = clamp((px - refract_n * p_liquid.x * edge) / p_region.xy,0.5/p_region.xy,1.0-0.5/p_region.xy);
      if (is_droplet || p_tuning.z < 0.8)
      {
        // Selector liquid droplet: crystal-clear interior with curved meniscus
        // refraction, RGB dispersion and soft edge blur around the outer rim.
        float disp = is_droplet ? 0.16 : 0.06;
        float2 uv_r = clamp((px - refract_n * p_liquid.x * edge * (1.0 + disp)) / p_region.xy,0.5/p_region.xy,1.0-0.5/p_region.xy);
        float2 uv_b = clamp((px - refract_n * p_liquid.x * edge * (1.0 - disp)) / p_region.xy,0.5/p_region.xy,1.0-0.5/p_region.xy);
        float4 c_r = t_scene.Sample(s_source, uv_r);
        float4 c_g = t_scene.Sample(s_source, lens_uv);
        float4 c_b = t_scene.Sample(s_source, uv_b);
        float4 b_r = t_source.Sample(s_source, uv_r);
        float4 b_g = t_source.Sample(s_source, lens_uv);
        float4 b_b = t_source.Sample(s_source, uv_b);
        float3 clear_disp = float3(c_r.r, c_g.g, c_b.b);
        float3 blur_disp = float3(b_r.r, b_g.g, b_b.b);
        float rim_blur = is_droplet ? smoothstep(0.18, 0.92, e_smooth) * 0.45 : 0.14;
        sampled = lerp(clear_disp, blur_disp, rim_blur);
        sampled_a = lerp(c_g.a, b_g.a, rim_blur);
      }
      else
      {
        float4 refracted = t_source.Sample(s_source,lens_uv);
        float4 clear_edge = t_scene.Sample(s_source,lens_uv);
        float4 combined = lerp(refracted,clear_edge,0.42*edge);
        sampled = combined.rgb;
        sampled_a = combined.a;
      }
      float key = pow(saturate(dot(n,float2(-0.447214,-0.894427))),3.0);
      float2 light_delta = (local / p_panel.zw - p_light.xy) * float2(p_panel.z / p_panel.w, 1.0);
      pointer_spot = exp(-dot(light_delta,light_delta) / 0.16) * p_light.z;
      float2 light_direction = normalize(float2((p_light.x - 0.5)*1.5, -1.0 + p_light.y*0.5));
      pointer_key = pow(saturate(dot(n,light_direction)),3.0);
      key = lerp(key,pointer_key,p_light.z);
      float bounce = pow(saturate(dot(n,float2(0.707107,0.707107))),5.0);
      gloss = ((key + bounce*0.35)*p_liquid.z + pointer_spot*0.14)*edge;
    }
    // A live-window capture is B8G8R8A8; swap back before touching luma.
    float fg_a = saturate(sampled_a);
    float3 fg_rgb = p_pass.w > 0.5 ? sampled.bgr : sampled;
    if (fg_a > 0.001)
    {
      fg_rgb = saturate(fg_rgb / fg_a);
      // saturate(s) around the Rec.709 luma.
      float luma = dot(fg_rgb, float3(0.2126, 0.7152, 0.0722));
      fg_rgb = luma + (fg_rgb - luma) * p_tuning.x;
      // contrast(c) around mid grey.
      fg_rgb = (fg_rgb - 0.5) * p_tuning.y + 0.5;
    }
    else
    {
      fg_rgb = p_tint.xyz;
    }

    // The tint element (Porter-Duff over the blurred foreground coverage).
    float glass_a = p_tint.w + fg_a * (1.0 - p_tint.w);
    float3 rgb = (glass_a > 0.0001)
      ? (p_tint.xyz * p_tint.w + fg_rgb * fg_a * (1.0 - p_tint.w)) / glass_a
      : p_tint.xyz;
    float out_a = glass_a;

    // The rim: a 1px inset band on the rounded-rect edge, gradient from the
    // highlight (top) to the shadow (bottom). Peaks 0.5px inside the edge.
    if (inside <= 3.2)
    {
      float coverage = p_light.w > 0.5
        ? smoothstep(0.0, 0.95, inside) * smoothstep(3.2, 0.75, inside)
        : saturate(1.0 - abs(inside - 0.5));
      if (coverage > 0.0 && (p_light.w > 0.5 || inside <= 1.5))
      {
        float gradient = 1.0 - (px.y - p_panel.y) / p_panel.w;
        float3 rim = p_rim_lo.rgb + (p_rim_hi.rgb - p_rim_lo.rgb) * gradient;
        float rim_alpha = (p_rim_lo.a + (p_rim_hi.a - p_rim_lo.a) * gradient) * coverage;
        if (p_liquid.x > 0.0 && p_light.z > 0.0) {
          float spec_rim = coverage * (0.06 + 0.22 * pointer_key + 0.16 * pointer_spot);
          if (p_light.w > 0.5) {
            rim_alpha = max(rim_alpha * 0.65, spec_rim * 0.45);
            rim = lerp(rim, p_rim_hi.rgb, saturate(pointer_key * 0.45 + pointer_spot * 0.35) * p_light.z);
          } else {
            rim_alpha = lerp(rim_alpha, spec_rim, p_light.z);
            rim = lerp(rim, p_rim_hi.rgb, p_light.z * 0.35);
          }
        }
        float next_a = rim_alpha + out_a * (1.0 - rim_alpha);
        rgb = (next_a > 0.0001) ? (rim * rim_alpha + rgb * out_a * (1.0 - rim_alpha)) / next_a : rim;
        out_a = next_a;
      }
    }

    // Specular gloss over the glass shell.
    float final_a = gloss + out_a * (1.0 - gloss);
    rgb = (final_a > 0.0001) ? (1.0 * gloss + rgb * out_a * (1.0 - gloss)) / final_a : 1.0;

    // Corner pixels outside the shape stay transparent with smooth derivative AA.
    float aa_w = max(fwidth(sdf), 0.75);
    float corner_alpha = p_liquid.x > 0.0 ? smoothstep(aa_w, -aa_w, sdf) : (sdf > 0.5 ? 0.0 : 1.0);
    corner_alpha *= p_liquid.w * final_a;
    // A caller rendering straight into a B8G8R8A8 surface (the swap chain's
    // own format, which the surface pass samples back as RGBA) needs the
    // channels stored in that order. `p_region.z` selects it per pass.
    if (p_region.z > 0.5)
    {
      rgb = rgb.bgr;
    }
    result = float4(rgb, corner_alpha);
  }

  return result;
}
