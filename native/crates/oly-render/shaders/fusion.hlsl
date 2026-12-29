// Full-bleed poster -> live immersion background Fusion compositor.
//
// Expected bindings:
//   t0 : primary poster (static cover or live motion cover frame, RGBA8 / BGRA8)
//   t1 : live BackgroundRenderer present SRV
//   t2 : optional secondary poster for track crossfade / static->motion fade-in
//   t3 : landscape 64x64 linear stratified extension field (or portrait deep frosted canvas)
//   t4 : medium-scale optical bokeh pass (192x108 landscape / 96x160 portrait)
//   t5 : 64x1 per-row seam LUT (clutter, feather_w, seam_end_bias, dof_mix)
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
    float4 g_ext_gpu;       // (cut_x, uniform_seam_fw, temporal_alpha, motion_gpu_mode)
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

// Clamps landscape poster UV cleanly inside the detected frame-safe border
// without folding back into the cover interior (used solely for the 192x108
// medium optical bokeh bridge on cluttered foreground seams).
float2 clamp_landscape_uv(float2 puv, float inset) {
    float e = clamp(inset, 0.005, 0.085);
    return float2(clamp(puv.x, e, 1.0 - e), clamp(puv.y, e, 1.0 - e));
}

// Vertical atmospheric bottom-edge extension for portrait Lyrics Fusion mode:
// extends from the cover's lower interior band (`y in [0.72, 0.94]`, skipping
// outer Polaroid/frame borders via a 6% inset) and converges horizontally toward
// center so left/right subject splits dissolve into a unified color horizon.
float2 extend_edge_uv_v(float2 puv) {
    float x = puv.x;
    float y = puv.y;
    float over = 0.0;
    if (y > 1.0) {
        over = y - 1.0;
        y = 1.0 - 0.24 * (1.0 - exp(-over * 1.50));
    } else if (y < 0.0) {
        over = -y;
        y = 0.24 * (1.0 - exp(-over * 1.50));
    }
    if (over > 0.0) {
        x = lerp(x, 0.5, 0.58 * (1.0 - exp(-over * 1.60)));
    }
    return float2(lerp(0.06, 0.94, saturate(x)), lerp(0.04, 0.94, saturate(y)));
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
        puv_a = extend_edge_uv_v(anchor + rel_a / zoom);
        puv_b = extend_edge_uv_v(anchor + rel_b / zoom);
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
        puv_a = clamp_landscape_uv(anchor + rel_a / zoom, inset);
        puv_b = clamp_landscape_uv(anchor + rel_b / zoom, inset);
    }

    float3 col = sample_ext_prefilter(t_poster, puv_a);
    if (poster_b_alpha > 0.001) {
        float3 col_b = sample_ext_prefilter(t_poster_b, puv_b);
        col = lerp(col, col_b, poster_b_alpha);
    }
    return float4(col, 1.0);
}

// Portrait frosted-glass underlying canvas (36x60): reflects the cover interior
// across the lower half starting continuously from the cover's lower band
// (`y = 0.85` at the seam -> `y = 0.22` toward the bottom) while cropping outer
// Polaroid/frame borders (`[0.08, 0.92]`) and avoiding harsh top-edge sky glare.
float4 ps_v_glass_prep(VsOut i) : SV_Target {
    float poster_b_alpha = saturate(g_layout.z);
    float seam = 0.48;
    float gy = (i.uv.y >= seam)
        ? lerp(0.85, 0.22, saturate((i.uv.y - seam) / max(1.0 - seam, 0.01)))
        : lerp(0.22, 0.85, saturate(i.uv.y / max(seam, 0.01)));
    // Slight inward crop removes outer Polaroid borders while keeping natural
    // left-to-right color alignment with the cover above.
    float gx = lerp(0.08, 0.92, saturate(0.5 + (i.uv.x - 0.5) * 0.86));
    float2 uv = float2(gx, gy);
    float3 col = sample_ext_prefilter(t_poster, uv);
    if (poster_b_alpha > 0.001) {
        float3 col_b = sample_ext_prefilter(t_poster_b, uv);
        col = lerp(col, col_b, poster_b_alpha);
    }
    return float4(col, 1.0);
}

// Multi-scale separable 13-tap Gaussian used across the 192x108 -> 48x27 -> 16x9
// -> 48x27 -> 192x108 pyramid. Queries source dimensions dynamically so each
// pyramid level blurs at its own texel pitch.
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

// Samples primary/secondary cover crossfade in linear RGB (shared by real-time
// GPU optical extension passes).
float3 sample_cover_lin(float2 puv) {
    float2 uv = saturate(puv);
    float3 c = pow(max(t_poster.SampleLevel(s_linear, uv, 0.0).rgb, 0.0), 2.2);
    float pb = saturate(g_layout.z);
    if (pb > 0.001) {
        float3 cb = pow(max(t_poster_b.SampleLevel(s_linear, uv, 0.0).rgb, 0.0), 2.2);
        c = lerp(c, cb, pb);
    }
    return c;
}

float3 lin_to_srgb3(float3 c) {
    return pow(max(c, 0.0), 1.0 / 2.2);
}

float srgb_luma3(float3 s) {
    return dot(s, float3(0.2126, 0.7152, 0.0722));
}

// Maps screen vertical UV `v` into aligned poster `puv.y` (steady, no beat-zoom jitter).
float screen_v_to_poster_y(float v) {
    float win_aspect = max(g_dims.x, 1.0) / max(g_dims.y, 1.0);
    float poster_a_aspect = max(g_dims.z, 1.0) / max(g_dims.w, 1.0);
    float pb = saturate(g_layout.z);
    float pb_w = (g_poster_b_dims.x > 0.5) ? g_poster_b_dims.x : g_dims.z;
    float pb_h = (g_poster_b_dims.y > 0.5) ? g_poster_b_dims.y : g_dims.w;
    float poster_aspect = lerp(poster_a_aspect, max(pb_w, 1.0) / max(pb_h, 1.0), pb);
    float center_t = saturate(g_layout.y);
    float side_stage_frac = clamp(min(poster_aspect, 1.18) / max(win_aspect, 0.5) * 0.98, 0.49, 0.565);
    float center_stage_frac = clamp(poster_aspect / max(win_aspect, 0.5), 0.34, 1.0);
    float stage_frac = lerp(side_stage_frac, center_stage_frac, center_t);
    float stage_aspect = max(g_dims.x * stage_frac, 1.0) / max(g_dims.y, 1.0);
    float y_scale = (poster_aspect < stage_aspect) ? (poster_aspect / max(stage_aspect, 0.001)) : 1.0;
    return clamp(0.5 + (v - 0.5) * y_scale / 1.006, 0.012, 0.988);
}

// Gradient-damped edge strip sampler in linear RGB (`dir_in = -1` for right edge, `+1` for left).
float3 sample_edge_strip_lin(float x_col, float y_puv, float dir_in) {
    float3 c0 = sample_cover_lin(float2(x_col, y_puv));
    float3 c1 = sample_cover_lin(float2(x_col + dir_in * 0.018, y_puv));
    float3 c2 = sample_cover_lin(float2(x_col + dir_in * 0.038, y_puv));
    float3 c3 = sample_cover_lin(float2(x_col + dir_in * 0.060, y_puv));
    float3 s0 = lin_to_srgb3(c0);
    float3 s1 = lin_to_srgb3(c1);
    float3 s2 = lin_to_srgb3(c2);
    float3 s3 = lin_to_srgb3(c3);
    float g0 = length(s0 - s1);
    float g1 = 0.5 * (length(s1 - s0) + length(s1 - s2));
    float g2 = 0.5 * (length(s2 - s1) + length(s2 - s3));
    float g3 = length(s3 - s2);
    float w0 = exp(-5.0 * g0) * 1.00;
    float w1 = exp(-5.0 * g1) * 0.85;
    float w2 = exp(-5.0 * g2) * 0.65;
    float w3 = exp(-5.0 * g3) * 0.45;
    float ws = max(w0 + w1 + w2 + w3, 1e-4);
    return (c0 * w0 + c1 * w1 + c2 * w2 + c3 * w3) / ws;
}

// Pass 4 (24x24, linear RGBA16F): downsamples cover interior for zero-latency
// whole-frame ambient light harmony on fast-changing motion covers.
float4 ps_ext_amb_prep(VsOut i) : SV_Target {
    float2 puv = lerp(float2(0.06, 0.06), float2(0.94, 0.94), i.uv);
    float2 d = float2(0.025, 0.025);
    float3 c = sample_cover_lin(puv) * 0.36
             + sample_cover_lin(puv + float2( d.x,  d.y)) * 0.16
             + sample_cover_lin(puv + float2(-d.x,  d.y)) * 0.16
             + sample_cover_lin(puv + float2( d.x, -d.y)) * 0.16
             + sample_cover_lin(puv + float2(-d.x, -d.y)) * 0.16;
    return float4(c, 1.0);
}

// Pass 7 (64x64, linear RGBA16F): Pure GPU zero-latency 2D optical extension field.
// - Solid/uniform chromatic covers (`brat`, `honeybee`): 100% faithful edge color, zero darkening wall!
// - Dark-void covers with bright cropped foregrounds (`Future Nostalgia`): continuous smooth
//   bright-spike suppression into pitch-black perimeter anchor (zero white smoke, zero flicker!).
// - Textured/horizon covers (`Kyoto`, `Nettles`): preserves symmetric top/bottom horizons cleanly!
// - Dynamic covers (`Red`, `Portraits`): 0ms frame-locked light + ambient scene harmony!
// - Pure-white paper covers (`minor`, W2): curated radial gallery Morandi atmosphere!
float4 ps_ext_field_gpu(VsOut i) : SV_Target {
    float u = i.uv.x;
    float v = i.uv.y;
    float cut_x = clamp(g_ext_gpu.x, 0.56, 1.0);
    float motion_mode = saturate(g_ext_gpu.w);
    float inset = lerp(clamp(g_ext_style.z, 0.010, 0.085), 0.015, motion_mode);
    float x_r = clamp(cut_x - inset, 0.50, 0.992);
    float x_l = clamp(inset, 0.008, 0.10);

    // 1. Continuous dark-void perimeter consensus (6 calm right-edge refs + top-mid).
    static const float ref_y[6] = { 0.06, 0.17, 0.29, 0.41, 0.54, 0.94 };
    float3 dark_sum = float3(0.0, 0.0, 0.0);
    float dark_w_sum = 0.0;
    float dark_frac = 0.0;
    float3 ref_srgb_mean = float3(0.0, 0.0, 0.0);
    float3 ref_srgb[6];
    [unroll]
    for (int k = 0; k < 6; k++) {
        float ry = screen_v_to_poster_y(ref_y[k]);
        float3 rc = sample_edge_strip_lin(x_r, ry, -1.0);
        float3 rs = lin_to_srgb3(rc);
        ref_srgb[k] = rs;
        ref_srgb_mean += rs;
        float rl = srgb_luma3(rs);
        float dw = exp(-14.0 * rl);
        dark_sum += rc * dw;
        dark_w_sum += dw;
        dark_frac += smoothstep(0.16, 0.045, rl);
    }
    ref_srgb_mean *= (1.0 / 6.0);
    float edge_v_var = 0.0;
    [unroll]
    for (int k2 = 0; k2 < 6; k2++) {
        edge_v_var += length(ref_srgb[k2] - ref_srgb_mean);
    }
    edge_v_var *= (1.0 / 6.0);

    float3 top_mid_lin = sample_cover_lin(float2(lerp(x_l, x_r, 0.65), screen_v_to_poster_y(0.06)));
    float top_mid_l = srgb_luma3(lin_to_srgb3(top_mid_lin));
    float top_dw = exp(-14.0 * top_mid_l);
    dark_sum += top_mid_lin * top_dw;
    dark_w_sum += top_dw;
    dark_frac = (dark_frac + smoothstep(0.16, 0.045, top_mid_l)) * (1.0 / 7.0);

    float3 dark_col = dark_sum / max(dark_w_sum, 1e-4);
    float3 dark_srgb = lin_to_srgb3(dark_col);
    float dark_l = srgb_luma3(dark_srgb);
    float dark_void_conf = smoothstep(0.26, 0.52, dark_frac) * smoothstep(0.15, 0.045, dark_l);

    // 2. Sample current row plus progressive 5-tap vertical spread with `u` (smoothly
    //    dissolving any localized seam specks/stripes toward far right while keeping
    //    u=0 sharp and macro top/bottom horizons like Kyoto intact).
    float spread = 0.16 * smoothstep(0.04, 0.96, u);
    float v_taps[5] = {
        saturate(v - spread),
        saturate(v - spread * 0.5),
        v,
        saturate(v + spread * 0.5),
        saturate(v + spread)
    };
    float v_wts[5] = { 0.12, 0.22, 0.32, 0.22, 0.12 };

    float3 col_acc = float3(0.0, 0.0, 0.0);
    float spike_acc = 0.0;
    float d_lr_acc = 0.0;

    [unroll]
    for (int t = 0; t < 5; t++) {
        float vt = v_taps[t];
        float sm = (1.0 - motion_mode) * saturate(t_seam_lut.SampleLevel(s_linear, float2(vt, 0.5), 0.0).x);
        float vt_safe = (vt < 0.5) ? max(vt, 0.17) : min(vt, 0.83);
        float vt_use = lerp(vt, vt_safe, step(0.15, sm));
        float py = screen_v_to_poster_y(vt_use);

        float3 er = sample_edge_strip_lin(x_r, py, -1.0);
        float3 el = sample_edge_strip_lin(x_l, py,  1.0);
        float3 ers = lin_to_srgb3(er);
        float3 els = lin_to_srgb3(el);
        float d_lr = length(ers - els);
        float lr_agree = 1.0 - smoothstep(0.05, 0.18, d_lr);
        d_lr_acc += d_lr * v_wts[t];

        float luma_ex = srgb_luma3(ers) - dark_l;
        float col_ex = length(ers - dark_srgb);
        float fg_spike = dark_void_conf
            * smoothstep(0.055, 0.24, max(luma_ex, col_ex * 0.62))
            * (1.0 - lr_agree);
        float3 e_clean = lerp(er, dark_col, fg_spike);

        col_acc += e_clean * v_wts[t];
        spike_acc += fg_spike * v_wts[t];
    }

    // 3. Zero-latency frame ambient harmony (strictly gated by perimeter non-uniformity
    //    so solid-color covers like `brat` stay 100.000% pure untouched `#8ACE00`, while
    //    dynamic/scenic motion covers like `Portraits` & `Red` radiate live lighting!).
    float non_uniform = smoothstep(0.03, 0.14, max(edge_v_var, d_lr_acc * 0.85));
    float white_conf = saturate(g_ext_morandi.w) * (1.0 - motion_mode);
    float amb_mix = smoothstep(0.08, 0.88, u)
        * (0.22 * non_uniform + 0.16 * motion_mode * smoothstep(0.015, 0.08, max(edge_v_var, d_lr_acc)))
        * (1.0 - dark_void_conf)
        * (1.0 - white_conf);
    if (amb_mix > 0.001) {
        float3 amb_lin = max(t_ext_blur.SampleLevel(s_linear, float2(lerp(0.76, 0.44, u), v), 0.0).rgb, 0.0);
        col_acc = lerp(col_acc, amb_lin, amb_mix);
    }

    // 4. Pure-White Paper W2 Gallery Morandi atmosphere (ONLY on white paper covers like `minor`).
    if (white_conf > 0.001) {
        float v_scale = 1.07 - 0.16 * v;
        float dx = u - 0.24;
        float dy = v - 0.32;
        float rad_glow = 1.0 + 0.14 * exp(-(dx * dx * 2.0 + dy * dy * 2.4)) - 0.08 * u;
        float3 m_srgb = clamp(g_ext_morandi.rgb * (v_scale * rad_glow), 0.16, 0.68);
        float3 m_lin = pow(m_srgb, 2.2);
        float ramp = (white_conf > 0.45) ? 1.0 : smoothstep(0.04, 0.36, u);
        col_acc = lerp(col_acc, m_lin, saturate(white_conf * ramp));
    }

    return float4(max(col_acc, 0.0), saturate(1.0 - spike_acc));
}

// Pass 10 (64x64, linear RGBA16F): Adaptive 60fps GPU micro-temporal smoother for live
// motion covers — ~65ms silky damping on gentle edge sway (Red / Future Nostalgia) and
// instant same-frame snap (alpha -> 0.88) on real beat cuts & flashes (Portraits).
float4 ps_ext_temporal(VsOut i) : SV_Target {
    float4 curr = max(t_poster.SampleLevel(s_linear, i.uv, 0.0), 0.0);
    float base_a = saturate(g_ext_gpu.z);
    if (base_a >= 0.999) {
        return curr;
    }
    float4 prev = max(t_bg.SampleLevel(s_linear, i.uv, 0.0), 0.0);
    float delta = length(lin_to_srgb3(curr.rgb) - lin_to_srgb3(prev.rgb));
    float snap = smoothstep(0.08, 0.24, delta);
    float alpha = saturate(lerp(base_a, 0.88, snap));
    return lerp(prev, curr, alpha);
}

// Pass 11 (64x1, linear RGBA16F): Real-time symmetric left-edge profile for Centered mode wings.
float4 ps_ext_left_edge(VsOut i) : SV_Target {
    float v = i.uv.x;
    float motion_mode = saturate(g_ext_gpu.w);
    float inset = lerp(clamp(g_ext_style.z, 0.010, 0.085), 0.015, motion_mode);
    float x_l = clamp(inset, 0.008, 0.10);
    float3 col = sample_edge_strip_lin(x_l, screen_v_to_poster_y(v), 1.0);
    float white_conf = saturate(g_ext_morandi.w) * (1.0 - motion_mode);
    if (white_conf > 0.001) {
        float v_scale = 1.07 - 0.16 * v;
        float3 m_srgb = clamp(g_ext_morandi.rgb * v_scale, 0.14, 0.68);
        col = lerp(col, pow(m_srgb, 2.2), white_conf);
    }
    return float4(max(col, 0.0), 1.0);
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
    float toggle_s = toggle_t * toggle_t * (3.0 - 2.0 * toggle_t);
    float mix_s = toggle_s * enter_t;
    float poster_t = smoothstep(0.14, 1.0, toggle_t);
    float poster_vis_t = poster_t * enter_t;

    float bright_cover = smoothstep(0.46, 0.68, g_blend.y);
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
    float poster_mask = 0.0;
    float center_edge_w = 0.0;
    float ext_t = saturate(g_poster_b_dims.z);
    float ext_v2_active = step(0.5, g_ext_style.w);
    float spill_strength = saturate(g_spill.w) * mix_s;
    float lyrics_zone = 0.0;
    float v_t_mid = 0.0;
    float v_t_glass = 0.0;
    float v_glass_start = 0.48;

    // Landscape seamless Extended v4 geometry state.
    float ext_t_seam_r = 0.0;
    float ext_t_seam_l = 0.0;
    float ext_seam_start_r = 0.5;
    float ext_dof_mix = 0.0;
    float ext_poster_cx = 0.28;

    if (is_vertical) {
        // Portrait Lyrics Fusion (Option A: seamless progressive frosted glass):
        // 0%..46% crisp cover -> 46%..56% aligned 14px optical soft-focus ->
        // 51%..64% translucent 44px frosted glass revealing full-cover bokeh light.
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
        float y_mid_start = clamp(v_stage_h_frac - 0.125, 0.41, 0.48);
        float y_mid_end = min(v_stage_h_frac - 0.012, y_tex_max - 0.010);
        float t_mid_raw = saturate((i.uv.y - y_mid_start) / max(y_mid_end - y_mid_start, 0.08));
        float t_mid_cos = 0.5 - 0.5 * cos(t_mid_raw * 3.14159265);
        v_t_mid = pow(max(t_mid_cos, 0.0), 1.30);

        v_glass_start = y_mid_start + 0.025;
        float y_glass_end = min(v_stage_h_frac + 0.065, 0.66);
        float t_glass_raw = saturate((i.uv.y - v_glass_start) / max(y_glass_end - v_glass_start, 0.09));
        v_t_glass = 0.5 - 0.5 * cos(t_glass_raw * 3.14159265);

        spill_strength = 0.0;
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
        // Standard `fusionStyle = "fusion"` mask (blends into live am_bg `t_bg`).
        float x_end_side_std = min(min(side_stage_frac - 0.012, lyrics_x + 0.022), x_tex_max);
        float x_end_side = lerp(max(x_end_side_std * 0.62, 0.24), x_end_side_std, poster_t);
        float side_feather_w = side_stage_frac * lerp(0.35, 0.37, bright_cover);
        float x_start_side = max(x_end_side - side_feather_w, 0.16);
        float t_edge_side = saturate((i.uv.x - x_start_side) / max(x_end_side - x_start_side, 0.08));
        float t_cos_side = 0.5 - 0.5 * cos(t_edge_side * 3.14159265);
        float t_right_side = pow(max(t_cos_side, 0.0), 1.18);

        float side_gap = max(0.5 - center_stage_frac * 0.5, 0.0);
        center_edge_w = smoothstep(0.012, 0.060, side_gap);
        float center_feather_w = clamp(side_gap * 0.58, 0.045, 0.13);

        float x_end_center_r = min(poster_cx + stage_frac * 0.5, x_tex_max);
        float x_start_center_r = max(x_end_center_r - center_feather_w, poster_cx);
        float t_edge_cr = saturate((i.uv.x - x_start_center_r) / max(x_end_center_r - x_start_center_r, 0.01));
        float t_cos_cr = 0.5 - 0.5 * cos(t_edge_cr * 3.14159265);
        float right_oob = smoothstep(x_tex_max - 0.008, x_tex_max, i.uv.x) * center_edge_w;
        float t_right_center = max(pow(max(t_cos_cr, 0.0), 1.15) * center_edge_w, right_oob);

        float t_right = lerp(t_right_side, t_right_center, center_t);
        float x_start_r = lerp(x_start_side, x_start_center_r, center_t);
        float x_end_r = lerp(x_end_side, x_end_center_r, center_t);

        float x_end_l = max(poster_cx - stage_frac * 0.5, x_tex_min);
        float x_start_l = min(x_end_l + center_feather_w, poster_cx);
        float t_edge_l = saturate((x_start_l - i.uv.x) / max(x_start_l - x_end_l, 0.01));
        float t_cos_l = 0.5 - 0.5 * cos(t_edge_l * 3.14159265);
        float left_mist = pow(max(t_cos_l, 0.0), 1.15) * center_edge_w * smoothstep(0.0, 0.18, center_t);
        float left_oob = (1.0 - smoothstep(x_tex_min, x_tex_min + 0.008, i.uv.x)) * center_edge_w;
        float t_left = max(left_mist, left_oob * step(0.001, center_t));

        // Unified Row-Invariant Cinema Seam Geometry (v4):
        // - Verified static corner stickers (e.g. PA badge on honeybee) keep tight 2.8% join;
        // - Everywhere else (static & live motion!) uses one silky, vertically steady
        //   cinema feather — zero per-row jumping notches, zero twitching across gloves/wheels!
        if (ext_v2_active > 0.5 && ext_t > 0.001) {
            float motion_mode = saturate(g_ext_gpu.w);
            float4 seam = t_seam_lut.SampleLevel(s_linear, float2(i.uv.y, 0.5), 0);
            float white_bias = saturate(seam.z) * (1.0 - motion_mode);
            float x_end_clean = min(x_tex_max, lyrics_x + 0.032);
            float x_end_white = min(lyrics_x + 0.006, x_tex_max);
            float x_end_ext_full = lerp(x_end_clean, x_end_white, white_bias);
            float x_end_ext = lerp(max(x_end_ext_full * 0.62, 0.24), x_end_ext_full, poster_t);
            float static_fw = clamp(seam.y, 0.028, 0.195);
            float motion_fw = clamp(g_ext_gpu.y, 0.075, 0.155);
            float feather_ext = lerp(static_fw, motion_fw, motion_mode);
            float x_start_ext = max(x_end_ext - feather_ext, 0.18);
            float t_raw_ext = saturate((i.uv.x - x_start_ext) / max(x_end_ext - x_start_ext, 0.014));
            float t_cos_ext = 0.5 - 0.5 * cos(t_raw_ext * 3.14159265);
            // C2 quintic smootherstep on pure-white W2 gallery transitions eliminates
            // second-derivative Mach-band creases where the right gradient settles.
            float t_quintic = t_raw_ext * t_raw_ext * t_raw_ext * (t_raw_ext * (t_raw_ext * 6.0 - 15.0) + 10.0);
            float w2_smooth = saturate(g_ext_morandi.w) * (1.0 - motion_mode);
            float t_seam_side = lerp(t_cos_ext, t_quintic, w2_smooth);

            float ext_c_fw = clamp(feather_ext, 0.045, 0.12);
            float x_start_ext_cr = max(x_end_center_r - ext_c_fw, poster_cx);
            float t_raw_cr = saturate((i.uv.x - x_start_ext_cr) / max(x_end_center_r - x_start_ext_cr, 0.01));
            float t_seam_cr = max((0.5 - 0.5 * cos(t_raw_cr * 3.14159265)) * center_edge_w, right_oob);

            float ext_l_fw = clamp(feather_ext * 0.78, 0.045, 0.12);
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
            ext_dof_mix = lerp(saturate(seam.w), 0.44, motion_mode) * (1.0 - center_t * 0.5);
        }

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

        lyrics_zone = smoothstep(x_end_r - 0.10, x_end_r + 0.02, i.uv.x) * (1.0 - center_t);

        float bot_need     = smoothstep(0.46, 0.70, g_blend.w);
        float t_bot_raw    = saturate((i.uv.y - 0.66) / 0.28);
        float t_bot_cos    = 0.5 - 0.5 * cos(t_bot_raw * 3.14159265);
        float t_bot        = pow(max(t_bot_cos, 0.0), 0.86);
        float bot_dissolve = t_bot * bot_need * 0.92;
        poster_mask = (1.0 - t_right) * (1.0 - t_left) * (1.0 - bot_dissolve) * poster_vis_t;
    }

    // 3c. Mild Ambilight spill safety cap strictly for `fusionStyle = "fusion"`
    //     (`t_bg` + spill); Extended v2 applies zero hard luminance clamping.
    if (!is_vertical && spill_strength > 0.001) {
        float cap_need = spill_strength * mix_s * (1.0 - ext_t * ext_v2_active);
        if (cap_need > 0.001) {
            float bg_v_luma = dot(bg_velvet, float3(0.2126, 0.7152, 0.0722));
            float max_luma = lerp(0.30, 0.22, lyrics_zone) + bright_cover * 0.035;
            float compressed = soft_compress_luma(bg_v_luma, max_luma, 0.25);
            if (compressed < bg_v_luma) {
                float cap_scale = compressed / max(bg_v_luma, 1e-4);
                bg_velvet *= lerp(1.0, cap_scale, cap_need);
            }
        }
    }

    // 5. Perceptual sRGB blend (with per-poster aspect sampling for seamless
    //    static<->motion and track crossfades), upscale-gated CAS-lite sharpening
    //    for low-res artwork fallback, and 1/255 IGN dithering.
    float2 clamped_puv_a = saturate(puv_a);
    float3 poster_raw = max(t_poster.SampleLevel(s_linear, clamped_puv_a, 0.0).rgb, 0.0);
    float upscale = stage_h / max(g_dims.w, 1.0);
    float sharp_amt = smoothstep(1.15, 2.40, upscale) * 0.42 * lerp(1.0, 0.45, motion_b);
    float sharp_vis = is_vertical
        ? ((1.0 - v_t_mid) * poster_vis_t)
        : lerp(poster_mask, (1.0 - max(ext_t_seam_r, ext_t_seam_l)) * poster_vis_t, ext_t * ext_v2_active);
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
        // Stage 1: pixel-aligned ~14px optical soft-focus bridges the cover seam.
        float3 mid_srgb = sample_bicubic_bspline(t_ext_mid, i.uv);
        float3 mid_lin = pow(max(mid_srgb, 0.0), 2.2);

        // Stage 2: soft luminous frosted-glass bokeh of the reflected cover interior,
        // progressively harmonized with 12%..30% live `t_bg` so bright isolated
        // center patches blend cleanly while preserving rich multi-color light pools.
        float3 deep_srgb = sample_bicubic_bspline(t_ext_blur, i.uv);
        float fluid_w = lerp(0.12, 0.30, smoothstep(v_glass_start, 0.96, i.uv.y)) * v_t_glass;
        float3 deep_lin = lerp(pow(max(deep_srgb, 0.0), 2.2), bg_velvet, fluid_w);
        float3 glass_lin = lerp(mid_lin, deep_lin, v_t_glass);

        // Clean Apple-style vibrancy (1.20 avoids oversaturating warm skin/peach).
        float frost_amt = max(v_t_mid * 0.55, v_t_glass);
        float3 glass_srgb_v = pow(max(glass_lin, 0.0), 1.0 / 2.2);
        float g_srgb_luma = dot(glass_srgb_v, float3(0.2126, 0.7152, 0.0722));
        glass_srgb_v = saturate(lerp(g_srgb_luma.xxx, glass_srgb_v, 1.0 + 0.20 * frost_amt));
        glass_lin = pow(max(glass_srgb_v, 0.0), 2.2);

        // Bright-region-only legibility guard (C1 continuous, zero dark-cover impact):
        // leaves dark/rich covers (g_luma < 0.16) 100% untouched while smoothly
        // grounding bright sky/white covers into crisp translucent sRGB ~0.42..0.52.
        float scrim_t = smoothstep(0.42, 0.90, i.uv.y);
        float g_luma = dot(glass_lin, float3(0.2126, 0.7152, 0.0722));
        float bright_local = smoothstep(0.16, 0.46, g_luma);
        float target_knee = lerp(0.36, 0.21, bright_local);
        float compressed_luma = soft_compress_luma(g_luma, target_knee, lerp(0.36, 0.26, bright_local));
        if (compressed_luma < g_luma) {
            float scale = compressed_luma / max(g_luma, 1e-4);
            glass_lin *= lerp(1.0, scale, scrim_t * frost_amt);
        }
        float3 glass_srgb = pow(max(glass_lin, 0.0), 1.0 / 2.2);
        glass_srgb = pow(max(glass_srgb, 0.0), 1.0 + 0.26 * bright_local * scrim_t * frost_amt);

        // Subtle frosted-glass surface scatter on dark/mid regions gives airy
        // smoked-glass depth while keeping jet-black night covers clean.
        float glass_luma_srgb = dot(glass_srgb, float3(0.2126, 0.7152, 0.0722));
        float frost_scatter = 0.018 * (1.0 - smoothstep(0.20, 0.62, glass_luma_srgb)) * v_t_glass;
        glass_srgb = saturate(glass_srgb + frost_scatter);

        float3 v_srgb = lerp(poster_srgb, glass_srgb, v_t_mid);

        // Pixel-adaptive top luminance protection: leaves dark-top covers pure
        // while gently grounding bright misty/sky tops so title & artist pop.
        float top_band = 1.0 - smoothstep(0.0, 0.165, i.uv.y);
        if (top_band > 0.001) {
            float top_luma = dot(poster_lin, float3(0.2126, 0.7152, 0.0722));
            float top_bright = smoothstep(0.16, 0.52, top_luma);
            v_srgb *= (1.0 - top_band * top_band * top_bright * 0.34);
        }

        // Tactile etched-glass micro-grain strictly on the frosted glass surface.
        float frost_grain = tpdf_ign(i.pos.xy + float2(17.3, 41.7)) * (1.6 / 255.0) * v_t_mid;
        v_srgb = saturate(v_srgb + frost_grain);
        srgb = lerp(bg_srgb, v_srgb, poster_vis_t);
    } else {
        float3 fusion_srgb = lerp(bg_srgb, poster_srgb, poster_mask);
        if (ext_v2_active > 0.5 && ext_t > 0.001) {
            float is_left_wing = step(i.uv.x, ext_poster_cx) * step(0.01, center_t);
            float t_total_seam = saturate(max(ext_t_seam_r, ext_t_seam_l));
            float field_u = saturate((i.uv.x - ext_seam_start_r) / max(1.0 - ext_seam_start_r, 0.08));
            float3 ext_wing_lin;
            if (is_left_wing > 0.5) {
                ext_wing_lin = max(t_left_edge.SampleLevel(s_linear, float2(i.uv.y, 0.5), 0).rgb, 0.0);
            } else {
                ext_wing_lin = max(sample_bicubic_bspline(t_ext_blur, float2(field_u, i.uv.y)), 0.0);
            }

            // Subtle living light drift + beat breath strictly on static atmospheric covers
            // (zero synthetic wobble layered over live motion video or solid-color covers).
            float drift_allow = saturate(g_ext_style.y) * (1.0 - motion_b);
            if (drift_allow > 0.01 && t_total_seam > 0.001) {
                float t_sec = g_motion.x;
                float wave = sin(field_u * 2.6 - t_sec * 0.22 + i.uv.y * 1.8)
                           * cos(i.uv.y * 2.4 + t_sec * 0.16);
                float drift_env = smoothstep(0.05, 0.55, field_u) * (1.0 - is_left_wing);
                float beat_mod = (wobble_c * 0.025 + flash_c * 0.015) * drift_allow * drift_env;
                ext_wing_lin *= max(1.0 + wave * 0.035 * drift_allow * drift_env + beat_mod, 0.85);
            }

            // Stage 1: Progressive optical lens defocus softens sharp object edges (gloves,
            // sleeves, rocks, ornate frames) BEFORE they dissolve into the right field,
            // while clamping dark-void upward bleed so bright cuffs never cast a grey stub
            // into pitch-black pixels below them.
            float3 ext_wing_srgb = pow(max(ext_wing_lin, 0.0), 1.0 / 2.2);
            float ext_luma_s = dot(ext_wing_srgb, float3(0.2126, 0.7152, 0.0722));
            float dark_field_gate = 1.0 - smoothstep(0.04, 0.14, ext_luma_s);
            float3 poster_soft_srgb = poster_srgb;
            float dof_bell = sin(ext_t_seam_r * 3.14159265)
                * smoothstep(1.0, 0.28, ext_t_seam_r)
                * ext_dof_mix
                * (1.0 - is_left_wing);
            if (dof_bell > 0.005) {
                float3 mid_srgb = sample_bicubic_bspline(t_ext_mid, i.uv);
                float3 dark_safe = min(mid_srgb, max(poster_srgb, ext_wing_srgb) + 0.025);
                mid_srgb = lerp(mid_srgb, dark_safe, dark_field_gate);
                poster_soft_srgb = lerp(poster_srgb, mid_srgb, dof_bell * 0.60);
            }

            // Stage 2: Smooth perceptual cinema falloff — strictly independent of `poster_luma`
            // so gloves, steering wheels, and arms melt together as ONE steady silhouette
            // with zero black-hole biting, zero white-tooth steps, and zero motion twitching!
            float poster_luma_s = dot(poster_soft_srgb, float3(0.2126, 0.7152, 0.0722));
            float cinema_exp = 1.0 + 0.34 * dark_field_gate * (1.0 - is_left_wing);
            float t_blend = 1.0 - pow(max(1.0 - t_total_seam, 0.0), cinema_exp);
            float3 ext_out_srgb = lerp(poster_soft_srgb, ext_wing_srgb, t_blend);

            // Keep pure-white W2 -> Morandi transitions luminous & blush-tinted rather than
            // passing through flat grey-beige at the midpoint.
            float white_to_morandi = saturate(g_ext_morandi.w)
                * (1.0 - motion_b)
                * smoothstep(0.76, 0.90, poster_luma_s)
                * smoothstep(0.26, 0.36, ext_luma_s)
                * (1.0 - smoothstep(0.54, 0.66, ext_luma_s));
            if (white_to_morandi > 0.01) {
                float mist_bell = sin(t_blend * 3.14159265) * white_to_morandi;
                float3 ext_tint = ext_wing_srgb - ext_luma_s.xxx;
                ext_out_srgb = saturate(ext_out_srgb + ext_tint * (mist_bell * 0.45) + mist_bell * 0.025);
            }

            // Aperiodic organic photographic grain (strictly on grainy static covers).
            float grain_str = saturate(g_ext_style.x) * (1.0 - motion_b);
            if (grain_str > 0.01 && t_total_seam > 0.001) {
                float out_l = dot(ext_out_srgb, float3(0.2126, 0.7152, 0.0722));
                float midtone_w = smoothstep(0.03, 0.22, out_l) * (1.0 - smoothstep(0.76, 0.95, out_l));
                float grain = organic_film_grain(i.pos.xy) * (grain_str * 4.2 / 255.0) * midtone_w * t_total_seam;
                ext_out_srgb = saturate(ext_out_srgb + grain);
            }
            float3 ext_composed = lerp(bg_srgb, ext_out_srgb, poster_vis_t);
            srgb = lerp(fusion_srgb, ext_composed, ext_t);
        } else {
            srgb = fusion_srgb;
        }
    }

    // Exact 1-LSB TPDF IGN dither on 8-bit SDR targets (native 1:1 pixels).
    // Skipped on RGBA16F HDR targets where GPUI's HDR blit applies final 10-bit TPDF.
    float hdr_16f = g_poster_b_dims.w;
    if (hdr_16f < 0.5) {
        srgb = saturate(srgb + tpdf_ign(i.pos.xy) * (1.0 / 255.0));
    }
    return float4(srgb, 1.0);
}
