//! CPU-side GPU-instanced quad builders for sharp rows, defocused rows,
//! long-syllable bloom, credits, and interlude dots.

use amll_lyrics_core::{
    InterludeRenderState, LineAlign, LyricStyle, MotionConfig, RowRenderState, position_at,
};
use windows_numerics::Matrix3x2;

use super::atlas::{AtlasKey, RowAtlas};
use super::layout_cache::{
    LayoutCache, resolve_row_align, row_origin_x, row_pivot_x, shared_word_center,
    word_rect_vertical_bounds,
};
use super::shaders::{
    QUAD_MODE_CIRCLE_DOT, QUAD_MODE_COLOR_BGRA, QUAD_MODE_MONO_A8, QUAD_MODE_ROUNDED_PILL,
    QuadInstance,
};

pub(super) struct TaggedQuad {
    pub page_idx: Option<usize>,
    pub inst: QuadInstance,
}

pub(super) fn row_has_word_motion(row: &RowRenderState) -> bool {
    row.words.iter().any(|w| {
        !w.char_emphasis.is_empty()
            || w.lift_em.abs() > 0.0005
            || (w.scale - 1.0).abs() > 0.0005
            || w.glow_alpha > 0.005
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_row_quads(
    layout_cache: &LayoutCache,
    atlas: &RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    playhead_ms: f64,
    row: &RowRenderState,
    trans_reveal: f32,
    style: &LyricStyle,
    _motion: &MotionConfig,
    vw: f32,
    dpi_scale: f32,
    is_sharp_target: bool,
    is_hovered: bool,
) {
    let bg_vis = row.bg_expand.clamp(0.0, 1.0);
    let bg_alpha_vis = if row.is_bg || bg_vis < 0.999 {
        // Fade harmony & collapsing sandwiched rows steeply so rising lines never ghost through them.
        bg_vis * bg_vis
    } else {
        1.0
    };
    if bg_alpha_vis <= 0.015 {
        return;
    }
    let Some(cached) = layout_cache.rows.get(row.index).and_then(|o| o.as_ref()) else {
        return;
    };

    let dpr = dpi_scale.clamp(0.5, 4.0);
    let snap_px = |v: f32| {
        if is_sharp_target {
            (v * dpr).round() / dpr
        } else {
            v
        }
    };
    let max_w = cached.max_w;
    let font_size = cached.font_size;
    let row_align = resolve_row_align(style.align, row.is_duet);
    let col_origin_x = snap_px(row_origin_x(row_align, vw, style.padding_x, max_w));
    let origin_x = snap_px(col_origin_x + cached.main_offset_x);

    // Avoid hard vertical guillotine clipping on expanding harmony rows; rely on
    // smooth alpha + subtle glide/scale instead.
    let (clip_top, clip_bottom) = (-1e6, 1e6);
    let feather_flag = if is_sharp_target { 1.0 } else { 0.0 };

    let visual_scale = row.scale
        * if row.is_bg || bg_vis < 0.999 {
            0.94 + 0.06 * bg_vis
        } else {
            1.0
        };
    let bg_slide_y = if row.is_bg || bg_vis < 0.999 {
        -(1.0 - bg_vis) * font_size * 0.10
    } else {
        0.0
    };
    let pivot_x = row_pivot_x(row_align, col_origin_x, max_w);
    let pivot_y = row.y + row.height * 0.5;
    let row_xform = if (visual_scale - 1.0).abs() > 0.0005 || bg_slide_y.abs() > 0.05 {
        scale_and_translate_about(visual_scale, pivot_x, pivot_y, 0.0, bg_slide_y)
    } else {
        Matrix3x2::identity()
    };

    let base_alpha = (row.alpha * bg_alpha_vis).clamp(0.0, 1.0);

    // Hover rounded highlight pill (pure GPU SDF, zero D2D1 calls).
    if is_hovered
        && is_sharp_target
        && (!row.is_bg || bg_alpha_vis > 0.25)
        && style.hover_bg_alpha > 0.001
    {
        let pad_x = (style.font_size * 0.34).clamp(10.0, 18.0);
        let pad_y = if row.is_bg {
            (style.font_size * 0.14).clamp(4.0, 8.0)
        } else {
            (style.font_size * 0.22).clamp(6.0, 12.0)
        };
        let radius = style.hover_radius_px.clamp(0.0, 48.0);
        let left = (col_origin_x - pad_x).max(4.0);
        let right = (col_origin_x + max_w + pad_x).min(vw - 4.0);
        let top = row.y - pad_y;
        let bottom = row.y + row.height + pad_y;
        let col = tint_rgb(style.text_rgb, [1.0, 1.0, 1.0]);
        quads.push(TaggedQuad {
            page_idx: None,
            inst: QuadInstance {
                dst_rect: [left, top, (right - left).max(1.0), (bottom - top).max(1.0)],
                uv_rect: [0.0; 4],
                xform_row0: [1.0, 0.0, 0.0, 0.0],
                xform_row1: [0.0, 1.0, 0.0, 0.0],
                sweep: [0.0, 0.0, style.hover_bg_alpha, style.hover_bg_alpha],
                color_mode: [col[0], col[1], col[2], QUAD_MODE_ROUNDED_PILL],
                clip_extra: [-1e6, 1e6, radius, 1.0],
            },
        });
    }

    // Main lyric line.
    if let Some(main_slot) = atlas.get(&AtlasKey::RowMain(row.index)).copied() {
        let (pw, ph) = atlas.page_size(main_slot.page_idx);
        let main_mode = if main_slot.is_color_bgra {
            QUAD_MODE_COLOR_BGRA
        } else {
            QUAD_MODE_MONO_A8
        };
        let per_word_active = row.is_active || row_has_word_motion(row);
        if per_word_active
            && row.word_timed
            && !cached.word_geoms.is_empty()
            && cached.word_geoms.len() == row.words.len()
            && let Some(masks) = &cached.word_masks
        {
            let line_offset = if !row.is_active && row.is_passed {
                1.0_f32
            } else {
                ((playhead_ms - cached.line_start_ms) / cached.line_duration_ms).clamp(0.0, 1.0)
                    as f32
            };
            let lit_rgb = if row.is_active {
                tint_rgb(style.text_rgb, [1.0, 1.0, 1.0])
            } else {
                tint_rgb(style.text_rgb, [0.97, 0.98, 1.0])
            };
            let unlit_a = if !row.is_active && row.is_passed {
                base_alpha
            } else if row.is_bg {
                (style.bg_unlit_alpha() * bg_alpha_vis)
                    .min(base_alpha)
                    .clamp(0.0, 1.0)
            } else {
                (style.unlit_active_alpha * bg_alpha_vis)
                    .min(base_alpha * 0.85)
                    .clamp(0.0, 1.0)
            };

            let mut unlit_clips: Vec<[f32; 4]> = Vec::new();
            let mut lit_batches: Vec<(i32, f32, Vec<[f32; 4]>)> = Vec::new();

            for (wi, geom) in cached.word_geoms.iter().enumerate() {
                if geom.is_whitespace || geom.rects.is_empty() {
                    continue;
                }
                let word = &row.words[wi];
                let spec = masks.specs[wi];
                let mask_pos = position_at(&masks.keyframes[wi], line_offset);
                let mask_width = spec.total_aspect() * spec.total_width();
                let band_start_local = mask_pos + spec.left_percent() / 100.0 * mask_width;

                let lift_px = word.lift_em * font_size;
                let word_scale = word.scale.clamp(0.85, 1.35);
                let has_scale = (word_scale - 1.0).abs() > 0.0005;
                let has_lift = lift_px.abs() > 0.05;

                // Unclipped per-character held-note wave from cached 1-char outline atlas cells.
                if !word.char_emphasis.is_empty() {
                    for ce in &word.char_emphasis {
                        let ckey = (geom.utf16_start + ce.utf16_offset, ce.utf16_len);
                        let Some(ce_entry) = cached.char_entries.get(&ckey) else {
                            continue;
                        };
                        let Some(cslot) =
                            atlas.get(&AtlasKey::RowChar(row.index, ckey.0, ckey.1)).copied()
                        else {
                            continue;
                        };
                        let cmode = if cslot.is_color_bgra {
                            QUAD_MODE_COLOR_BGRA
                        } else {
                            QUAD_MODE_MONO_A8
                        };
                        for m in &ce_entry.metrics {
                            if m.width <= 0.01 {
                                continue;
                            }
                            let parent = geom
                                .rects
                                .iter()
                                .find(|r| (r.top - m.top).abs() < 2.0)
                                .unwrap_or(&geom.rects[0]);
                            let char_left = origin_x + m.left;
                            let char_right = char_left + m.width;
                            let char_top = row.y + m.top;
                            let char_cx = char_left + m.width * 0.5;
                            let char_cy = char_top + m.height * 0.5;
                            let char_xform = scale_and_translate_about(
                                ce.scale.clamp(0.95, 1.12),
                                char_cx,
                                char_cy,
                                ce.shift_x_em * font_size,
                                ce.lift_em * font_size,
                            );
                            let total_xform = mul_matrix(char_xform, row_xform);
                            let grad_start_x = (origin_x + parent.left) - spec.padding
                                + (band_start_local - parent.offset_in_word);
                            let grad_end_x = grad_start_x + spec.fade_width;
                            let sweep = make_sweep(
                                grad_start_x,
                                grad_end_x,
                                char_left,
                                char_right,
                                base_alpha,
                                unlit_a,
                            );
                            quads.push(TaggedQuad {
                                page_idx: Some(cslot.page_idx),
                                inst: QuadInstance {
                                    dst_rect: [
                                        char_left + cslot.dip_x0,
                                        char_top + cslot.dip_y0,
                                        cslot.dip_w,
                                        cslot.dip_h,
                                    ],
                                    uv_rect: [cslot.u0, cslot.v0, cslot.du, cslot.dv],
                                    xform_row0: mat_row0(total_xform),
                                    xform_row1: mat_row1(total_xform),
                                    sweep,
                                    color_mode: [lit_rgb[0], lit_rgb[1], lit_rgb[2], cmode],
                                    clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                                },
                            });
                        }
                    }
                    continue;
                }

                // Batch contiguous stationary unlit or uniformly-lifted fully-lit word spans.
                if !has_scale {
                    let mut all_unlit = !has_lift;
                    let mut all_lit = true;
                    for rect in &geom.rects {
                        if rect.width <= 0.01 {
                            continue;
                        }
                        let rect_left = origin_x + rect.left;
                        let rect_right = rect_left + rect.width;
                        let grad_start_x =
                            rect_left - spec.padding + (band_start_local - rect.offset_in_word);
                        let grad_end_x = grad_start_x + spec.fade_width;
                        if grad_end_x > rect_left - 0.5 {
                            all_unlit = false;
                        }
                        if grad_start_x < rect_right + 0.5 {
                            all_lit = false;
                        }
                    }
                    if all_unlit {
                        for rect in &geom.rects {
                            if rect.width <= 0.01 {
                                continue;
                            }
                            let (ct, cb) = word_rect_vertical_bounds(rect, 0.0, font_size);
                            let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
                            let lx1 = rect.left + rect.width
                                + if rect.is_line_end { 12.0 } else { 0.0 };
                            push_merged_local(&mut unlit_clips, [lx0, ct, lx1, cb]);
                        }
                        continue;
                    }
                    if all_lit {
                        let lift_q = (lift_px * 32.0).round() as i32;
                        let entry = match lit_batches.last_mut() {
                            Some(last) if last.0 == lift_q => last,
                            _ => {
                                lit_batches.push((lift_q, lift_px, Vec::new()));
                                lit_batches.last_mut().expect("just pushed")
                            }
                        };
                        for rect in &geom.rects {
                            if rect.width <= 0.01 {
                                continue;
                            }
                            let (ct, cb) = word_rect_vertical_bounds(rect, 0.0, font_size);
                            let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
                            let lx1 = rect.left + rect.width
                                + if rect.is_line_end { 12.0 } else { 0.0 };
                            push_merged_local(&mut entry.2, [lx0, ct, lx1, cb]);
                        }
                        continue;
                    }
                }

                // Active sweeping / scaled word rects.
                let word_xform = if has_scale || has_lift {
                    let (pivot_cx, pivot_cy) = if has_scale {
                        shared_word_center(&cached.word_geoms, &row.words, wi)
                    } else {
                        (geom.center_x, geom.center_y)
                    };
                    scale_and_translate_about(
                        word_scale,
                        origin_x + pivot_cx,
                        row.y + pivot_cy,
                        0.0,
                        lift_px,
                    )
                } else {
                    Matrix3x2::identity()
                };
                let total_xform = mul_matrix(word_xform, row_xform);

                for rect in &geom.rects {
                    if rect.width <= 0.01 {
                        continue;
                    }
                    let rect_left = origin_x + rect.left;
                    let rect_right = rect_left + rect.width;
                    let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
                    let lx1 = rect.left + rect.width + if rect.is_line_end { 12.0 } else { 0.0 };
                    let (ly0, ly1) = word_rect_vertical_bounds(rect, 0.0, font_size);
                    let grad_start_x =
                        rect_left - spec.padding + (band_start_local - rect.offset_in_word);
                    let grad_end_x = grad_start_x + spec.fade_width;
                    let sweep = make_sweep(
                        grad_start_x,
                        grad_end_x,
                        rect_left,
                        rect_right,
                        base_alpha,
                        unlit_a,
                    );
                    let uv = main_slot.sub_uv(lx0, ly0, lx1, ly1, pw, ph);
                    quads.push(TaggedQuad {
                        page_idx: Some(main_slot.page_idx),
                        inst: QuadInstance {
                            dst_rect: [
                                origin_x + lx0,
                                row.y + ly0,
                                (lx1 - lx0).max(0.1),
                                (ly1 - ly0).max(0.1),
                            ],
                            uv_rect: uv,
                            xform_row0: mat_row0(total_xform),
                            xform_row1: mat_row1(total_xform),
                            sweep,
                            color_mode: [lit_rgb[0], lit_rgb[1], lit_rgb[2], main_mode],
                            clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                        },
                    });
                }
            }

            // Flush batched stationary unlit spans.
            let unlit_rgb = tint_rgb(style.text_rgb, [0.97, 0.98, 1.0]);
            for &[lx0, ly0, lx1, ly1] in &unlit_clips {
                let uv = main_slot.sub_uv(lx0, ly0, lx1, ly1, pw, ph);
                quads.push(TaggedQuad {
                    page_idx: Some(main_slot.page_idx),
                    inst: QuadInstance {
                        dst_rect: [
                            origin_x + lx0,
                            row.y + ly0,
                            (lx1 - lx0).max(0.1),
                            (ly1 - ly0).max(0.1),
                        ],
                        uv_rect: uv,
                        xform_row0: mat_row0(row_xform),
                        xform_row1: mat_row1(row_xform),
                        sweep: [0.0, 0.0, unlit_a, unlit_a],
                        color_mode: [unlit_rgb[0], unlit_rgb[1], unlit_rgb[2], main_mode],
                        clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                    },
                });
            }

            // Flush batched uniformly-lifted fully-lit spans.
            for (_, lift_px, clips) in &lit_batches {
                let lift_xform = if lift_px.abs() > 0.05 {
                    mul_matrix(
                        Matrix3x2 {
                            M11: 1.0,
                            M12: 0.0,
                            M21: 0.0,
                            M22: 1.0,
                            M31: 0.0,
                            M32: *lift_px,
                        },
                        row_xform,
                    )
                } else {
                    row_xform
                };
                for &[lx0, ly0, lx1, ly1] in clips {
                    let uv = main_slot.sub_uv(lx0, ly0, lx1, ly1, pw, ph);
                    quads.push(TaggedQuad {
                        page_idx: Some(main_slot.page_idx),
                        inst: QuadInstance {
                            dst_rect: [
                                origin_x + lx0,
                                row.y + ly0,
                                (lx1 - lx0).max(0.1),
                                (ly1 - ly0).max(0.1),
                            ],
                            uv_rect: uv,
                            xform_row0: mat_row0(lift_xform),
                            xform_row1: mat_row1(lift_xform),
                            sweep: [0.0, 0.0, base_alpha, base_alpha],
                            color_mode: [lit_rgb[0], lit_rgb[1], lit_rgb[2], main_mode],
                            clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                        },
                    });
                }
            }
        } else {
            // Inactive / line-timed row: 1 single quad for the entire main text!
            let col = if row.is_active {
                tint_rgb(style.text_rgb, [1.0, 1.0, 1.0])
            } else {
                tint_rgb(style.text_rgb, [0.97, 0.98, 1.0])
            };
            quads.push(TaggedQuad {
                page_idx: Some(main_slot.page_idx),
                inst: QuadInstance {
                    dst_rect: [
                        origin_x + main_slot.dip_x0,
                        row.y + main_slot.dip_y0,
                        main_slot.dip_w,
                        main_slot.dip_h,
                    ],
                    uv_rect: [main_slot.u0, main_slot.v0, main_slot.du, main_slot.dv],
                    xform_row0: mat_row0(row_xform),
                    xform_row1: mat_row1(row_xform),
                    sweep: [0.0, 0.0, base_alpha, base_alpha],
                    color_mode: [col[0], col[1], col[2], main_mode],
                    clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                },
            });
        }
    }

    // Translation sub-line (1 quad), smoothly revealed/hidden by `trans_reveal`.
    let tr = trans_reveal.clamp(0.0, 1.0);
    let mut sub_y = row.y + cached.main_height;
    if cached.trans_layout.is_some() {
        let ta = (row.trans_alpha * bg_alpha_vis).clamp(0.0, 1.0);
        if ta > 0.005
            && let Some(tslot) = atlas.get(&AtlasKey::RowTrans(row.index)).copied()
        {
            let col = tint_rgb(style.text_rgb, [0.95, 0.97, 1.0]);
            let mode = if tslot.is_color_bgra {
                QUAD_MODE_COLOR_BGRA
            } else {
                QUAD_MODE_MONO_A8
            };
            let trans_glide = -(1.0 - tr) * (cached.trans_height * 0.25).min(6.0);
            let trans_rel_y = if trans_glide.abs() < 0.01 {
                snap_px(cached.main_height + style.trans_gap)
            } else {
                cached.main_height + style.trans_gap + trans_glide
            };
            quads.push(TaggedQuad {
                page_idx: Some(tslot.page_idx),
                inst: QuadInstance {
                    dst_rect: [
                        col_origin_x + tslot.dip_x0,
                        row.y + trans_rel_y + tslot.dip_y0,
                        tslot.dip_w,
                        tslot.dip_h,
                    ],
                    uv_rect: [tslot.u0, tslot.v0, tslot.du, tslot.dv],
                    xform_row0: mat_row0(row_xform),
                    xform_row1: mat_row1(row_xform),
                    sweep: [0.0, 0.0, ta, ta],
                    color_mode: [col[0], col[1], col[2], mode],
                    clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                },
            });
        }
        sub_y += (style.trans_gap + cached.trans_height) * tr;
    }

    // Romanization sub-line (1 quad).
    if cached.roma_layout.is_some() {
        sub_y += style.trans_gap * 0.6;
        let pass_fade = if row.is_passed {
            (row.alpha / style.passed_alpha.max(0.05)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let ra = (style.roman_alpha.clamp(0.0, 1.0) * pass_fade * bg_alpha_vis).clamp(0.0, 1.0);
        if ra > 0.005
            && let Some(rslot) = atlas.get(&AtlasKey::RowRoma(row.index)).copied()
        {
            let col = tint_rgb(style.text_rgb, [0.92, 0.95, 1.0]);
            let mode = if rslot.is_color_bgra {
                QUAD_MODE_COLOR_BGRA
            } else {
                QUAD_MODE_MONO_A8
            };
            quads.push(TaggedQuad {
                page_idx: Some(rslot.page_idx),
                inst: QuadInstance {
                    dst_rect: [
                        col_origin_x + rslot.dip_x0,
                        sub_y + rslot.dip_y0,
                        rslot.dip_w,
                        rslot.dip_h,
                    ],
                    uv_rect: [rslot.u0, rslot.v0, rslot.du, rslot.dv],
                    xform_row0: mat_row0(row_xform),
                    xform_row1: mat_row1(row_xform),
                    sweep: [0.0, 0.0, ra, ra],
                    color_mode: [col[0], col[1], col[2], mode],
                    clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                },
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_bloom_quads(
    layout_cache: &LayoutCache,
    atlas: &RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    playhead_ms: f64,
    row: &RowRenderState,
    style: &LyricStyle,
    _motion: &MotionConfig,
    vw: f32,
) {
    let bg_vis = row.bg_expand.clamp(0.0, 1.0);
    let bg_alpha_vis = if row.is_bg || bg_vis < 0.999 {
        bg_vis * bg_vis
    } else {
        1.0
    };
    if bg_alpha_vis <= 0.015 || !row.word_timed {
        return;
    }
    let Some(cached) = layout_cache.rows.get(row.index).and_then(|o| o.as_ref()) else {
        return;
    };
    if cached.word_geoms.len() != row.words.len() {
        return;
    }
    let Some(masks) = &cached.word_masks else {
        return;
    };
    let Some(main_slot) = atlas.get(&AtlasKey::RowMain(row.index)).copied() else {
        return;
    };
    let (pw, ph) = atlas.page_size(main_slot.page_idx);
    let main_mode = if main_slot.is_color_bgra {
        QUAD_MODE_COLOR_BGRA
    } else {
        QUAD_MODE_MONO_A8
    };

    let line_offset = if !row.is_active && row.is_passed {
        1.0_f32
    } else {
        ((playhead_ms - cached.line_start_ms) / cached.line_duration_ms).clamp(0.0, 1.0) as f32
    };
    let row_alpha_norm = if row.is_bg {
        (row.alpha / style.bg_lit_alpha().max(0.05)).clamp(0.0, 1.0)
    } else {
        (row.alpha / style.active_alpha.max(0.05)).clamp(0.0, 1.0)
    };

    let max_w = cached.max_w;
    let font_size = cached.font_size;
    let row_align = resolve_row_align(style.align, row.is_duet);
    let col_origin_x = row_origin_x(row_align, vw, style.padding_x, max_w);
    let origin_x = col_origin_x + cached.main_offset_x;
    let visual_scale = row.scale
        * if row.is_bg || bg_vis < 0.999 {
            0.94 + 0.06 * bg_vis
        } else {
            1.0
        };
    let bg_slide_y = if row.is_bg || bg_vis < 0.999 {
        -(1.0 - bg_vis) * font_size * 0.10
    } else {
        0.0
    };
    let pivot_x = row_pivot_x(row_align, col_origin_x, max_w);
    let pivot_y = row.y + row.height * 0.5;
    let row_xform = if (visual_scale - 1.0).abs() > 0.0005 || bg_slide_y.abs() > 0.05 {
        scale_and_translate_about(visual_scale, pivot_x, pivot_y, 0.0, bg_slide_y)
    } else {
        Matrix3x2::identity()
    };
    let (clip_top, clip_bottom) = (-1e6, 1e6);

    for (wi, geom) in cached.word_geoms.iter().enumerate() {
        let word = &row.words[wi];
        if geom.is_whitespace || geom.rects.is_empty() || word.glow_alpha <= 0.005 {
            continue;
        }
        let spec = masks.specs[wi];
        let mask_pos = position_at(&masks.keyframes[wi], line_offset);
        let mask_width = spec.total_aspect() * spec.total_width();
        let band_start_local = mask_pos + spec.left_percent() / 100.0 * mask_width;

        if !word.char_emphasis.is_empty() {
            for ce in &word.char_emphasis {
                if ce.glow_alpha <= 0.005 {
                    continue;
                }
                let ckey = (geom.utf16_start + ce.utf16_offset, ce.utf16_len);
                let Some(ce_entry) = cached.char_entries.get(&ckey) else {
                    continue;
                };
                let Some(cslot) =
                    atlas.get(&AtlasKey::RowChar(row.index, ckey.0, ckey.1)).copied()
                else {
                    continue;
                };
                let glow_a = (ce.glow_alpha * row_alpha_norm * bg_alpha_vis * 0.90).clamp(0.0, 1.0);
                if glow_a <= 0.004 {
                    continue;
                }
                let cmode = if cslot.is_color_bgra {
                    QUAD_MODE_COLOR_BGRA
                } else {
                    QUAD_MODE_MONO_A8
                };
                for m in &ce_entry.metrics {
                    if m.width <= 0.01 {
                        continue;
                    }
                    let parent = geom
                        .rects
                        .iter()
                        .find(|r| (r.top - m.top).abs() < 2.0)
                        .unwrap_or(&geom.rects[0]);
                    let char_left = origin_x + m.left;
                    let char_right = char_left + m.width;
                    let char_top = row.y + m.top;
                    let char_cx = char_left + m.width * 0.5;
                    let char_cy = char_top + m.height * 0.5;
                    let char_xform = scale_and_translate_about(
                        ce.scale.clamp(0.95, 1.12),
                        char_cx,
                        char_cy,
                        ce.shift_x_em * font_size,
                        ce.lift_em * font_size,
                    );
                    let total_xform = mul_matrix(char_xform, row_xform);
                    let grad_start_x = (origin_x + parent.left) - spec.padding
                        + (band_start_local - parent.offset_in_word);
                    let grad_end_x = grad_start_x + spec.fade_width;
                    if grad_end_x <= char_left - 0.5 {
                        continue;
                    }
                    let sweep =
                        make_sweep(grad_start_x, grad_end_x, char_left, char_right, glow_a, 0.0);
                    quads.push(TaggedQuad {
                        page_idx: Some(cslot.page_idx),
                        inst: QuadInstance {
                            dst_rect: [
                                char_left + cslot.dip_x0,
                                char_top + cslot.dip_y0,
                                cslot.dip_w,
                                cslot.dip_h,
                            ],
                            uv_rect: [cslot.u0, cslot.v0, cslot.du, cslot.dv],
                            xform_row0: mat_row0(total_xform),
                            xform_row1: mat_row1(total_xform),
                            sweep,
                            color_mode: [1.0, 1.0, 1.0, cmode],
                            clip_extra: [clip_top, clip_bottom, 0.0, 0.0],
                        },
                    });
                }
            }
            continue;
        }

        let lift_px = word.lift_em * font_size;
        let word_scale = word.scale.clamp(0.85, 1.35);
        let (pivot_cx, pivot_cy) = shared_word_center(&cached.word_geoms, &row.words, wi);
        let word_xform = if (word_scale - 1.0).abs() > 0.0005 || lift_px.abs() > 0.05 {
            scale_and_translate_about(
                word_scale,
                origin_x + pivot_cx,
                row.y + pivot_cy,
                0.0,
                lift_px,
            )
        } else {
            Matrix3x2::identity()
        };
        let total_xform = mul_matrix(word_xform, row_xform);
        let glow_a = (word.glow_alpha * row_alpha_norm * bg_alpha_vis * 0.88).clamp(0.0, 1.0);
        if glow_a <= 0.004 {
            continue;
        }

        for rect in &geom.rects {
            if rect.width <= 0.01 {
                continue;
            }
            let rect_left = origin_x + rect.left;
            let rect_right = rect_left + rect.width;
            let grad_start_x =
                rect_left - spec.padding + (band_start_local - rect.offset_in_word);
            let grad_end_x = grad_start_x + spec.fade_width;
            if grad_end_x <= rect_left - 0.5 {
                continue;
            }
            let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
            let lx1 = rect.left + rect.width + if rect.is_line_end { 12.0 } else { 0.0 };
            let (ly0, ly1) = word_rect_vertical_bounds(rect, 0.0, font_size);
            let sweep = make_sweep(grad_start_x, grad_end_x, rect_left, rect_right, glow_a, 0.0);
            let uv = main_slot.sub_uv(lx0, ly0, lx1, ly1, pw, ph);
            quads.push(TaggedQuad {
                page_idx: Some(main_slot.page_idx),
                inst: QuadInstance {
                    dst_rect: [
                        origin_x + lx0,
                        row.y + ly0,
                        (lx1 - lx0).max(0.1),
                        (ly1 - ly0).max(0.1),
                    ],
                    uv_rect: uv,
                    xform_row0: mat_row0(total_xform),
                    xform_row1: mat_row1(total_xform),
                    sweep,
                    color_mode: [1.0, 1.0, 1.0, main_mode],
                    clip_extra: [clip_top, clip_bottom, 0.0, 0.0],
                },
            });
        }
    }
}

pub(super) fn emit_credits_quad(
    atlas: &RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    style: &LyricStyle,
    credits_y: f32,
    credits_key_hash: u64,
) {
    let Some(slot) = atlas.get(&AtlasKey::Credits(credits_key_hash)).copied() else {
        return;
    };
    let col = tint_rgb(style.text_rgb, [0.94, 0.96, 1.0]);
    quads.push(TaggedQuad {
        page_idx: Some(slot.page_idx),
        inst: QuadInstance {
            dst_rect: [
                style.padding_x + slot.dip_x0,
                credits_y + slot.dip_y0,
                slot.dip_w,
                slot.dip_h,
            ],
            uv_rect: [slot.u0, slot.v0, slot.du, slot.dv],
            xform_row0: [1.0, 0.0, 0.0, 0.0],
            xform_row1: [0.0, 1.0, 0.0, 0.0],
            sweep: [0.0, 0.0, 0.42, 0.42],
            color_mode: [
                col[0],
                col[1],
                col[2],
                if slot.is_color_bgra {
                    QUAD_MODE_COLOR_BGRA
                } else {
                    QUAD_MODE_MONO_A8
                },
            ],
            clip_extra: [-1e6, 1e6, 0.0, 1.0],
        },
    });
}

pub(super) fn emit_interlude_quads(
    quads: &mut Vec<TaggedQuad>,
    inter: &InterludeRenderState,
    style: &LyricStyle,
    vw: f32,
) {
    let scale = (inter.snapshot.scale as f32 * style.dot_scale.clamp(0.3, 2.5)).clamp(0.0, 3.0);
    let dot_d = style.font_size * 0.27 * scale;
    let dot_g = style.font_size * 0.18 * scale;
    let r = dot_d * 0.5;
    if r <= 0.25 {
        return;
    }
    let span = dot_d * 3.0 + dot_g * 2.0;
    let left_x = match resolve_row_align(style.align, inter.is_duet) {
        LineAlign::Left => style.padding_x,
        LineAlign::Center => (vw - span) * 0.5,
        LineAlign::Right => vw - style.padding_x - span,
    };
    let col = tint_rgb(style.text_rgb, [0.98, 0.99, 1.0]);
    for (di, dot_alpha) in inter.snapshot.dot_opacities.iter().enumerate() {
        let a = (*dot_alpha as f32 * inter.snapshot.opacity as f32).clamp(0.0, 1.0);
        if a <= 0.01 {
            continue;
        }
        let cx = left_x + r + di as f32 * (dot_d + dot_g);
        let cy = inter.y;
        quads.push(TaggedQuad {
            page_idx: None,
            inst: QuadInstance {
                dst_rect: [cx - r, cy - r, dot_d, dot_d],
                uv_rect: [0.0; 4],
                xform_row0: [1.0, 0.0, 0.0, 0.0],
                xform_row1: [0.0, 1.0, 0.0, 0.0],
                sweep: [0.0, 0.0, a, a],
                color_mode: [col[0], col[1], col[2], QUAD_MODE_CIRCLE_DOT],
                clip_extra: [-1e6, 1e6, 0.0, 1.0],
            },
        });
    }
}

pub(super) fn tint_rgb(base: [f32; 3], scale: [f32; 3]) -> [f32; 3] {
    [
        (base[0] * scale[0]).clamp(0.0, 1.0),
        (base[1] * scale[1]).clamp(0.0, 1.0),
        (base[2] * scale[2]).clamp(0.0, 1.0),
    ]
}

pub(super) fn make_sweep(
    grad_start_x: f32,
    grad_end_x: f32,
    left: f32,
    right: f32,
    lit_a: f32,
    unlit_a: f32,
) -> [f32; 4] {
    if grad_start_x >= right + 0.5 {
        [0.0, 0.0, lit_a, lit_a]
    } else if grad_end_x <= left - 0.5 {
        [0.0, 0.0, unlit_a, unlit_a]
    } else {
        let fade_w = (grad_end_x - grad_start_x).max(1.0);
        [grad_start_x, 1.0 / fade_w, lit_a, unlit_a]
    }
}

fn push_merged_local(list: &mut Vec<[f32; 4]>, rect: [f32; 4]) {
    if let Some(last) = list.last_mut()
        && (last[1] - rect[1]).abs() < 2.0
        && (last[3] - rect[3]).abs() < 2.0
        && rect[0] <= last[2] + 4.0
        && rect[2] >= last[0] - 4.0
    {
        last[0] = last[0].min(rect[0]);
        last[2] = last[2].max(rect[2]);
        return;
    }
    list.push(rect);
}

pub(super) fn scale_and_translate_about(
    scale: f32,
    pivot_x: f32,
    pivot_y: f32,
    dx: f32,
    dy: f32,
) -> Matrix3x2 {
    Matrix3x2 {
        M11: scale,
        M12: 0.0,
        M21: 0.0,
        M22: scale,
        M31: pivot_x * (1.0 - scale) + dx,
        M32: pivot_y * (1.0 - scale) + dy,
    }
}

pub(super) fn mul_matrix(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: a.M11 * b.M11 + a.M12 * b.M21,
        M12: a.M11 * b.M12 + a.M12 * b.M22,
        M21: a.M21 * b.M11 + a.M22 * b.M21,
        M22: a.M21 * b.M12 + a.M22 * b.M22,
        M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
        M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
    }
}

pub(super) fn mat_row0(m: Matrix3x2) -> [f32; 4] {
    [m.M11, m.M21, m.M31, 0.0]
}

pub(super) fn mat_row1(m: Matrix3x2) -> [f32; 4] {
    [m.M12, m.M22, m.M32, 0.0]
}
