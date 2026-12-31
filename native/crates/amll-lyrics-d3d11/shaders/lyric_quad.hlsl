// Instanced GPU lyric quad shader: renders cached RowAtlas strips (A8 monochrome
// or BGRA8 color emoji), analytical smoothstep karaoke sweeps, per-word/per-char
// transforms, vertical bg-slot clipping, rounded hover pills, and interlude dots
// in a single instanced draw call with zero per-frame Direct2D redraws.

cbuffer QuadGlobals : register(b0) {
    float2 viewport_size;   // logical DIPs (vw, vh)
    float2 inv_viewport;    // (1/vw, 1/vh)
    float edge_feather_px;  // vertical viewport edge feather (0 = disabled)
    uint output_straight;   // 1 = straight alpha RGB, 0 = premultiplied RGBA
    uint mask_only;         // 0 = color/sharp (gamma), 1 = linear R8 mask (bloom/shadow), 2 = gamma R8 mask (defocus)
    uint base_instance;     // starting offset into `instances` for multi-page runs
    float bottom_fade_inset_px; // bottom fade-out inset in DIPs (0 = disabled)
    float enhanced_contrast;    // DirectWrite grayscale enhanced contrast (0..1)
    float2 _pad_bot;
    float4 gamma_ratios;        // DirectWrite alpha-correction polynomial coefficients
};

struct QuadInstance {
    float4 dst_rect;     // x0, y0, width, height (logical DIPs, pre-transform)
    float4 uv_rect;      // u0, v0, u_width, v_height (normalized atlas UVs)
    float4 xform_row0;   // 2D affine matrix row 0: (m11, m21, m31, clip_left)
    float4 xform_row1;   // 2D affine matrix row 1: (m12, m22, m32, clip_right)
    float4 sweep;        // grad_start, inv_fade_w (>0: horiz X, <0: vert Y), lit_alpha, unlit_alpha
    float4 color_mode;   // r, g, b, mode (0=mono_a8, 1=color_bgra, 2=rounded_pill, 3=circle_dot)
    float4 clip_extra;   // clip_top, clip_bottom, corner_radius_px, feather_mode (0=off,1=vpY,2=clipX,3=clipY)
};

StructuredBuffer<QuadInstance> instances : register(t0);
Texture2D atlas_tex                      : register(t1);
SamplerState linear_clamp                : register(s0);

struct VsOut {
    float4 pos       : SV_POSITION;
    float2 uv        : TEXCOORD0;
    float2 local_px  : TEXCOORD1; // logical pixel position BEFORE row transform (for sweep X/Y)
    float2 screen_px : TEXCOORD2; // logical pixel position AFTER transform (for clip & feather)
    float4 sweep     : TEXCOORD3;
    float4 color_mode: TEXCOORD4;
    float4 clip_extra: TEXCOORD5;
    float2 rect_size : TEXCOORD6;
    float2 local_uv  : TEXCOORD7;
    float2 clip_x    : TEXCOORD8;
};

static const float2 QUAD_CORNERS[6] = {
    float2(0.0, 0.0),
    float2(1.0, 0.0),
    float2(0.0, 1.0),
    float2(1.0, 0.0),
    float2(1.0, 1.0),
    float2(0.0, 1.0),
};

VsOut vs_quad(uint vid : SV_VertexID, uint iid : SV_InstanceID) {
    QuadInstance inst = instances[iid + base_instance];
    float2 corner = QUAD_CORNERS[vid];

    float2 lp = inst.dst_rect.xy + corner * inst.dst_rect.zw;
    // Apply 2D affine transform (matches D2D Matrix3x2: x' = x*M11 + y*M21 + M31).
    float2 sp = float2(
        lp.x * inst.xform_row0.x + lp.y * inst.xform_row0.y + inst.xform_row0.z,
        lp.x * inst.xform_row1.x + lp.y * inst.xform_row1.y + inst.xform_row1.z
    );

    float2 ndc = float2(
        sp.x * inv_viewport.x * 2.0 - 1.0,
        1.0 - sp.y * inv_viewport.y * 2.0
    );

    VsOut o;
    o.pos = float4(ndc, 0.0, 1.0);
    o.uv = inst.uv_rect.xy + corner * inst.uv_rect.zw;
    o.local_px = lp;
    o.screen_px = sp;
    o.sweep = inst.sweep;
    o.color_mode = inst.color_mode;
    o.clip_extra = inst.clip_extra;
    o.rect_size = inst.dst_rect.zw;
    o.local_uv = corner;
    o.clip_x = float2(inst.xform_row0.w, inst.xform_row1.w);
    return o;
}

float4 sample_atlas_filtered(float2 uv) {
    float tw = 1.0, th = 1.0;
    atlas_tex.GetDimensions(tw, th);
    float2 tex_size = float2(tw, th);
    float2 dx = ddx(uv);
    float2 dy = ddy(uv);
    float footprint = max(length(dx * tex_size), length(dy * tex_size));
    float4 center = atlas_tex.Sample(linear_clamp, uv);
    if (footprint <= 1.02) {
        return center;
    }
    // 4-tap screen-space subpixel area filter matching 2x supersampled linear coverage.
    float4 s0 = atlas_tex.SampleLevel(linear_clamp, uv + (-0.25 * dx - 0.25 * dy), 0.0);
    float4 s1 = atlas_tex.SampleLevel(linear_clamp, uv + ( 0.25 * dx - 0.25 * dy), 0.0);
    float4 s2 = atlas_tex.SampleLevel(linear_clamp, uv + (-0.25 * dx + 0.25 * dy), 0.0);
    float4 s3 = atlas_tex.SampleLevel(linear_clamp, uv + ( 0.25 * dx + 0.25 * dy), 0.0);
    float4 filtered = (s0 + s1 + s2 + s3) * 0.25;
    float blend = saturate((footprint - 1.0) * 2.0);
    return lerp(center, filtered, blend);
}

float4 ps_quad(VsOut i) : SV_TARGET {
    // Optional vertical & horizontal slot clips.
    if (i.screen_px.y < i.clip_extra.x || i.screen_px.y > i.clip_extra.y) {
        discard;
    }
    if (i.clip_x.y > i.clip_x.x && (i.screen_px.x < i.clip_x.x || i.screen_px.x > i.clip_x.y)) {
        discard;
    }

    float feather = 1.0;
    if (edge_feather_px > 0.5 || bottom_fade_inset_px > 0.5) {
        float fm = i.clip_extra.w;
        if (fm > 2.5 && edge_feather_px > 0.5) {
            // Vertical clip-bound edge feather (for overflowing vertical desktop lyric columns).
            float y = i.screen_px.y;
            feather = smoothstep(i.clip_extra.x, i.clip_extra.x + edge_feather_px, y)
                    * smoothstep(i.clip_extra.y, i.clip_extra.y - edge_feather_px, y);
        } else if (fm > 1.5 && fm <= 2.5 && edge_feather_px > 0.5 && i.clip_x.y > i.clip_x.x) {
            // Horizontal clip-bound edge feather (for overflowing horizontal desktop lyric rows).
            float x = i.screen_px.x;
            feather = smoothstep(i.clip_x.x, i.clip_x.x + edge_feather_px, x)
                    * smoothstep(i.clip_x.y, i.clip_x.y - edge_feather_px, x);
        } else if (fm > 0.5 && fm < 1.5) {
            // Standard vertical viewport edge feather (+ optional bottom chrome fade inset).
            float y = i.screen_px.y;
            float top_f = (edge_feather_px > 0.5) ? smoothstep(0.0, edge_feather_px, y) : 1.0;
            float bot_inset = max(0.0, bottom_fade_inset_px);
            float eff_bot = max(0.0, viewport_size.y - bot_inset);
            float bot_fw = (bot_inset > 0.5) ? max(edge_feather_px, 44.0) : edge_feather_px;
            float bot_f = (bot_fw > 0.5) ? smoothstep(0.0, bot_fw, eff_bot - y) : 1.0;
            feather = top_f * bot_f;
        }
    }

    // Analytical smoothstep karaoke sweep in local (pre-transform) X or Y space.
    float alpha_scale = i.sweep.z;
    if (i.sweep.y > 0.0) {
        float t = saturate((i.local_px.x - i.sweep.x) * i.sweep.y);
        float s = t * t * (3.0 - 2.0 * t);
        alpha_scale = lerp(i.sweep.z, i.sweep.w, s);
    } else if (i.sweep.y < 0.0) {
        float t = saturate((i.local_px.y - i.sweep.x) * (-i.sweep.y));
        float s = t * t * (3.0 - 2.0 * t);
        alpha_scale = lerp(i.sweep.z, i.sweep.w, s);
    }

    float mode = i.color_mode.w;
    float3 rgb = i.color_mode.rgb;
    float cov = 0.0;

    if (mode < 0.5) {
        // Mode 0: Linear monochrome coverage in A8_UNORM (.a channel).
        cov = sample_atlas_filtered(i.uv).a;
        if (mask_only != 1) {
            // Single-pass DirectWrite light-on-dark gamma & contrast compensation
            // applied AFTER linear 4-tap supersampled area integration (shared by
            // sharp foreground and defocus R8 pass so blur->sharp handoff is seamless).
            float brightness = dot(rgb, float3(0.30, 0.59, 0.11));
            float k = enhanced_contrast * saturate(4.0 * (0.75 - brightness));
            float contrasted = cov * (k + 1.0) / (cov * k + 1.0);
            float4 g = gamma_ratios;
            float correction = (g.x * brightness + g.y) * contrasted + (g.z * brightness + g.w);
            cov = saturate(contrasted + contrasted * (1.0 - contrasted) * correction);
        }
    } else if (mode < 1.5) {
        // Mode 1: Premultiplied BGRA8 color emoji / fallback atlas.
        float4 texel = sample_atlas_filtered(i.uv);
        cov = texel.a;
        if (cov > 1e-4) {
            float3 straight_tex = saturate(texel.rgb / cov);
            float max_c = max(straight_tex.r, max(straight_tex.g, straight_tex.b));
            float min_c = min(straight_tex.r, min(straight_tex.g, straight_tex.b));
            // Monochrome glyphs are drawn white into BGRA8 fallback pages; tint them
            // with `color_mode.rgb` (preserving Light theme ink) while keeping emoji colors.
            float is_white_mono = step(max_c - min_c, 0.04) * step(0.92, min_c);
            rgb = lerp(straight_tex, i.color_mode.rgb, is_white_mono);
        }
    } else if (mode < 2.5) {
        // Mode 2: Anti-aliased SDF rounded hover pill.
        float2 half_sz = i.rect_size * 0.5;
        float r = min(i.clip_extra.z, min(half_sz.x, half_sz.y));
        float2 p = abs((i.local_uv - 0.5) * i.rect_size) - (half_sz - r);
        float dist = length(max(p, 0.0)) + min(max(p.x, p.y), 0.0) - r;
        float aa = max(fwidth(dist), 0.5);
        cov = saturate(0.5 - dist / aa);
    } else {
        // Mode 3: Anti-aliased SDF circle (interlude dot).
        float radius = min(i.rect_size.x, i.rect_size.y) * 0.5;
        float dist = length((i.local_uv - 0.5) * i.rect_size) - radius;
        float aa = max(fwidth(dist), 0.5);
        cov = saturate(0.5 - dist / aa);
    }

    float out_a = saturate(cov * alpha_scale * feather);
    if (out_a <= 1e-4) {
        discard;
    }

    if (mask_only != 0) {
        return float4(out_a, out_a, out_a, out_a);
    }
    if (output_straight != 0) {
        return float4(rgb, out_a);
    }
    return float4(rgb * out_a, out_a);
}
