// Full-bleed poster -> live immersion background Fusion compositor.
//
// Expected bindings:
//   t0 : primary poster (static cover or live motion cover frame, RGBA8 / BGRA8)
//   t1 : live BackgroundRenderer present SRV
//   t2 : optional secondary poster for track crossfade / static->motion fade-in
//   t3 : landscape 64x64 linear stratified extension field (or portrait deep frosted canvas)
//   t4 : medium-scale optical bokeh pass (192x108 landscape / 96x160 portrait)
//   t5 : 64x1 per-row seam LUT (sticker_mask, feather_w, reserved, dof_mix)
//   t6 : 64x1 symmetric left-edge linear RGB profile (for Centered Extended wings)
//   s0 : linear clamp sampler
//   b1 : PosterBlendParams (144 bytes, 16-byte aligned)

cbuffer PosterBlendParams : register(b1) {
    float4 g_dims;          // (win_w, win_h, poster_a_w, poster_a_h)
    float4 g_motion;        // (time_sec, beat_flash, beat_wobble, poster_wobble_strength)
    float4 g_blend;         // (fusion_toggle_mix, avg_luma_smooth, motion_blend, bottom_luma_smooth)
    float4 g_spill;         // (spill_r, spill_g, spill_b, spill_strength) live Ambilight edge glow
    float4 g_layout;        // (lyrics_x_norm, center_t, poster_b_alpha, enter_alpha)
    float4 g_poster_b_dims; // (poster_b_w, poster_b_h, extended_glass_mix, hdr_16f)
    float4 g_ext_style;     // (grain_strength, drift_allowance, right_edge_inset, ext_v2_active)
    float4 g_ext_gpu;       // (cut_x, uniform_seam_fw, temporal_alpha_signed, motion_gpu_mode)
    float4 g_ext_morandi;   // (morandi_r, morandi_g, morandi_b, white_paper_conf)
};

Texture2D t_poster    : register(t0);
Texture2D t_bg        : register(t1);
Texture2D t_poster_b  : register(t2);
Texture2D t_ext_blur  : register(t3);
Texture2D t_ext_mid   : register(t4);
Texture2D t_seam_lut  : register(t5);
Texture2D t_left_edge : register(t6);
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

// Clamps cover UV cleanly inside the detected frame-safe border without folding
// back into the cover interior (used for medium optical bokeh bridges on both
// landscape and portrait seams).
float2 clamp_cover_uv(float2 puv, float inset) {
    float e = clamp(inset, 0.005, 0.085);
    return float2(clamp(puv.x, e, 1.0 - e), clamp(puv.y, e, 1.0 - e));
}

// C2-smooth 4-tap cubic B-spline upscale eliminating bilinear Mach bands on
// soft frosted gradients.
float3 sample_bicubic_bspline(Texture2D tex, float2 uv) {
    float ew, eh;
    tex.GetDimensions(ew, eh);
    float2 ext_sz = max(float2(ew, eh), float2(1.0, 1.0));
    float2 tc = uv * ext_sz - 0.5;
    float2 f = frac(tc);
    float2 f2 = f * f;
    float2 f3 = f2 * f;
    float2 w0 = (1.0 - 3.0 * f + 3.0 * f2 - f3) / 6.0;
    float2 w1 = (4.0 - 6.0 * f2 + 3.0 * f3) / 6.0;
    float2 w2 = (1.0 + 3.0 * f + 3.0 * f2 - 3.0 * f3) / 6.0;
    float2 w3 = f3 / 6.0;
    float2 s0 = w0 + w1;
    float2 s1 = w2 + w3;
    float2 uv0 = (floor(tc) - 0.5 + w1 / max(s0, 1e-4)) / ext_sz;
    float2 uv1 = (floor(tc) + 1.5 + w3 / max(s1, 1e-4)) / ext_sz;
    float3 c00 = max(tex.SampleLevel(s_linear, saturate(float2(uv0.x, uv0.y)), 0.0).rgb, 0.0);
    float3 c10 = max(tex.SampleLevel(s_linear, saturate(float2(uv1.x, uv0.y)), 0.0).rgb, 0.0);
    float3 c01 = max(tex.SampleLevel(s_linear, saturate(float2(uv0.x, uv1.y)), 0.0).rgb, 0.0);
    float3 c11 = max(tex.SampleLevel(s_linear, saturate(float2(uv1.x, uv1.y)), 0.0).rgb, 0.0);
    return (c00 * s0.x + c10 * s1.x) * s0.y + (c01 * s0.x + c11 * s1.x) * s1.y;
}

// 5-tap pre-filter so fine stickers/text/stripes never alias into the 192x108 prep buffer.
float3 sample_ext_prefilter(Texture2D tex, float2 uv) {
    float2 d = float2(0.018, 0.018);
    float3 c  = max(tex.SampleLevel(s_linear, uv, 0.0).rgb, 0.0) * 0.36;
    c += max(tex.SampleLevel(s_linear, saturate(uv + float2( d.x,  d.y)), 0.0).rgb, 0.0) * 0.16;
    c += max(tex.SampleLevel(s_linear, saturate(uv + float2(-d.x,  d.y)), 0.0).rgb, 0.0) * 0.16;
    c += max(tex.SampleLevel(s_linear, saturate(uv + float2( d.x, -d.y)), 0.0).rgb, 0.0) * 0.16;
    c += max(tex.SampleLevel(s_linear, saturate(uv + float2(-d.x, -d.y)), 0.0).rgb, 0.0) * 0.16;
    return c;
}

// Pass 1 (192x108): renders the aligned poster with seamless right/left edge
// extension into the low-res blur buffer (including track crossfade).
float4 ps_ext_prep(VsOut i) : SV_Target {
    float win_aspect = max(g_dims.x, 1.0) / max(g_dims.y, 1.0);
    float poster_a_aspect = max(g_dims.z, 1.0) / max(g_dims.w, 1.0);
    float poster_b_alpha = saturate(g_layout.z);
    float poster_b_w = (g_poster_b_dims.x > 0.5) ? g_poster_b_dims.x : g_dims.z;
    float poster_b_h = (g_poster_b_dims.y > 0.5) ? g_poster_b_dims.y : g_dims.w;
    float poster_b_aspect = max(poster_b_w, 1.0) / max(poster_b_h, 1.0);
    float poster_aspect = lerp(poster_a_aspect, poster_b_aspect, poster_b_alpha);
    float center_t = saturate(g_layout.y);
    float toggle_t = saturate(g_blend.x);
    float poster_t = smoothstep(0.14, 1.0, toggle_t);
    float wobble_c   = clamp(g_motion.z, -0.35, 1.35);
    float flash_c    = saturate(g_motion.y);
    float poster_wob = max(g_motion.w, 0.0);
    float motion_b   = saturate(g_blend.z);
    float idle_ken   = (1.0 - motion_b) * (0.005 + 0.005 * sin(g_motion.x * 0.24));
    float beat_zoom  = (wobble_c * 0.014 + flash_c * 0.004) * poster_wob;
    float enter_zoom = 1.0 + (1.0 - poster_t) * 0.055;
    float zoom = max((1.004 + beat_zoom + idle_ken) * enter_zoom, 0.996);

    float2 anchor = float2(0.50, 0.50);
    float2 puv_a;
    float2 puv_b;
    if (g_layout.x < 0.0) {
        float v_stage_h_frac = clamp(win_aspect / max(min(poster_aspect, 1.08), 0.72), 0.52, 0.64);
        float v_stage_aspect = max(g_dims.x, 1.0) / max(g_dims.y * v_stage_h_frac, 1.0);
        float2 suv = float2(i.uv.x, i.uv.y / v_stage_h_frac);
        float2 rel_a = suv - anchor;
        if (poster_a_aspect > v_stage_aspect) {
            rel_a.x *= v_stage_aspect / poster_a_aspect;
        } else {
            rel_a.y *= poster_a_aspect / v_stage_aspect;
        }
        float2 rel_b = suv - anchor;
        if (poster_b_aspect > v_stage_aspect) {
            rel_b.x *= v_stage_aspect / poster_b_aspect;
        } else {
            rel_b.y *= poster_b_aspect / v_stage_aspect;
        }
        float inset = g_ext_style.z;
        puv_a = clamp_cover_uv(anchor + rel_a / zoom, inset);
        puv_b = clamp_cover_uv(anchor + rel_b / zoom, inset);
    } else {
        float side_stage_frac = clamp(min(poster_aspect, 1.18) / max(win_aspect, 0.5) * 0.98, 0.49, 0.565);
        float center_stage_frac = clamp(poster_aspect / max(win_aspect, 0.5), 0.34, 1.0);
        float stage_frac = lerp(side_stage_frac, center_stage_frac, center_t);
        float stage_aspect = max(g_dims.x * stage_frac, 1.0) / max(g_dims.y, 1.0);
        float poster_cx = lerp(stage_frac * 0.5, 0.5, center_t);

        float2 suv = float2((i.uv.x - poster_cx) / stage_frac + 0.5, i.uv.y);
        float2 rel_a = suv - anchor;
        if (poster_a_aspect > stage_aspect) {
            rel_a.x *= stage_aspect / poster_a_aspect;
        } else {
            rel_a.y *= poster_a_aspect / stage_aspect;
        }
        float2 rel_b = suv - anchor;
        if (poster_b_aspect > stage_aspect) {
            rel_b.x *= stage_aspect / poster_b_aspect;
        } else {
            rel_b.y *= poster_b_aspect / stage_aspect;
        }
        float inset = g_ext_style.z;
        puv_a = clamp_cover_uv(anchor + rel_a / zoom, inset);
        puv_b = clamp_cover_uv(anchor + rel_b / zoom, inset);
    }

    float3 col = sample_ext_prefilter(t_poster, puv_a);
    if (poster_b_alpha > 0.001) {
        float3 col_b = sample_ext_prefilter(t_poster_b, puv_b);
        col = lerp(col, col_b, poster_b_alpha);
    }
    return float4(col, 1.0);
}

// Multi-scale separable 13-tap Gaussian used across optical blur passes.
float4 ext_blur_1d(float2 uv, float2 step_uv) {
    static const float w[7] = { 0.156, 0.145, 0.116, 0.080, 0.047, 0.024, 0.010 };
    float3 sum = t_poster.SampleLevel(s_linear, uv, 0.0).rgb * w[0];
    [unroll]
    for (int k = 1; k <= 6; k++) {
        float2 off = step_uv * (float)k;
        sum += (t_poster.SampleLevel(s_linear, saturate(uv + off), 0.0).rgb
              + t_poster.SampleLevel(s_linear, saturate(uv - off), 0.0).rgb) * w[k];
    }
    return float4(sum, 1.0);
}

float4 ps_ext_blur_h(VsOut i) : SV_Target {
    float tw, th;
    t_poster.GetDimensions(tw, th);
    return ext_blur_1d(i.uv, float2(1.5 / max(tw, 1.0), 0.0));
}

float4 ps_ext_blur_v(VsOut i) : SV_Target {
    float tw, th;
    t_poster.GetDimensions(tw, th);
    return ext_blur_1d(i.uv, float2(0.0, 1.5 / max(th, 1.0)));
}

// Samples primary/secondary cover crossfade in perceptual sRGB using each
// poster's own aspect-aligned UV (eliminates stretching/sliding during Static <-> Motion).
float3 sample_cover_srgb_ab(float2 puv_a, float2 puv_b) {
    float3 sa = max(t_poster.SampleLevel(s_linear, saturate(puv_a), 0.0).rgb, 0.0);
    float pb = saturate(g_layout.z);
    if (pb > 0.001) {
        float3 sb = max(t_poster_b.SampleLevel(s_linear, saturate(puv_b), 0.0).rgb, 0.0);
        sa = lerp(sa, sb, pb);
    }
    return sa;
}

float3 lin_to_srgb3(float3 c) {
    return pow(max(c, 0.0), 1.0 / 2.2);
}

float srgb_luma3(float3 s) {
    return dot(s, float3(0.2126, 0.7152, 0.0722));
}

// Maps screen vertical UV `v` into aligned poster `puv.y` for a specific poster aspect.
float landscape_poster_y_for(float v, float p_aspect) {
    float win_aspect = max(g_dims.x, 1.0) / max(g_dims.y, 1.0);
    float center_t = saturate(g_layout.y);
    float side_stage_frac = clamp(min(p_aspect, 1.18) / max(win_aspect, 0.5) * 0.98, 0.49, 0.565);
    float center_stage_frac = clamp(p_aspect / max(win_aspect, 0.5), 0.34, 1.0);
    float stage_frac = lerp(side_stage_frac, center_stage_frac, center_t);
    float stage_aspect = max(g_dims.x * stage_frac, 1.0) / max(g_dims.y, 1.0);
    float y_scale = (p_aspect < stage_aspect) ? (p_aspect / max(stage_aspect, 0.001)) : 1.0;
    return clamp(0.5 + (v - 0.5) * y_scale / 1.006, 0.012, 0.988);
}

// Computes exact visible right-edge `cut_x` for a specific poster aspect.
float landscape_cut_x_for(float p_aspect) {
    float win_aspect = max(g_dims.x, 1.0) / max(g_dims.y, 1.0);
    float lyrics_x = (g_layout.x > 0.1) ? g_layout.x : 0.520;
    float side_stage_frac = clamp(min(p_aspect, 1.18) / max(win_aspect, 0.5) * 0.98, 0.49, 0.565);
    float stage_aspect = max(g_dims.x * side_stage_frac, 1.0) / max(g_dims.y, 1.0);
    float poster_cx = side_stage_frac * 0.5;
    float x_scale = (p_aspect > stage_aspect) ? (stage_aspect / max(p_aspect, 0.001)) : 1.0;
    float half_suv = 0.50 / max(x_scale, 0.001);
    float x_tex_max = poster_cx + half_suv * side_stage_frac;
    float x_cut_win = min(x_tex_max, lyrics_x + 0.035);
    float suv_x = (x_cut_win - poster_cx) / side_stage_frac + 0.5;
    return clamp(0.5 + (suv_x - 0.5) * x_scale, 0.56, 1.0);
}

// Perceptual sRGB edge strip sampler with floored gradient damping (`dir_in = -1` right, `+1` left).
// Keeps solid covers 100% exact while eliminating +20% linear-light blowup on high-contrast clutter.
float3 sample_edge_strip_srgb(
    float x_a,
    float y_a,
    float x_b,
    float y_b,
    float dir_in,
    out float out_chaos
) {
    float3 s0 = sample_cover_srgb_ab(float2(x_a, y_a), float2(x_b, y_b));
    float3 s1 = sample_cover_srgb_ab(float2(x_a + dir_in * 0.018, y_a), float2(x_b + dir_in * 0.018, y_b));
    float3 s2 = sample_cover_srgb_ab(float2(x_a + dir_in * 0.038, y_a), float2(x_b + dir_in * 0.038, y_b));
    float3 s3 = sample_cover_srgb_ab(float2(x_a + dir_in * 0.060, y_a), float2(x_b + dir_in * 0.060, y_b));
    float g0 = length(s0 - s1);
    float g1 = 0.5 * (length(s1 - s0) + length(s1 - s2));
    float g2 = 0.5 * (length(s2 - s1) + length(s2 - s3));
    float g3 = length(s3 - s2);
    out_chaos = 0.25 * (g0 + g1 + g2 + g3);
    float w0 = (0.35 + 0.65 * exp(-3.5 * g0)) * 1.00;
    float w1 = (0.35 + 0.65 * exp(-3.5 * g1)) * 0.85;
    float w2 = (0.35 + 0.65 * exp(-3.5 * g2)) * 0.65;
    float w3 = (0.35 + 0.65 * exp(-3.5 * g3)) * 0.45;
    float ws = max(w0 + w1 + w2 + w3, 1e-4);
    return (s0 * w0 + s1 * w1 + s2 * w2 + s3 * w3) / ws;
}

// Pass 4 (24x24, perceptual sRGB in RGBA16F): downsamples cover interior without
// linear-light highlight blowup for serene ambient harmony on cluttered & motion covers.
float4 ps_ext_amb_prep(VsOut i) : SV_Target {
    float2 puv = lerp(float2(0.06, 0.06), float2(0.94, 0.94), i.uv);
    float2 d = float2(0.025, 0.025);
    float3 c = sample_cover_srgb_ab(puv, puv) * 0.36
             + sample_cover_srgb_ab(puv + float2( d.x,  d.y), puv + float2( d.x,  d.y)) * 0.16
             + sample_cover_srgb_ab(puv + float2(-d.x,  d.y), puv + float2(-d.x,  d.y)) * 0.16
             + sample_cover_srgb_ab(puv + float2( d.x, -d.y), puv + float2( d.x, -d.y)) * 0.16
             + sample_cover_srgb_ab(puv + float2(-d.x, -d.y), puv + float2(-d.x, -d.y)) * 0.16;
    return float4(c, 1.0);
}

// C1-smooth soft-knee luminance compression avoiding single-contour Mach bands.
float soft_compress_luma(float x, float knee, float slope) {
    float w = max(knee * 0.35, 1e-4);
    float d = x - (knee - w);
    if (d <= 0.0) {
        return x;
    }
    float t = min(d / (2.0 * w), 1.0);
    float quad = x - (1.0 - slope) * w * t * t;
    float lin = knee + (x - knee) * slope;
    return (d < 2.0 * w) ? quad : lin;
}

// Pass 7 (64x64, linear RGBA16F): Pure GPU zero-latency 2D optical extension field.
// - Solid/uniform chromatic covers (`brat`, `honeybee`): 100% pure untouched original color!
// - Pure-white paper covers (`minor`, `The Secret of Us`, W2): curated Morandi gallery!
// - Dark-void covers with bright cropped foregrounds (`Future Nostalgia`): clean dark sky!
// - Textured/horizon covers (`Kyoto`, `Nettles`): preserves crisp 2-layer stratification!
// - Cluttered/high-contrast covers (`Fuck My Computer`, `Red Wine Supernova`): perceptual
//   sampling + non-monotonic wide convergence + gentle glare comfort (zero zebra glare!).
float4 ps_ext_field_gpu(VsOut i) : SV_Target {
    float u = i.uv.x;
    float v = i.uv.y;
    float motion_mode = saturate(g_ext_gpu.w);
    float inset = lerp(clamp(g_ext_style.z, 0.010, 0.085), 0.015, motion_mode);
    float pa_aspect = max(g_dims.z, 1.0) / max(g_dims.w, 1.0);
    float pb_w = (g_poster_b_dims.x > 0.5) ? g_poster_b_dims.x : g_dims.z;
    float pb_h = (g_poster_b_dims.y > 0.5) ? g_poster_b_dims.y : g_dims.w;
    float pb_aspect = max(pb_w, 1.0) / max(pb_h, 1.0);
    float x_ra = clamp(landscape_cut_x_for(pa_aspect) - inset, 0.50, 0.992);
    float x_rb = clamp(landscape_cut_x_for(pb_aspect) - inset, 0.50, 0.992);
    float x_l = clamp(inset, 0.008, 0.10);

    // 1. 8-tap vertical perimeter consensus (with 3-tap vertical micro-averaging per tap
    //    so moving edges on motion covers never step-jitter): measures true achromatic
    //    dark voids (without misfiring on dark green/tinted shadows) AND clutter/banding.
    static const float ref_y[8] = { 0.06, 0.18, 0.30, 0.42, 0.54, 0.67, 0.80, 0.94 };
    float3 dark_sum = float3(0.0, 0.0, 0.0);
    float dark_w_sum = 0.0;
    float dark_frac = 0.0;
    float3 ref_srgb_mean = float3(0.0, 0.0, 0.0);
    float3 ref_srgb[8];
    float edge_chaos_sum = 0.0;
    float d_lr_ref_sum = 0.0;
    [unroll]
    for (int k = 0; k < 8; k++) {
        float y_c = ref_y[k];
        float y_u = saturate(y_c - 0.022);
        float y_d = saturate(y_c + 0.022);
        float rya = landscape_poster_y_for(y_c, pa_aspect);
        float ryb = landscape_poster_y_for(y_c, pb_aspect);
        float ch_r = 0.0;
        float ch_l = 0.0;
        float ch_tmp = 0.0;
        float3 rs_c = sample_edge_strip_srgb(x_ra, rya, x_rb, ryb, -1.0, ch_r);
        float3 rs_u = sample_edge_strip_srgb(
            x_ra, landscape_poster_y_for(y_u, pa_aspect),
            x_rb, landscape_poster_y_for(y_u, pb_aspect),
            -1.0, ch_tmp
        );
        float3 rs_d = sample_edge_strip_srgb(
            x_ra, landscape_poster_y_for(y_d, pa_aspect),
            x_rb, landscape_poster_y_for(y_d, pb_aspect),
            -1.0, ch_tmp
        );
        float3 rs = rs_c * 0.50 + (rs_u + rs_d) * 0.25;
        float3 ls = sample_edge_strip_srgb(x_l,  rya, x_l,  ryb,  1.0, ch_l);
        ref_srgb[k] = rs;
        ref_srgb_mean += rs;
        edge_chaos_sum += ch_r;
        d_lr_ref_sum += length(rs - ls);
        float rl = srgb_luma3(rs);
        float r_max = max(rs.r, max(rs.g, rs.b));
        float r_min = min(rs.r, min(rs.g, rs.b));
        float r_ch = r_max - r_min;
        float r_sat = r_ch / max(r_max, 0.06);
        float r_achrom = (1.0 - smoothstep(0.032, 0.075, r_ch))
            * (1.0 - smoothstep(0.28, 0.55, r_sat));
        float dw = exp(-12.0 * rl) * (0.15 + 0.85 * r_achrom);
        dark_sum += rs * dw;
        dark_w_sum += dw;
        dark_frac += smoothstep(0.145, 0.075, rl) * r_achrom;
    }
    ref_srgb_mean *= 0.125;
    float edge_chaos_mean = edge_chaos_sum * 0.125;
    float d_lr_ref_mean = d_lr_ref_sum * 0.125;
    float edge_v_var = 0.0;
    [unroll]
    for (int k2 = 0; k2 < 8; k2++) {
        edge_v_var += length(ref_srgb[k2] - ref_srgb_mean);
    }
    edge_v_var *= 0.125;

    float tv = 0.0;
    [unroll]
    for (int k3 = 0; k3 < 7; k3++) {
        tv += length(ref_srgb[k3] - ref_srgb[k3 + 1]);
    }
    float net_tb = length(ref_srgb[0] - ref_srgb[7]);
    float non_mono = max(tv - net_tb, 0.0);

    float3 top_mid_srgb = sample_cover_srgb_ab(
        float2(lerp(x_l, x_ra, 0.65), landscape_poster_y_for(0.06, pa_aspect)),
        float2(lerp(x_l, x_rb, 0.65), landscape_poster_y_for(0.06, pb_aspect))
    );
    float top_mid_l = srgb_luma3(top_mid_srgb);
    float top_max = max(top_mid_srgb.r, max(top_mid_srgb.g, top_mid_srgb.b));
    float top_min = min(top_mid_srgb.r, min(top_mid_srgb.g, top_mid_srgb.b));
    float top_ch = top_max - top_min;
    float top_sat = top_ch / max(top_max, 0.06);
    float top_achrom = (1.0 - smoothstep(0.032, 0.075, top_ch))
        * (1.0 - smoothstep(0.28, 0.55, top_sat));
    float top_dw = exp(-12.0 * top_mid_l) * (0.15 + 0.85 * top_achrom);
    dark_sum += top_mid_srgb * top_dw;
    dark_w_sum += top_dw;
    dark_frac = (dark_frac + smoothstep(0.145, 0.075, top_mid_l) * top_achrom) * (1.0 / 9.0);

    float3 dark_srgb = dark_sum / max(dark_w_sum, 1e-4);
    float dark_l = srgb_luma3(dark_srgb);
    float d_max = max(dark_srgb.r, max(dark_srgb.g, dark_srgb.b));
    float d_min = min(dark_srgb.r, min(dark_srgb.g, dark_srgb.b));
    float d_ch = d_max - d_min;
    float d_sat = d_ch / max(d_max, 0.06);
    float dark_achromatic = (1.0 - smoothstep(0.035, 0.080, d_ch))
        * (1.0 - smoothstep(0.30, 0.58, d_sat));
    float dark_void_conf = smoothstep(0.28, 0.44, dark_frac)
        * smoothstep(0.145, 0.085, dark_l)
        * dark_achromatic;

    // Non-monotonic / chaotic photography confidence:
    // - 0.0 on solid/sky covers (`brat`, `honeybee`) and symmetric 2-layer horizons (`Kyoto`, `Nettles`);
    // - ~1.0 on zebra-striped / cluttered rooms (`Red Wine Supernova`, `Fuck My Computer`).
    float clutter_conf = max(
        smoothstep(0.32, 0.78, non_mono),
        smoothstep(0.10, 0.24, edge_chaos_mean)
            * smoothstep(0.08, 0.20, d_lr_ref_mean)
            * smoothstep(0.08, 0.16, edge_v_var)
    ) * (1.0 - dark_void_conf);

    // 2. Progressive 7-tap vertical spread in perceptual sRGB: stays crisp (0.16) on
    //    true horizons (`Kyoto`) and widens smoothly (up to 0.42) on zebra-cluttered edges.
    float spread = lerp(0.16, 0.42, clutter_conf) * smoothstep(0.03, 0.88, u);
    float v_taps[7] = {
        saturate(v - spread),
        saturate(v - spread * 0.667),
        saturate(v - spread * 0.333),
        v,
        saturate(v + spread * 0.333),
        saturate(v + spread * 0.667),
        saturate(v + spread)
    };
    float v_wts[7] = { 0.07, 0.13, 0.19, 0.22, 0.19, 0.13, 0.07 };

    float3 srgb_acc = float3(0.0, 0.0, 0.0);
    float spike_acc = 0.0;
    float d_lr_acc = 0.0;

    [unroll]
    for (int t = 0; t < 7; t++) {
        float vt = v_taps[t];
        float sm = (1.0 - motion_mode) * saturate(t_seam_lut.SampleLevel(s_linear, float2(vt, 0.5), 0.0).x);
        float vt_safe = (vt < 0.5) ? max(vt, 0.17) : min(vt, 0.83);
        float vt_use = lerp(vt, vt_safe, smoothstep(0.15, 0.55, sm));
        float pya = landscape_poster_y_for(vt_use, pa_aspect);
        float pyb = landscape_poster_y_for(vt_use, pb_aspect);

        float ch_r = 0.0;
        float ch_l = 0.0;
        float3 ers = sample_edge_strip_srgb(x_ra, pya, x_rb, pyb, -1.0, ch_r);
        float3 els = sample_edge_strip_srgb(x_l,  pya, x_l,  pyb,  1.0, ch_l);
        float d_lr = length(ers - els);
        float lr_agree = 1.0 - smoothstep(0.05, 0.18, d_lr);
        d_lr_acc += d_lr * v_wts[t];

        // Reject thin symmetric decorative frame lines & top/bottom title bars on dark
        // covers (e.g. Between Two Lungs) without ever breaking real wide horizons.
        float vt_nb = (vt_use < 0.5) ? min(vt_use + 0.068, 0.96) : max(vt_use - 0.068, 0.04);
        float dummy_nb = 0.0;
        float3 nb_srgb = sample_edge_strip_srgb(
            x_ra, landscape_poster_y_for(vt_nb, pa_aspect),
            x_rb, landscape_poster_y_for(vt_nb, pb_aspect),
            -1.0, dummy_nb
        );
        float ers_l = srgb_luma3(ers);
        float nb_l = srgb_luma3(nb_srgb);
        float nb_diff = length(ers - nb_srgb);
        float near_edge_band = max(1.0 - smoothstep(0.08, 0.18, vt_use), smoothstep(0.82, 0.92, vt_use));
        float nb_is_dark = smoothstep(dark_l + 0.12, dark_l + 0.03, nb_l);
        float nb_bright_spike = near_edge_band
            * smoothstep(0.09, 0.24, nb_diff)
            * smoothstep(0.035, 0.14, ers_l - nb_l);
        float edge_stroke = near_edge_band * nb_is_dark * smoothstep(0.06, 0.18, ch_r);
        float thin_ridge = max(nb_bright_spike, edge_stroke);
        float lr_protect = lr_agree * (1.0 - thin_ridge);

        float luma_ex = ers_l - dark_l;
        float col_ex = length(ers - dark_srgb);
        float fg_spike = dark_void_conf
            * smoothstep(0.045, 0.20, max(luma_ex, col_ex * 0.62))
            * (1.0 - lr_protect);
        float3 e_clean = lerp(ers, dark_srgb, fg_spike);

        srgb_acc += e_clean * v_wts[t];
        spike_acc += fg_spike * v_wts[t];
    }

    // 3. Perceptual frame ambient harmony (strictly 0% on solid covers `brat`/`honeybee`,
    //    jet-black voids, and W2 Morandi covers; deepens equilibrium on cluttered & motion scenes).
    float non_uniform = smoothstep(0.03, 0.14, max(edge_v_var, d_lr_acc * 0.85));
    float white_conf = saturate(g_ext_morandi.w);
    float amb_mix = smoothstep(0.06, 0.86, u)
        * (lerp(0.20, 0.54, clutter_conf) * non_uniform
           + 0.26 * motion_mode * smoothstep(0.015, 0.08, max(edge_v_var, d_lr_acc)))
        * (1.0 - dark_void_conf)
        * (1.0 - white_conf);
    if (amb_mix > 0.001) {
        float3 amb_srgb = max(t_ext_blur.SampleLevel(s_linear, float2(lerp(0.76, 0.44, u), v), 0.0).rgb, 0.0);
        srgb_acc = lerp(srgb_acc, amb_srgb, amb_mix);
    }

    // 4. Clutter-gated glare-comfort roll-off: strictly on chaotic/zebra photographic covers
    //    (0% on solid/sky covers `brat` & `honeybee`, so they stay 100% pure original color!).
    float s_luma = srgb_luma3(srgb_acc);
    float glare_gate = clutter_conf * (1.0 - white_conf) * smoothstep(0.02, 0.38, u);
    float comp_l = soft_compress_luma(s_luma, 0.45, 0.22);
    if (comp_l < s_luma && glare_gate > 0.001) {
        srgb_acc *= lerp(1.0, comp_l / max(s_luma, 1e-4), glare_gate);
    }

    // 5. Deep Gallery Morandi atmosphere (static AND motion white/off-white covers).
    if (white_conf > 0.001) {
        float v_scale = 1.07 - 0.18 * v;
        float dx = u - 0.24;
        float dy = v - 0.30;
        float rad_glow = 1.0 + 0.05 * exp(-(dx * dx * 2.0 + dy * dy * 2.4)) - 0.06 * u;
        float3 m_srgb = clamp(g_ext_morandi.rgb * (v_scale * rad_glow), 0.18, 0.44);
        float ramp = (white_conf > 0.45) ? 1.0 : smoothstep(0.04, 0.36, u);
        srgb_acc = lerp(srgb_acc, m_srgb, saturate(white_conf * ramp));
    }

    return float4(pow(max(srgb_acc, 0.0), 2.2), saturate(1.0 - spike_acc));
}

// Maps portrait screen horizontal UV `u` into aligned poster `(puv.x, cut_y)` for one aspect.
float2 portrait_uv_map_for(float u, float p_aspect) {
    float win_aspect = max(g_dims.x, 1.0) / max(g_dims.y, 1.0);
    float v_stage_h_frac = clamp(win_aspect / max(min(p_aspect, 1.08), 0.72), 0.52, 0.64);
    float v_stage_aspect = max(g_dims.x, 1.0) / max(g_dims.y * v_stage_h_frac, 1.0);
    float x_scale = (p_aspect > v_stage_aspect) ? (v_stage_aspect / max(p_aspect, 0.001)) : 1.0;
    float y_scale = (p_aspect < v_stage_aspect) ? (p_aspect / max(v_stage_aspect, 0.001)) : 1.0;
    float px = clamp(0.5 + (u - 0.5) * x_scale / 1.006, 0.012, 0.988);
    float cut_y = clamp(0.5 + 0.5 * y_scale / 1.006, 0.56, 1.0);
    return float2(px, cut_y);
}

// Perceptual sRGB bottom strip sampler (samples upward from `y_col`).
float3 sample_bottom_strip_srgb(float xa, float ya, float xb, float yb) {
    float3 s0 = sample_cover_srgb_ab(float2(xa, ya),         float2(xb, yb));
    float3 s1 = sample_cover_srgb_ab(float2(xa, ya - 0.018), float2(xb, yb - 0.018));
    float3 s2 = sample_cover_srgb_ab(float2(xa, ya - 0.038), float2(xb, yb - 0.038));
    float3 s3 = sample_cover_srgb_ab(float2(xa, ya - 0.060), float2(xb, yb - 0.060));
    float g0 = length(s0 - s1);
    float g1 = 0.5 * (length(s1 - s0) + length(s1 - s2));
    float g2 = 0.5 * (length(s2 - s1) + length(s2 - s3));
    float g3 = length(s3 - s2);
    float w0 = (0.35 + 0.65 * exp(-3.5 * g0)) * 1.00;
    float w1 = (0.35 + 0.65 * exp(-3.5 * g1)) * 0.85;
    float w2 = (0.35 + 0.65 * exp(-3.5 * g2)) * 0.65;
    float w3 = (0.35 + 0.65 * exp(-3.5 * g3)) * 0.45;
    float ws = max(w0 + w1 + w2 + w3, 1e-4);
    return (s0 * w0 + s1 * w1 + s2 * w2 + s3 * w3) / ws;
}

// Pass 7v (64x64, linear RGBA16F): Pure GPU zero-latency 2D vertical optical extension
// field for Portrait Lyrics Fusion:
// - Uniform / solid chromatic covers (`brat`, `honeybee`): 100% pure original color seamless!
// - Pure-white paper covers (`minor`, `The Secret of Us`): curated W2 Morandi gallery!
// - Disrupted portrait bottoms (`Future Nostalgia`, `To Love Somebody`, `Queen Of Peace`,
//   `Red TV`): 8-tap bottom medoid + gated surrounding backdrop consensus + fast full-width
//   horizontal convergence dissolve arms/dresses/gloves/corners BEFORE the lyrics zone.
float4 ps_ext_field_gpu_v(VsOut i) : SV_Target {
    float u = i.uv.x;
    float v = i.uv.y;
    float motion_mode = saturate(g_ext_gpu.w);
    float inset = lerp(clamp(g_ext_style.z, 0.010, 0.085), 0.015, motion_mode);
    float pa_aspect = max(g_dims.z, 1.0) / max(g_dims.w, 1.0);
    float pb_w = (g_poster_b_dims.x > 0.5) ? g_poster_b_dims.x : g_dims.z;
    float pb_h = (g_poster_b_dims.y > 0.5) ? g_poster_b_dims.y : g_dims.w;
    float pb_aspect = max(pb_w, 1.0) / max(pb_h, 1.0);
    float cut_ya = portrait_uv_map_for(0.5, pa_aspect).y;
    float cut_yb = portrait_uv_map_for(0.5, pb_aspect).y;
    float y_ba = clamp(cut_ya - inset, 0.50, 0.992);
    float y_bb = clamp(cut_yb - inset, 0.50, 0.992);
    float x_l = clamp(inset, 0.008, 0.10);
    float x_r = clamp(1.0 - inset, 0.90, 0.992);

    // 1. Sample 8 strips across the full bottom edge to measure horizontal coherence
    //    and compute a continuous GPU medoid in perceptual sRGB.
    float3 bot_srgb[8];
    float3 bot_srgb_mean = float3(0.0, 0.0, 0.0);
    float bot_min_l = 1.0;
    float bot_max_l = 0.0;
    [unroll]
    for (int b = 0; b < 8; b++) {
        float ub = lerp(0.05, 0.95, (float)b / 7.0);
        float3 s = sample_bottom_strip_srgb(
            portrait_uv_map_for(ub, pa_aspect).x, y_ba,
            portrait_uv_map_for(ub, pb_aspect).x, y_bb
        );
        bot_srgb[b] = s;
        bot_srgb_mean += s;
        float bl = srgb_luma3(s);
        bot_min_l = min(bot_min_l, bl);
        bot_max_l = max(bot_max_l, bl);
    }
    bot_srgb_mean *= 0.125;
    float bot_h_var = 0.0;
    [unroll]
    for (int b2 = 0; b2 < 8; b2++) {
        bot_h_var += length(bot_srgb[b2] - bot_srgb_mean);
    }
    bot_h_var *= 0.125;
    float bot_h_span = bot_max_l - bot_min_l;

    float3 dom_bot_sum = float3(0.0, 0.0, 0.0);
    float dom_bot_w = 0.0;
    [unroll]
    for (int i0 = 0; i0 < 8; i0++) {
        float sim = 0.0;
        [unroll]
        for (int j0 = 0; j0 < 8; j0++) {
            sim += exp(-10.0 * length(bot_srgb[i0] - bot_srgb[j0]));
        }
        float w = sim * sim;
        dom_bot_sum += bot_srgb[i0] * w;
        dom_bot_w += w;
    }
    float3 dom_bot_srgb = dom_bot_sum / max(dom_bot_w, 1e-4);

    // 2. Surrounding backdrop consensus (6 side anchors + 3 top anchors + 2 bottom corners).
    static const float side_y[3] = { 0.18, 0.48, 0.80 };
    float3 dark_sum = float3(0.0, 0.0, 0.0);
    float dark_w_sum = 0.0;
    float dark_frac = 0.0;
    float3 ref_srgb_mean = float3(0.0, 0.0, 0.0);
    float3 ref_srgb[11];
    [unroll]
    for (int k = 0; k < 3; k++) {
        float sya = side_y[k] * cut_ya;
        float syb = side_y[k] * cut_yb;
        float dc = 0.0;
        float3 sl = sample_edge_strip_srgb(x_l, sya, x_l, syb,  1.0, dc);
        float3 sr = sample_edge_strip_srgb(x_r, sya, x_r, syb, -1.0, dc);
        ref_srgb[k * 2]     = sl;
        ref_srgb[k * 2 + 1] = sr;
        ref_srgb_mean += sl + sr;
        float ll = srgb_luma3(sl);
        float lr = srgb_luma3(sr);
        float dwl = exp(-16.0 * ll);
        float dwr = exp(-16.0 * lr);
        dark_sum += sl * dwl + sr * dwr;
        dark_w_sum += dwl + dwr;
        dark_frac += smoothstep(0.165, 0.090, ll) + smoothstep(0.165, 0.090, lr);
    }
    static const float top_x[3] = { 0.18, 0.50, 0.82 };
    float y_t = clamp(inset, 0.008, 0.10);
    [unroll]
    for (int kt = 0; kt < 3; kt++) {
        float3 st = sample_cover_srgb_ab(
            float2(portrait_uv_map_for(top_x[kt], pa_aspect).x, y_t),
            float2(portrait_uv_map_for(top_x[kt], pb_aspect).x, y_t)
        );
        ref_srgb[6 + kt] = st;
        ref_srgb_mean += st;
        float lt = srgb_luma3(st);
        float dwt = exp(-16.0 * lt);
        dark_sum += st * dwt;
        dark_w_sum += dwt;
        dark_frac += smoothstep(0.165, 0.090, lt);
    }
    float3 s_bl = bot_srgb[0];
    float3 s_br = bot_srgb[7];
    ref_srgb[9]  = s_bl;
    ref_srgb[10] = s_br;
    ref_srgb_mean = (ref_srgb_mean + s_bl + s_br) * (1.0 / 11.0);

    float l_bl = srgb_luma3(s_bl);
    float l_br = srgb_luma3(s_br);
    float dw_bl = exp(-16.0 * l_bl);
    float dw_br = exp(-16.0 * l_br);
    dark_sum += s_bl * dw_bl + s_br * dw_br;
    dark_w_sum += dw_bl + dw_br;
    dark_frac = (dark_frac + smoothstep(0.165, 0.090, l_bl) + smoothstep(0.165, 0.090, l_br)) * (1.0 / 11.0);

    float perim_var = 0.0;
    [unroll]
    for (int k2 = 0; k2 < 11; k2++) {
        perim_var += length(ref_srgb[k2] - ref_srgb_mean);
    }
    perim_var *= (1.0 / 11.0);

    float3 dark_srgb = dark_sum / max(dark_w_sum, 1e-4);
    float dark_l = srgb_luma3(dark_srgb);
    float vd_max = max(dark_srgb.r, max(dark_srgb.g, dark_srgb.b));
    float vd_min = min(dark_srgb.r, min(dark_srgb.g, dark_srgb.b));
    float vd_ch = vd_max - vd_min;
    float vd_sat = vd_ch / max(vd_max, 0.06);
    float vd_achrom = (1.0 - smoothstep(0.035, 0.080, vd_ch))
        * (1.0 - smoothstep(0.30, 0.58, vd_sat));

    float bot_disrupted = smoothstep(0.12, 0.26, bot_h_var) * smoothstep(0.24, 0.46, bot_h_span);
    float dark_bot_anchor = smoothstep(0.16, 0.055, bot_min_l);
    float dark_void_conf = smoothstep(0.26, 0.44, dark_frac)
        * smoothstep(0.145, 0.085, dark_l)
        * vd_achrom
        * max(bot_disrupted * dark_bot_anchor, smoothstep(0.55, 0.78, dark_frac) * dark_bot_anchor);

    float corners_match = 1.0 - smoothstep(0.05, 0.17, length(s_bl - s_br));
    float3 corner_srgb = 0.5 * (s_bl + s_br);
    float corner_vs_dom = smoothstep(0.10, 0.24, length(dom_bot_srgb - corner_srgb));
    float corner_bg_w = corners_match * max(bot_disrupted, corner_vs_dom);

    float3 unified_target_srgb = lerp(dom_bot_srgb, corner_srgb, corner_bg_w);
    unified_target_srgb = lerp(unified_target_srgb, dark_srgb, dark_void_conf);

    // 3. Progressive 5-tap horizontal spread + fast foreground dissolution + full-width
    //    convergence finishing by `v = 0.28` (~y = 67%, above the lyrics reading zone).
    float spread = 0.36 * smoothstep(0.0, 0.55, v);
    float u_taps[5] = {
        saturate(u - spread),
        saturate(u - spread * 0.5),
        u,
        saturate(u + spread * 0.5),
        saturate(u + spread)
    };
    float u_wts[5] = { 0.12, 0.22, 0.32, 0.22, 0.12 };

    float3 srgb_acc = float3(0.0, 0.0, 0.0);
    float spike_acc = 0.0;
    float torso_depth = lerp(0.32, 1.0, smoothstep(0.0, 0.22, v));

    [unroll]
    for (int t = 0; t < 5; t++) {
        float ut = u_taps[t];
        float3 ebs = sample_bottom_strip_srgb(
            portrait_uv_map_for(ut, pa_aspect).x, y_ba,
            portrait_uv_map_for(ut, pb_aspect).x, y_bb
        );
        float d_corner = length(ebs - corner_srgb);

        float luma_ex = srgb_luma3(ebs) - dark_l;
        float col_ex = length(ebs - dark_srgb);
        float fg_spike = dark_void_conf
            * smoothstep(0.05, 0.22, max(luma_ex, col_ex * 0.60));
        float3 e_clean = lerp(ebs, dark_srgb, fg_spike);

        float center_env = smoothstep(0.04, 0.38, sin(ut * 3.14159265));
        float torso_dev = smoothstep(0.10, 0.25, d_corner);
        float torso_relax = corners_match * center_env * torso_dev * torso_depth;
        e_clean = lerp(e_clean, corner_srgb, torso_relax);

        srgb_acc += e_clean * u_wts[t];
        spike_acc += max(fg_spike, torso_relax) * u_wts[t];
    }

    float converge_need = smoothstep(0.025, 0.10, max(bot_h_var, bot_h_span * 0.45));
    float converge_t = smoothstep(0.02, 0.28, v) * converge_need;
    srgb_acc = lerp(srgb_acc, unified_target_srgb, converge_t);

    // 4. Perceptual ambient harmony (0% on solid covers, dark voids, corner surrounds, or Morandi).
    float non_uniform = smoothstep(0.03, 0.14, max(perim_var, bot_h_var * 0.85));
    float white_conf = saturate(g_ext_morandi.w);
    float amb_mix = smoothstep(0.10, 0.88, v)
        * (0.14 * non_uniform + 0.14 * motion_mode * smoothstep(0.015, 0.08, max(perim_var, bot_h_var)))
        * (1.0 - dark_void_conf)
        * (1.0 - corner_bg_w)
        * (1.0 - white_conf);
    if (amb_mix > 0.001) {
        float3 amb_srgb = max(t_ext_blur.SampleLevel(s_linear, float2(u, lerp(0.76, 0.44, v)), 0.0).rgb, 0.0);
        srgb_acc = lerp(srgb_acc, amb_srgb, amb_mix);
    }

    // 5. Clutter-gated glare comfort on chaotic bright bottoms (0% on solid covers!).
    float p_luma = srgb_luma3(srgb_acc);
    float p_glare_gate = bot_disrupted * (1.0 - dark_void_conf) * (1.0 - white_conf) * smoothstep(0.04, 0.45, v);
    float p_comp = soft_compress_luma(p_luma, 0.45, 0.22);
    if (p_comp < p_luma && p_glare_gate > 0.001) {
        srgb_acc *= lerp(1.0, p_comp / max(p_luma, 1e-4), p_glare_gate);
    }

    // 6. Deep Gallery Morandi atmosphere for portrait white/off-white covers (static AND motion).
    if (white_conf > 0.001) {
        float v_scale = 1.06 - 0.16 * v;
        float3 m_srgb = clamp(g_ext_morandi.rgb * v_scale, 0.18, 0.44);
        float ramp = (white_conf > 0.45) ? 1.0 : smoothstep(0.02, 0.30, v);
        srgb_acc = lerp(srgb_acc, m_srgb, saturate(white_conf * ramp));
    }

    return float4(pow(max(srgb_acc, 0.0), 2.2), saturate(1.0 - spike_acc));
}

// Pass 10 (64x64, linear RGBA16F): Adaptive 60/144/240fps GPU micro-temporal smoother.
// - Positive `g_ext_gpu.z`: steady live motion smoothing + instant snap (0.88) on beat cuts.
// - Negative `g_ext_gpu.z`: Static <-> Motion transition damping with snap suppressed (zero twitch!).
float4 ps_ext_temporal(VsOut i) : SV_Target {
    float4 curr = max(t_poster.SampleLevel(s_linear, i.uv, 0.0), 0.0);
    float raw_a = g_ext_gpu.z;
    float base_a = saturate(abs(raw_a));
    if (base_a >= 0.999) {
        return curr;
    }
    float4 prev = max(t_bg.SampleLevel(s_linear, i.uv, 0.0), 0.0);
    float allow_snap = step(0.0, raw_a);
    float delta = length(lin_to_srgb3(curr.rgb) - lin_to_srgb3(prev.rgb));
    // Keep small edge flutter smoothly damped while snapping rapidly on true
    // strobe / beat-cut flashes (e.g. Blinding Lights).
    float snap = smoothstep(0.22, 0.44, delta) * allow_snap;
    float alpha = saturate(lerp(base_a, 0.88, snap));
    return lerp(prev, curr, alpha);
}

// Pass 11 (64x64, linear RGBA16F): Real-time 2D symmetric left-edge optical field
// for Centered mode wings (mirrors `ps_ext_field_gpu` so left & right wings are
// 100% algorithmically symmetric with zero horizontal barcode streaks).
float4 ps_ext_left_edge(VsOut i) : SV_Target {
    float u = i.uv.x;
    float v = i.uv.y;
    float motion_mode = saturate(g_ext_gpu.w);
    float inset = lerp(clamp(g_ext_style.z, 0.010, 0.085), 0.015, motion_mode);
    float x_l = clamp(inset, 0.008, 0.10);
    float pa_aspect = max(g_dims.z, 1.0) / max(g_dims.w, 1.0);
    float pb_w = (g_poster_b_dims.x > 0.5) ? g_poster_b_dims.x : g_dims.z;
    float pb_h = (g_poster_b_dims.y > 0.5) ? g_poster_b_dims.y : g_dims.w;
    float pb_aspect = max(pb_w, 1.0) / max(pb_h, 1.0);

    // 1. 8-tap vertical consensus along the left edge (suppresses corner logos like
    //    record-label marks and measures edge variance / dark voids).
    static const float ref_y[8] = { 0.06, 0.18, 0.30, 0.42, 0.54, 0.67, 0.80, 0.94 };
    float3 ref_srgb[8];
    float3 ref_mean = float3(0.0, 0.0, 0.0);
    float chaos_sum = 0.0;
    [unroll]
    for (int k = 0; k < 8; k++) {
        float yc = ref_y[k];
        float ch_tmp = 0.0;
        float3 lc = sample_edge_strip_srgb(
            x_l, landscape_poster_y_for(yc, pa_aspect),
            x_l, landscape_poster_y_for(yc, pb_aspect),
            1.0, ch_tmp
        );
        ref_srgb[k] = lc;
        ref_mean += lc;
        chaos_sum += ch_tmp;
    }
    ref_mean *= 0.125;
    float edge_v_var = 0.0;
    [unroll]
    for (int k2 = 0; k2 < 8; k2++) {
        edge_v_var += length(ref_srgb[k2] - ref_mean);
    }
    edge_v_var *= 0.125;
    float clutter_conf = saturate(smoothstep(0.04, 0.18, edge_v_var + chaos_sum * 0.125));

    // 2. 7-tap vertical Gaussian spread widening smoothly with horizontal distance `u`,
    //    filtering out localized dark/bright edge marks (e.g. corner logos) into clean tone.
    static const float v_offs[7] = { -1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5 };
    static const float v_wts[7]  = { 0.055, 0.120, 0.200, 0.250, 0.200, 0.120, 0.055 };
    float spread = lerp(0.045, 0.26, smoothstep(0.0, 0.85, u)) * lerp(0.85, 1.35, clutter_conf);
    float3 srgb_acc = float3(0.0, 0.0, 0.0);
    [unroll]
    for (int t = 0; t < 7; t++) {
        float vt = saturate(v + v_offs[t] * spread);
        float ch_l = 0.0;
        float3 ls = sample_edge_strip_srgb(
            x_l, landscape_poster_y_for(vt, pa_aspect),
            x_l, landscape_poster_y_for(vt, pb_aspect),
            1.0, ch_l
        );
        // Gently pull isolated dark/bright corner marks (bottom/top 15%) toward consensus.
        float corner_band = max(1.0 - smoothstep(0.05, 0.16, vt), smoothstep(0.84, 0.95, vt));
        float dev = length(ls - ref_mean);
        float mark_reject = corner_band * smoothstep(0.08, 0.22, dev) * smoothstep(0.02, 0.35, u);
        srgb_acc += lerp(ls, ref_mean, mark_reject * 0.85) * v_wts[t];
    }

    // 3. Smooth ambient decay with horizontal distance `u` (mirrors right wing's `t_ext_blur` ambient).
    float white_conf = saturate(g_ext_morandi.w);
    float non_uniform = smoothstep(0.02, 0.12, edge_v_var);
    float amb_mix = smoothstep(0.06, 0.86, u)
        * lerp(0.24, 0.56, clutter_conf) * max(non_uniform, 0.35)
        * (1.0 - white_conf);
    if (amb_mix > 0.001) {
        float3 amb_srgb = max(t_ext_blur.SampleLevel(s_linear, float2(lerp(0.24, 0.56, u), v), 0.0).rgb, 0.0);
        srgb_acc = lerp(srgb_acc, amb_srgb, amb_mix);
    }

    if (white_conf > 0.001) {
        float v_scale = 1.07 - 0.18 * v;
        float dx = u - 0.24;
        float dy = v - 0.30;
        float rad_glow = 1.0 + 0.05 * exp(-(dx * dx * 2.0 + dy * dy * 2.4)) - 0.06 * u;
        float3 m_srgb = clamp(g_ext_morandi.rgb * (v_scale * rad_glow), 0.18, 0.44);
        float ramp = (white_conf > 0.45) ? 1.0 : smoothstep(0.04, 0.36, u);
        srgb_acc = lerp(srgb_acc, m_srgb, saturate(white_conf * ramp));
    }
    return float4(pow(max(srgb_acc, 0.0), 2.2), 1.0);
}

// Exact 1-LSB Triangular PDF via single-sample IGN inverse CDF (strictly for
// final 8-bit SDR dithering; never scaled up for visible film grain).
float tpdf_ign(float2 px) {
    float ign = frac(52.9829189 * frac(dot(px, float2(0.06711056, 0.00583715))));
    float o = ign * 2.0 - 1.0;
    return sign(o) * (1.0 - sqrt(max(1.0 - abs(o), 0.0)));
}

// True aperiodic 2D hash with flat spatial spectrum (zero periodic diagonal weave).
float hash21_aperiodic(float2 p) {
    float3 p3 = frac(float3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return frac((p3.x + p3.y) * p3.z);
}

// Organic silver-halide emulsion grain: cubic-interpolated soft micro-grain + fine
// aperiodic TPDF noise (zero crosshatch/dishcloth moire, zero 2x2 blocky tiles).
float organic_film_grain(float2 px) {
    float2 g = px * 0.62;
    float2 fl = floor(g);
    float2 fr = frac(g);
    fr = fr * fr * (3.0 - 2.0 * fr);
    float n00 = hash21_aperiodic(fl);
    float n10 = hash21_aperiodic(fl + float2(1.0, 0.0));
    float n01 = hash21_aperiodic(fl + float2(0.0, 1.0));
    float n11 = hash21_aperiodic(fl + float2(1.0, 1.0));
    float soft = lerp(lerp(n00, n10, fr.x), lerp(n01, n11, fr.x), fr.y) * 2.0 - 1.0;
    float fine = hash21_aperiodic(px + float2(19.7, 53.3))
               - hash21_aperiodic(px + float2(73.1, 11.9));
    return soft * 0.55 + fine * 0.45;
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
    float poster_t = smoothstep(0.14, 1.0, toggle_t);
    float poster_vis_t = poster_t * enter_t;

    float3 bg_velvet = pow(max(t_bg.Sample(s_linear, i.uv).rgb, 0.0), 2.2);

    float wobble_c   = clamp(g_motion.z, -0.35, 1.35);
    float flash_c    = saturate(g_motion.y);
    float poster_wob = max(g_motion.w, 0.0);
    float motion_b   = saturate(g_blend.z);
    float idle_ken   = (1.0 - motion_b) * (0.005 + 0.005 * sin(g_motion.x * 0.24));
    float beat_zoom  = (wobble_c * 0.014 + flash_c * 0.004) * poster_wob;
    float enter_zoom = 1.0 + (1.0 - poster_t) * 0.055;
    float zoom = max((1.004 + beat_zoom + idle_ken) * enter_zoom, 0.996);

    bool is_vertical = (g_layout.x < 0.0);
    float2 anchor = float2(0.50, 0.50);
    float2 puv_a;
    float2 puv_b;
    float stage_h = max(g_dims.y, 1.0);
    float v_t_seam = 0.0;
    float v_seam_start = 0.55;
    float v_dof_mix = 0.36;
    float w2_conf = saturate(g_ext_morandi.w);

    // Landscape seamless Extended v4 geometry state.
    float ext_t_seam_r = 0.0;
    float ext_t_seam_l = 0.0;
    float ext_seam_start_r = 0.5;
    float ext_seam_start_l = 0.5;
    float ext_dof_mix = 0.0;
    float ext_poster_cx = 0.28;

    if (is_vertical) {
        // Portrait Vertical Optical Extension:
        // 0%~48% crisp cover -> 48%~58.5% progressive lens DoF + cinema dissolve ->
        // 58.5%~100% pure GPU zero-latency downward optical extension field.
        float v_stage_h_frac = clamp(win_aspect / max(min(poster_aspect, 1.08), 0.72), 0.52, 0.64);
        stage_h = max(g_dims.y * v_stage_h_frac, 1.0);
        float v_stage_aspect = max(g_dims.x, 1.0) / stage_h;
        float2 suv = float2(i.uv.x, i.uv.y / v_stage_h_frac);
        float2 rel_a = suv - anchor;
        float y_scale_a = 1.0;
        if (poster_a_aspect > v_stage_aspect) {
            rel_a.x *= v_stage_aspect / poster_a_aspect;
        } else {
            y_scale_a = poster_a_aspect / v_stage_aspect;
            rel_a.y *= y_scale_a;
        }
        float2 rel_b = suv - anchor;
        float y_scale_b = 1.0;
        if (poster_b_aspect > v_stage_aspect) {
            rel_b.x *= v_stage_aspect / poster_b_aspect;
        } else {
            y_scale_b = poster_b_aspect / v_stage_aspect;
            rel_b.y *= y_scale_b;
        }
        float y_scale = lerp(y_scale_a, y_scale_b, poster_b_alpha);
        puv_a = anchor + rel_a / zoom;
        puv_b = anchor + rel_b / zoom;

        float half_suv_y = 0.50 * zoom / max(y_scale, 0.001);
        float y_tex_max = (0.50 + half_suv_y) * v_stage_h_frac;
        float y_end_v = min(v_stage_h_frac, y_tex_max);
        float feather_v = clamp(g_ext_gpu.y, 0.085, 0.195);
        float y_start_v = max(y_end_v - feather_v, 0.34);
        float t_raw_v = saturate((i.uv.y - y_start_v) / max(y_end_v - y_start_v, 0.016));
        float t_cos_v = 0.5 - 0.5 * cos(t_raw_v * 3.14159265);
        float t_qui_v = t_raw_v * t_raw_v * t_raw_v * (t_raw_v * (t_raw_v * 6.0 - 15.0) + 10.0);
        float motion_mode = saturate(g_ext_gpu.w);
        v_t_seam = lerp(t_cos_v, t_qui_v, w2_conf);
        v_seam_start = max(y_end_v - 0.035, 0.34);
        float4 seam_v = t_seam_lut.SampleLevel(s_linear, float2(0.5, 0.5), 0);
        v_dof_mix = lerp(saturate(seam_v.w), 0.44, motion_mode) * (1.0 - w2_conf * 0.90);

        center_t = 0.0;
    } else {
        float side_stage_frac = clamp(min(poster_aspect, 1.18) / max(win_aspect, 0.5) * 0.98, 0.49, 0.565);
        float center_stage_frac = clamp(poster_aspect / max(win_aspect, 0.5), 0.34, 1.0);
        float stage_frac = lerp(side_stage_frac, center_stage_frac, center_t);
        float stage_w = max(g_dims.x * stage_frac, 1.0);
        float stage_aspect = stage_w / stage_h;
        float poster_cx = lerp(stage_frac * 0.5, 0.5, center_t);

        float2 suv = float2((i.uv.x - poster_cx) / stage_frac + 0.5, i.uv.y);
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
        puv_a = anchor + rel_a / zoom;
        puv_b = anchor + rel_b / zoom;

        float half_suv = 0.50 * zoom / max(x_scale, 0.001);
        float x_tex_max = poster_cx + half_suv * stage_frac;
        float x_tex_min = poster_cx - half_suv * stage_frac;
        ext_poster_cx = poster_cx;

        float lyrics_x = (g_layout.x > 0.1) ? g_layout.x : 0.520;
        float side_gap = max(0.5 - center_stage_frac * 0.5, 0.0);
        float center_edge_w = smoothstep(0.012, 0.060, side_gap);
        float x_end_center_r = min(poster_cx + stage_frac * 0.5, x_tex_max);
        float right_oob = smoothstep(x_tex_max - 0.008, x_tex_max, i.uv.x) * center_edge_w;
        float x_end_l = max(poster_cx - stage_frac * 0.5, x_tex_min);
        float left_oob = (1.0 - smoothstep(x_tex_min, x_tex_min + 0.008, i.uv.x)) * center_edge_w;

        // Unified Row-Invariant Cinema Seam Geometry (always Extended):
        float motion_mode = saturate(g_ext_gpu.w);
        float4 seam = t_seam_lut.SampleLevel(s_linear, float2(i.uv.y, 0.5), 0);
        float x_end_ext_full = min(x_tex_max, lyrics_x + 0.032);
        float x_end_ext = lerp(max(x_end_ext_full * 0.62, 0.24), x_end_ext_full, poster_t);
        float static_fw = clamp(seam.y, 0.028, 0.215);
        float motion_fw = clamp(g_ext_gpu.y, 0.075, 0.215);
        float feather_ext = lerp(static_fw, motion_fw, motion_mode);
        float x_start_ext = max(x_end_ext - feather_ext, 0.16);
        float t_raw_ext = saturate((i.uv.x - x_start_ext) / max(x_end_ext - x_start_ext, 0.014));
        float t_cos_ext = 0.5 - 0.5 * cos(t_raw_ext * 3.14159265);
        float t_qui_ext = t_raw_ext * t_raw_ext * t_raw_ext * (t_raw_ext * (t_raw_ext * 6.0 - 15.0) + 10.0);
        float t_seam_side = lerp(t_cos_ext, t_qui_ext, w2_conf);

        float ext_c_fw = clamp(feather_ext, 0.045, 0.14);
        float x_start_ext_cr = max(x_end_center_r - ext_c_fw, poster_cx);
        float t_raw_cr = saturate((i.uv.x - x_start_ext_cr) / max(x_end_center_r - x_start_ext_cr, 0.01));
        float t_seam_cr = max((0.5 - 0.5 * cos(t_raw_cr * 3.14159265)) * center_edge_w, right_oob);

        float ext_l_fw = ext_c_fw;
        float x_start_ext_cl = min(x_end_l + ext_l_fw, poster_cx);
        float t_raw_cl = saturate((x_start_ext_cl - i.uv.x) / max(x_start_ext_cl - x_end_l, 0.01));
        float t_seam_cl = max(
            (0.5 - 0.5 * cos(t_raw_cl * 3.14159265)) * center_edge_w * smoothstep(0.0, 0.18, center_t),
            left_oob * step(0.001, center_t)
        );

        ext_t_seam_r = lerp(t_seam_side, t_seam_cr, center_t);
        ext_t_seam_l = t_seam_cl;
        float x_field_side = min(x_tex_max, lyrics_x + 0.015) - 0.035;
        float x_field_center = x_end_center_r - 0.035;
        ext_seam_start_r = lerp(x_field_side, x_field_center, center_t);
        ext_seam_start_l = x_end_l + 0.035;
        ext_dof_mix = lerp(saturate(seam.w), 0.44, motion_mode) * (1.0 - center_t * 0.5) * (1.0 - w2_conf * 0.90);
    }

    // 5. Perceptual sRGB blend (with per-poster aspect sampling for seamless
    //    static<->motion and track crossfades), upscale-gated CAS-lite sharpening
    //    for low-res artwork fallback, and 1/255 IGN dithering.
    float2 clamped_puv_a = saturate(puv_a);
    float3 poster_raw = max(t_poster.SampleLevel(s_linear, clamped_puv_a, 0.0).rgb, 0.0);
    float upscale = stage_h / max(g_dims.w, 1.0);
    float sharp_amt = smoothstep(1.15, 2.40, upscale) * 0.42 * lerp(1.0, 0.45, motion_b);
    float sharp_vis = is_vertical
        ? ((1.0 - v_t_seam) * poster_vis_t)
        : ((1.0 - max(ext_t_seam_r, ext_t_seam_l)) * poster_vis_t);
    if (sharp_amt > 0.005 && sharp_vis > 0.005) {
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
    float3 srgb;
    if (is_vertical) {
        float field_v = saturate((i.uv.y - v_seam_start) / max(1.0 - v_seam_start, 0.12));
        float3 ext_wing_lin = max(sample_bicubic_bspline(t_ext_blur, float2(i.uv.x, field_v)), 0.0);

        float drift_allow = saturate(g_ext_style.y) * (1.0 - motion_b);
        if (drift_allow > 0.01 && v_t_seam > 0.001) {
            float t_sec = g_motion.x;
            float wave = sin(field_v * 2.6 - t_sec * 0.22 + i.uv.x * 1.8)
                       * cos(i.uv.x * 2.4 + t_sec * 0.16);
            float drift_env = smoothstep(0.05, 0.55, field_v);
            float beat_mod = (wobble_c * 0.025 + flash_c * 0.015) * drift_allow * drift_env;
            ext_wing_lin *= max(1.0 + wave * 0.035 * drift_allow * drift_env + beat_mod, 0.85);
        }

        float3 ext_wing_srgb = pow(max(ext_wing_lin, 0.0), 1.0 / 2.2);
        float ext_luma_s = dot(ext_wing_srgb, float3(0.2126, 0.7152, 0.0722));
        float dark_field_gate = 1.0 - smoothstep(0.04, 0.15, ext_luma_s);
        float3 poster_soft_srgb = poster_srgb;
        float dof_bell = sin(v_t_seam * 3.14159265)
            * smoothstep(1.0, 0.28, v_t_seam)
            * v_dof_mix;
        if (dof_bell > 0.005) {
            float3 mid_srgb = sample_bicubic_bspline(t_ext_mid, i.uv);
            float3 dark_safe = min(mid_srgb, max(poster_srgb, ext_wing_srgb) + 0.025);
            mid_srgb = lerp(mid_srgb, dark_safe, dark_field_gate);
            poster_soft_srgb = lerp(poster_srgb, mid_srgb, dof_bell * 0.60);
        }

        float t_blend = v_t_seam;
        float3 v_srgb = lerp(poster_soft_srgb, ext_wing_srgb, t_blend);

        // Subtle gallery top-edge framing on white-paper portrait covers.
        if (w2_conf > 0.01) {
            float top_vig = pow(1.0 - smoothstep(0.0, 0.14, i.uv.y), 1.7) * 0.22 * w2_conf * (1.0 - t_blend);
            float3 vig_col = clamp(g_ext_morandi.rgb * 1.04, 0.18, 0.43);
            v_srgb = lerp(v_srgb, vig_col, saturate(top_vig));
        }

        float grain_str = saturate(g_ext_style.x) * (1.0 - motion_b);
        if (grain_str > 0.01 && v_t_seam > 0.001) {
            float out_l = dot(v_srgb, float3(0.2126, 0.7152, 0.0722));
            float midtone_w = smoothstep(0.03, 0.22, out_l) * (1.0 - smoothstep(0.76, 0.95, out_l));
            float grain = organic_film_grain(i.pos.xy) * (grain_str * 4.2 / 255.0) * midtone_w * v_t_seam;
            v_srgb = saturate(v_srgb + grain);
        }
        srgb = lerp(bg_srgb, v_srgb, poster_vis_t);
    } else {
        float is_left_wing = step(i.uv.x, ext_poster_cx) * step(0.01, center_t);
        float t_total_seam = saturate(max(ext_t_seam_r, ext_t_seam_l));
        float field_u = saturate((i.uv.x - ext_seam_start_r) / max(1.0 - ext_seam_start_r, 0.08));
        float field_u_l = saturate((ext_seam_start_l - i.uv.x) / max(ext_seam_start_l, 0.08));
        float wing_u = (is_left_wing > 0.5) ? field_u_l : field_u;
        float3 ext_wing_lin;
        if (is_left_wing > 0.5) {
            ext_wing_lin = max(sample_bicubic_bspline(t_left_edge, float2(field_u_l, i.uv.y)), 0.0);
        } else {
            ext_wing_lin = max(sample_bicubic_bspline(t_ext_blur, float2(field_u, i.uv.y)), 0.0);
        }

        float drift_allow = saturate(g_ext_style.y) * (1.0 - motion_b);
        if (drift_allow > 0.01 && t_total_seam > 0.001) {
            float t_sec = g_motion.x;
            float wave = sin(wing_u * 2.6 - t_sec * 0.22 + i.uv.y * 1.8)
                       * cos(i.uv.y * 2.4 + t_sec * 0.16);
            float drift_env = smoothstep(0.05, 0.55, wing_u);
            float beat_mod = (wobble_c * 0.025 + flash_c * 0.015) * drift_allow * drift_env;
            ext_wing_lin *= max(1.0 + wave * 0.035 * drift_allow * drift_env + beat_mod, 0.85);
        }

        float3 ext_wing_srgb = pow(max(ext_wing_lin, 0.0), 1.0 / 2.2);
        float ext_luma_s = dot(ext_wing_srgb, float3(0.2126, 0.7152, 0.0722));
        float dark_field_gate = 1.0 - smoothstep(0.04, 0.15, ext_luma_s);
        float3 poster_soft_srgb = poster_srgb;
        float dof_bell = sin(t_total_seam * 3.14159265)
            * smoothstep(1.0, 0.28, t_total_seam)
            * ext_dof_mix;
        if (dof_bell > 0.005) {
            float3 mid_srgb = sample_bicubic_bspline(t_ext_mid, i.uv);
            float3 dark_safe = min(mid_srgb, max(poster_srgb, ext_wing_srgb) + 0.025);
            mid_srgb = lerp(mid_srgb, dark_safe, dark_field_gate);
            poster_soft_srgb = lerp(poster_srgb, mid_srgb, dof_bell * 0.60);
        }

        float t_blend = t_total_seam;
        float3 ext_out_srgb = lerp(poster_soft_srgb, ext_wing_srgb, t_blend);

        // Reference-grade subtle dark gallery edge vignette on white-paper covers:
        // gently frames the top & bottom borders (supporting bottom-left white caption
        // legibility) while keeping the centered cover artwork 100% crisp and untouched.
        if (w2_conf > 0.01) {
            float top_edge = pow(1.0 - smoothstep(0.0, 0.15, i.uv.y), 1.7) * 0.22;
            float bot_edge = pow(smoothstep(0.70, 1.0, i.uv.y), 1.8) * 0.44;
            float edge_v = max(top_edge, bot_edge) * w2_conf * (1.0 - t_blend) * (1.0 - center_t * 0.65);
            float3 vig_col = clamp(g_ext_morandi.rgb * (1.04 - 0.18 * i.uv.y), 0.18, 0.43);
            ext_out_srgb = lerp(ext_out_srgb, vig_col, saturate(edge_v));
        }

        float grain_str = saturate(g_ext_style.x) * (1.0 - motion_b);
        if (grain_str > 0.01 && t_total_seam > 0.001) {
            float out_l = dot(ext_out_srgb, float3(0.2126, 0.7152, 0.0722));
            float midtone_w = smoothstep(0.03, 0.22, out_l) * (1.0 - smoothstep(0.76, 0.95, out_l));
            float grain = organic_film_grain(i.pos.xy) * (grain_str * 4.2 / 255.0) * midtone_w * t_total_seam;
            ext_out_srgb = saturate(ext_out_srgb + grain);
        }
        srgb = lerp(bg_srgb, ext_out_srgb, poster_vis_t);
    }

    // Exact 1-LSB TPDF IGN dither on 8-bit SDR targets (native 1:1 pixels).
    // Skipped on RGBA16F HDR targets where GPUI's HDR blit applies final 10-bit TPDF.
    float hdr_16f = g_poster_b_dims.w;
    if (hdr_16f < 0.5) {
        srgb = saturate(srgb + tpdf_ign(i.pos.xy) * (1.0 / 255.0));
    }
    return float4(srgb, 1.0);
}
