// Full-bleed poster -> live immersion background Fusion compositor.
//
// Expected bindings:
//   t0 : primary poster (static cover or live motion cover frame, RGBA8 / BGRA8)
//   t1 : live BackgroundRenderer present SRV
//   t2 : optional secondary poster for track crossfade / static->motion fade-in
//   s0 : linear clamp sampler
//   b1 : PosterBlendParams (80 bytes, 16-byte aligned)
//
// Layout contract:
//   - Left-side Fusion (center_t == 0): full-bleed left poster dissolves over a
//     wide, creamy cosine mist (~35% of stage width) completing right around
//     `lyrics_x` so there is no hard vertical seam while keeping lyrics legible.
//   - Centered Fusion (center_t -> 1, lyrics hidden): poster expands to its
//     natural full-height maximum range (up to 100% width for widescreen motion
//     covers with zero side mist; symmetric outer-edge dissolve into color-blob
//     wings only where leftover space exists).
//   - Smooth entry/exit via `g_blend.x` (`fusion_mix`): at `0.0` the output
//     matches `t_bg` identically so Classic <-> Fusion and mode switches have
//     zero brightness pop.
//   - On-demand bottom dissolve aligns to the lowered control strip (y = 0.66..0.94)
//     and activates only when `g_blend.w` (lower control luminance) is bright.

cbuffer PosterBlendParams : register(b1) {
    float4 g_dims;          // (win_w, win_h, poster_a_w, poster_a_h)
    float4 g_motion;        // (time_sec, beat_flash, beat_wobble, poster_wobble_strength)
    float4 g_blend;         // (fusion_toggle_mix, avg_luma_smooth, motion_blend, bottom_luma_smooth)
    float4 g_spill;         // (spill_r, spill_g, spill_b, spill_strength) live Ambilight edge glow
    float4 g_layout;        // (lyrics_x_norm, center_t, poster_b_alpha, enter_alpha)
    float4 g_poster_b_dims; // (poster_b_w, poster_b_h, 0.0, 0.0)
};

Texture2D t_poster   : register(t0);
Texture2D t_bg       : register(t1);
Texture2D t_poster_b : register(t2);
SamplerState s_linear : register(s0);

struct VsOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VsOut vs_main(uint id : SV_VertexID) {
    float2 pos[4] = {
        float2(-1.0,  1.0),
        float2( 1.0,  1.0),
        float2(-1.0, -1.0),
        float2( 1.0, -1.0),
    };
    float2 uv[4] = {
        float2(0.0, 0.0),
        float2(1.0, 0.0),
        float2(0.0, 1.0),
        float2(1.0, 1.0),
    };
    VsOut o;
    o.pos = float4(pos[id], 0.0, 1.0);
    o.uv  = uv[id];
    return o;
}

float4 ps_copy(VsOut i) : SV_Target {
    return t_poster.Sample(s_linear, i.uv);
}

float4 ps_poster_blend(VsOut i) : SV_Target {
    // 1. Poster framing:
    //    - Side mode (center_t == 0): generous left stage (~53.4% on 16:9 for 1:1).
    //    - Centered mode (center_t -> 1, lyrics hidden): natural full-height range
    //      up to 100% window width so widescreen motion covers fill the whole frame
    //      and square/portrait covers maximize display before color-blob wings fill
    //      only the leftover side space.
    float win_aspect = max(g_dims.x, 1.0) / max(g_dims.y, 1.0);
    float poster_a_aspect = max(g_dims.z, 1.0) / max(g_dims.w, 1.0);
    float poster_b_alpha = saturate(g_layout.z);
    float poster_b_w = (g_poster_b_dims.x > 0.5) ? g_poster_b_dims.x : g_dims.z;
    float poster_b_h = (g_poster_b_dims.y > 0.5) ? g_poster_b_dims.y : g_dims.w;
    float poster_b_aspect = max(poster_b_w, 1.0) / max(poster_b_h, 1.0);
    float poster_aspect = lerp(poster_a_aspect, poster_b_aspect, poster_b_alpha);
    float center_t = saturate(g_layout.y);
    float toggle_t = saturate(g_blend.x);
    float enter_t = saturate(g_layout.w);
    // Keep the 0.14 stagger strictly on Classic <-> Fusion toggling (to clear
    // the Classic rounded card) while mode switches into an already-Fusion window
    // fade in directly via `enter_t` without exposing a static backdrop flash.
    float toggle_s = toggle_t * toggle_t * (3.0 - 2.0 * toggle_t);
    float mix_s = toggle_s * enter_t;
    float poster_t = smoothstep(0.14, 1.0, toggle_t);
    float poster_vis_t = poster_t * enter_t;

    float side_stage_frac = clamp(min(poster_aspect, 1.15) / max(win_aspect, 0.5) * 0.95, 0.47, 0.545);
    float center_stage_frac = clamp(poster_aspect / max(win_aspect, 0.5), 0.34, 1.0);
    float stage_frac = lerp(side_stage_frac, center_stage_frac, center_t);
    float stage_w = max(g_dims.x * stage_frac, 1.0);
    float stage_h = max(g_dims.y, 1.0);
    float stage_aspect = stage_w / stage_h;

    float poster_cx = lerp(stage_frac * 0.5, 0.5, center_t);

    // 2. Preserve 100% of the live animated fluid immersion background, scaling
    //    velvet/spill/cap smoothly by `mix_s` so `mix_s == 0` is identical to `t_bg`.
    float bright_cover = smoothstep(0.46, 0.68, g_blend.y);
    float3 bg_lin = pow(max(t_bg.Sample(s_linear, i.uv).rgb, 0.0), 2.2);
    float bg_luma = dot(bg_lin, float3(0.2126, 0.7152, 0.7222));
    float velvet_dark = lerp(0.76, 1.00, smoothstep(0.015, 0.20, bg_luma));
    float velvet = lerp(1.0, lerp(velvet_dark, 1.00, bright_cover), mix_s);
    float3 bg_velvet = bg_lin * velvet;

    float2 suv = float2((i.uv.x - poster_cx) / stage_frac + 0.5, i.uv.y);
    float2 anchor = float2(0.50, 0.50);
    float2 rel_a = suv - anchor;
    float x_scale_a = 1.0;
    if (poster_a_aspect > stage_aspect) {
        x_scale_a = stage_aspect / poster_a_aspect;
        rel_a.x *= x_scale_a;
    } else {
        rel_a.y *= poster_a_aspect / stage_aspect;
    }
    float2 rel_b = suv - anchor;
    float x_scale_b = 1.0;
    if (poster_b_aspect > stage_aspect) {
        x_scale_b = stage_aspect / poster_b_aspect;
        rel_b.x *= x_scale_b;
    } else {
        rel_b.y *= poster_b_aspect / stage_aspect;
    }
    float x_scale = lerp(x_scale_a, x_scale_b, poster_b_alpha);

    float wobble_c   = clamp(g_motion.z, -0.35, 1.35);
    float flash_c    = saturate(g_motion.y);
    float poster_wob = max(g_motion.w, 0.0);
    float motion_b   = saturate(g_blend.z);
    float idle_ken   = (1.0 - motion_b) * (0.005 + 0.005 * sin(g_motion.x * 0.24));
    float beat_zoom  = (wobble_c * 0.014 + flash_c * 0.004) * poster_wob;
    float enter_zoom = 1.0 + (1.0 - poster_t) * 0.055;
    float zoom = max((1.004 + beat_zoom + idle_ken) * enter_zoom, 0.996);
    float2 puv_a = anchor + rel_a / zoom;
    float2 puv_b = anchor + rel_b / zoom;

    // 3. Natural wide-mist dissolve:
    //    - Side mode (center_t == 0): wide creamy cosine ramp (~35% of stage width)
    //      finishing smoothly just past `lyrics_x` (where residual opacity is <4%),
    //      eliminating hard vertical seams on high-contrast covers. During toggle
    //      transitions (`poster_t < 1`), the mist edge unfurls smoothly left->right.
    //    - Centered mode (center_t -> 1): only feathers the outer boundary when
    //      real side wings exist (`side_gap > 0`), leaving 16:9 full-bleed motion
    //      covers 100% edge-to-edge without artificial fog borders.
    float half_suv = 0.50 * zoom / max(x_scale, 0.001);
    float x_tex_max = poster_cx + half_suv * stage_frac;
    float x_tex_min = poster_cx - half_suv * stage_frac;

    float lyrics_x = (g_layout.x > 0.1) ? g_layout.x : 0.490;
    float x_end_side_full = min(min(side_stage_frac - 0.012, lyrics_x + 0.022), x_tex_max);
    float x_end_side = lerp(max(x_end_side_full * 0.62, 0.24), x_end_side_full, poster_t);
    float side_feather_w = side_stage_frac * lerp(0.35, 0.37, bright_cover);
    float x_start_side = max(x_end_side - side_feather_w, 0.16);
    float t_edge_side = saturate((i.uv.x - x_start_side) / max(x_end_side - x_start_side, 0.08));
    float t_cos_side = 0.5 - 0.5 * cos(t_edge_side * 3.14159265);
    float t_right_side = pow(max(t_cos_side, 0.0), 1.18);

    float side_gap = max(0.5 - center_stage_frac * 0.5, 0.0);
    float center_edge_w = smoothstep(0.012, 0.060, side_gap);
    float center_feather_w = clamp(center_stage_frac * 0.19, 0.055, 0.105);

    float x_end_center_r = min(poster_cx + stage_frac * 0.5, x_tex_max);
    float x_start_center_r = max(x_end_center_r - center_feather_w, poster_cx);
    float t_edge_cr = saturate((i.uv.x - x_start_center_r) / max(x_end_center_r - x_start_center_r, 0.04));
    float t_cos_cr = 0.5 - 0.5 * cos(t_edge_cr * 3.14159265);
    float right_oob = smoothstep(x_tex_max - 0.004, x_tex_max, i.uv.x) * center_edge_w;
    float t_right_center = max(pow(max(t_cos_cr, 0.0), 1.18) * center_edge_w, right_oob);

    float t_right = lerp(t_right_side, t_right_center, center_t);
    float x_start_r = lerp(x_start_side, x_start_center_r, center_t);
    float x_end_r = lerp(x_end_side, x_end_center_r, center_t);

    float x_end_l = max(poster_cx - stage_frac * 0.5, x_tex_min);
    float x_start_l = min(x_end_l + center_feather_w, poster_cx);
    float t_edge_l = saturate((x_start_l - i.uv.x) / max(x_start_l - x_end_l, 0.04));
    float t_cos_l = 0.5 - 0.5 * cos(t_edge_l * 3.14159265);
    float left_mist = pow(max(t_cos_l, 0.0), 1.18) * center_edge_w * smoothstep(0.0, 0.18, center_t);
    float left_oob = (1.0 - smoothstep(x_tex_min, x_tex_min + 0.004, i.uv.x)) * center_edge_w;
    float t_left = max(left_mist, left_oob * step(0.001, center_t));

    // 3b. Live Ambilight edge spill from motion covers: washes smoothly from
    //     the seam(s) outward into the mist with liquid damping, then passes
    //     through the lyrics luminance cap so lyrics never glare.
    float spill_strength = saturate(g_spill.w) * mix_s;
    if (spill_strength > 0.001) {
        float y_c = (i.uv.y - 0.50) * 2.0;
        float spill_y = 1.0 - 0.26 * y_c * y_c;
        float right_spill_w = lerp(1.0, center_edge_w, center_t);
        float spill_in_r = smoothstep(x_start_r - 0.04, x_end_r - 0.02, i.uv.x);
        float spill_out_r = exp(-max(i.uv.x - (x_end_r - 0.06), 0.0) * 3.0);
        float spill_env = spill_in_r * spill_out_r * right_spill_w;
        if (center_t > 0.01 && center_edge_w > 0.001) {
            float spill_in_l = smoothstep(x_start_l + 0.04, x_end_l + 0.02, i.uv.x);
            float spill_out_l = exp(-max((x_end_l + 0.06) - i.uv.x, 0.0) * 3.0);
            spill_env = max(spill_env, spill_in_l * spill_out_l * center_t * center_edge_w);
        }
        spill_env *= spill_y * spill_strength;
        float3 spill_col = max(g_spill.rgb, 0.0);
        float3 tint_mul = lerp(float3(1.0, 1.0, 1.0), spill_col * 1.75 + 0.35, 0.52);
        bg_velvet = lerp(bg_velvet, bg_velvet * tint_mul, spill_env * 0.60)
                  + spill_col * (spill_env * 0.18);
    }

    float bg_v_luma = dot(bg_velvet, float3(0.2126, 0.7152, 0.7222));
    float lyrics_zone = smoothstep(x_end_r - 0.10, x_end_r + 0.02, i.uv.x) * (1.0 - center_t);
    float max_luma = lerp(0.30, 0.22, lyrics_zone) + bright_cover * 0.035;
    if (bg_v_luma > max_luma && mix_s > 0.001) {
        float compressed = max_luma + (bg_v_luma - max_luma) * 0.25;
        float cap_scale = compressed / max(bg_v_luma, 1e-4);
        bg_velvet *= lerp(1.0, cap_scale, mix_s);
    }

    // 4. On-demand bottom dissolve aligned to Fusion's lowered control strip
    //    (y = 78%..96%): activates only when the lower cover area is bright
    //    enough to hurt white-control contrast; dark bottoms stay untouched.
    float bot_need     = smoothstep(0.46, 0.70, g_blend.w);
    float t_bot_raw    = saturate((i.uv.y - 0.66) / 0.28);
    float t_bot_cos    = 0.5 - 0.5 * cos(t_bot_raw * 3.14159265);
    float t_bot        = pow(max(t_bot_cos, 0.0), 0.86);
    float bot_dissolve = t_bot * bot_need * 0.92;

    float poster_mask = (1.0 - t_right) * (1.0 - t_left) * (1.0 - bot_dissolve) * poster_vis_t;

    // 5. Perceptual sRGB blend (with per-poster aspect sampling for seamless
    //    static<->motion and track crossfades), upscale-gated CAS-lite sharpening
    //    for low-res artwork fallback, and 1/255 IGN dithering.
    float2 clamped_puv_a = saturate(puv_a);
    float3 poster_raw = max(t_poster.SampleLevel(s_linear, clamped_puv_a, 0.0).rgb, 0.0);
    float upscale = stage_h / max(g_dims.w, 1.0);
    float sharp_amt = smoothstep(1.15, 2.40, upscale) * 0.42 * lerp(1.0, 0.45, motion_b);
    if (sharp_amt > 0.005 && poster_mask > 0.005) {
        float2 px_step = 1.0 / max(g_dims.zw, float2(1.0, 1.0));
        float3 n_col = max(t_poster.SampleLevel(s_linear, saturate(clamped_puv_a + float2(0.0, -px_step.y)), 0.0).rgb, 0.0);
        float3 s_col = max(t_poster.SampleLevel(s_linear, saturate(clamped_puv_a + float2(0.0,  px_step.y)), 0.0).rgb, 0.0);
        float3 w_col = max(t_poster.SampleLevel(s_linear, saturate(clamped_puv_a + float2(-px_step.x, 0.0)), 0.0).rgb, 0.0);
        float3 e_col = max(t_poster.SampleLevel(s_linear, saturate(clamped_puv_a + float2( px_step.x, 0.0)), 0.0).rgb, 0.0);
        float3 mn = min(poster_raw, min(min(n_col, s_col), min(w_col, e_col)));
        float3 mx = max(poster_raw, max(max(n_col, s_col), max(w_col, e_col)));
        float3 amp = saturate(min(mn, 1.0 - mx) / max(mx, 1e-4));
        float3 w_cas = -sqrt(amp) * (0.14 * sharp_amt);
        poster_raw = saturate((poster_raw + (n_col + s_col + w_col + e_col) * w_cas) / max(1.0 + 4.0 * w_cas, 1e-4));
    }
    float3 poster_lin = pow(poster_raw, 2.2);
    if (poster_b_alpha > 0.001) {
        float2 clamped_puv_b = saturate(puv_b);
        float3 poster_b_lin = pow(max(t_poster_b.SampleLevel(s_linear, clamped_puv_b, 0.0).rgb, 0.0), 2.2);
        poster_lin = lerp(poster_lin, poster_b_lin, poster_b_alpha);
    }
    float3 poster_srgb = pow(max(poster_lin, 0.0), 1.0 / 2.2);
    float3 bg_srgb     = pow(max(bg_velvet, 0.0), 1.0 / 2.2);
    float3 srgb        = lerp(bg_srgb, poster_srgb, poster_mask);

    float ign = frac(52.9829189 * frac(dot(i.pos.xy, float2(0.06711056, 0.00583715))));
    srgb = saturate(srgb + (ign - 0.5) / 255.0);
    return float4(srgb, 1.0);
}
