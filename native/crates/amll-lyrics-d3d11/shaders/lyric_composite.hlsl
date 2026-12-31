// Compositor shader: blends single-channel R8_UNORM Dual-Kawase depth-of-field
// blur pyramid and dual-layer long-syllable bloom over `clear_rgba` directly into
// `present`. Sharp foreground lyrics are blended directly onto `present` afterwards
// via instanced GPU quads, eliminating the 3840x2160 full-screen `sharp` texture.

cbuffer CompositeParams : register(b0) {
    float2 viewport_size;
    float edge_feather_px;
    float bloom_strength;
    float4 clear_rgba;
    float4 text_rgb_pad;    // xyz = style.text_rgb, w = bottom_fade_inset_px (DIPs)
    float4 shadow_rgba;     // xyz = ambient shadow color, w = opacity (0 = disabled)
    uint enable_blur;
    uint has_bloom;
    uint output_straight_alpha;
    uint has_sharp_tex;
};

Texture2D defocus_src_tex  : register(t0); // R8_UNORM
Texture2D blur_near_tex    : register(t1); // R8_UNORM
Texture2D blur_mid_tex     : register(t2); // R8_UNORM
Texture2D blur_far_tex     : register(t3); // R8_UNORM
Texture2D bloom_tex        : register(t4); // R8_UNORM
Texture2D bloom_core_tex   : register(t5); // R8_UNORM
Texture2D blur_lut_tex     : register(t6); // 1x256 R8_UNORM vertical blur_norm LUT
Texture2D sharp_premul_tex : register(t7); // Optional premultiplied BGRA8 foreground+shadow pass
Texture2D ambient_shadow_tex : register(t8); // Optional blurred R8_UNORM ambient contrast halo
SamplerState linear_clamp  : register(s0);

struct VsOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VsOut vs_fullscreen(uint id : SV_VertexID) {
    VsOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv;
    o.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return o;
}

float4 ps_composite(VsOut i) : SV_TARGET {
    float y_px = i.uv.y * viewport_size.y;
    float top_feather = (edge_feather_px > 0.5)
        ? smoothstep(0.0, edge_feather_px, y_px)
        : 1.0;
    float bot_inset = max(0.0, text_rgb_pad.w);
    float eff_bot = max(0.0, viewport_size.y - bot_inset);
    float bot_feather_w = (bot_inset > 0.5) ? max(edge_feather_px, 44.0) : edge_feather_px;
    float bot_feather = (bot_feather_w > 0.5)
        ? smoothstep(0.0, bot_feather_w, eff_bot - y_px)
        : 1.0;
    float feather = top_feather * bot_feather;

    float3 base_rgb = text_rgb_pad.rgb;
    float3 bloom_rgb = saturate(base_rgb * float3(1.0, 0.995, 0.985));

    float defocus_a = 0.0;
    float b = 0.0;
    if (enable_blur != 0) {
        // O(1) 1D LUT lookup replaces per-pixel 32-row loop; only samples the 2 adjacent mips.
        b = saturate(blur_lut_tex.SampleLevel(linear_clamp, float2(0.5, i.uv.y), 0.0).r);
        if (b < 0.25) {
            float l0 = defocus_src_tex.Sample(linear_clamp, i.uv).r;
            float l1 = blur_near_tex.Sample(linear_clamp, i.uv).r;
            // Deadzone below the 0.05px sharp handoff keeps l0 100% crisp right before switching.
            float t = saturate((b - 0.012) / (0.25 - 0.012));
            defocus_a = lerp(l0, l1, t);
        } else if (b < 0.58) {
            float l1 = blur_near_tex.Sample(linear_clamp, i.uv).r;
            float l2 = blur_mid_tex.Sample(linear_clamp, i.uv).r;
            defocus_a = lerp(l1, l2, (b - 0.25) / 0.33);
        } else {
            float l2 = blur_mid_tex.Sample(linear_clamp, i.uv).r;
            float l3 = blur_far_tex.Sample(linear_clamp, i.uv).r;
            // Cap far-mip weight so distant rows stay recognizably soft rather than washing out.
            defocus_a = lerp(l2, l3, saturate((b - 0.58) / 0.42) * 0.85);
        }
    }

    float3 defocus_rgb = saturate(base_rgb * lerp(float3(1.0, 1.0, 1.0), float3(0.97, 0.98, 1.0), saturate(b * 4.0)));
    float4 lyrics = float4(defocus_rgb * defocus_a, defocus_a);

    if (has_bloom != 0) {
        float ink_luma = dot(base_rgb, float3(0.2126, 0.7152, 0.0722));
        float dark_ink_bloom_gate = smoothstep(0.22, 0.58, ink_luma);
        float core = bloom_core_tex.Sample(linear_clamp, i.uv).r;
        float wide = bloom_tex.Sample(linear_clamp, i.uv).r;
        float ba = saturate((core * 0.74 + wide * 0.56) * bloom_strength * dark_ink_bloom_gate);
        float4 bloom = float4(bloom_rgb * ba, ba);
        lyrics += bloom * (1.0 - lyrics.a);
    }

    lyrics *= feather;

    if (shadow_rgba.a > 0.002) {
        float sm = ambient_shadow_tex.Sample(linear_clamp, i.uv).r;
        float sa = saturate(sm * shadow_rgba.a) * feather;
        float4 sh = float4(shadow_rgba.rgb * sa, sa);
        lyrics = lyrics + sh * (1.0 - lyrics.a);
    }

    if (has_sharp_tex != 0) {
        float4 fg = sharp_premul_tex.Sample(linear_clamp, i.uv);
        lyrics = fg + lyrics * (1.0 - fg.a);
    }

    float4 bg = float4(clear_rgba.rgb * clear_rgba.a, clear_rgba.a);
    float4 out_premul = lyrics + bg * (1.0 - lyrics.a);
    if (output_straight_alpha != 0) {
        float a = saturate(out_premul.a);
        // Keep transparent pixels seeded with `base_rgb` so subsequent straight-alpha
        // sharp quad blending (`SRC_ALPHA / INV_SRC_ALPHA`) has zero dark fringe.
        float3 rgb = (a > 1e-4) ? saturate(out_premul.rgb / a) : base_rgb;
        return float4(rgb, a);
    }
    return out_premul;
}
