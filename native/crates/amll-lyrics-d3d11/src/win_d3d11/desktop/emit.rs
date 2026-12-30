use super::*;
use crate::win_d3d11::atlas;

pub(super) fn queue_text_job(
    atlas: &atlas::RowAtlas,
    cache: &HashMap<u64, DesktopTextEntry>,
    key: u64,
    jobs: &mut Vec<RasterJob>,
) {
    let ak = AtlasKey::DesktopText(key);
    if atlas.get(&ak).is_some() {
        return;
    }
    if jobs.iter().any(|j| j.key == ak) {
        return;
    }
    let Some(entry) = cache.get(&key) else {
        return;
    };
    let pad_y = (entry.height * 0.25).max(DESKTOP_STRIP_MIN_PAD_Y);
    let x0 = entry.tight_x0 - DESKTOP_STRIP_PAD_X;
    let x1 = entry.tight_x1 + DESKTOP_STRIP_PAD_X;
    jobs.push(RasterJob {
        key: ak,
        layout: entry.layout.clone(),
        dip_x0: x0,
        dip_y0: -pad_y,
        dip_w: (x1 - x0).max(1.0),
        dip_h: (entry.height + pad_y * 2.0).max(1.0),
        is_color: entry.is_color,
        use_outline: false,
        native_1x: entry.height <= 40.0,
    });
}

pub(super) fn resolve_horiz_origin(
    align: LineAlign,
    origin_x: f32,
    avail_w: f32,
    natural_w: f32,
    scroll_x: f32,
    clip_x: Option<(f32, f32)>,
) -> f32 {
    if let Some((cl, _)) = clip_x {
        cl - scroll_x
    } else {
        match align {
            LineAlign::Left => origin_x,
            LineAlign::Center => origin_x + (avail_w - natural_w) * 0.5,
            LineAlign::Right => origin_x + (avail_w - natural_w),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_desktop_horiz_row(
    cache: &DesktopRenderCache,
    atlas: &atlas::RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    playhead_ms: f64,
    hrow: &DesktopHorizRow,
    mkey: u64,
    tkey: Option<u64>,
    text_rgb: [f32; 3],
    shadow: DesktopShadow,
    is_shadow: bool,
) {
    let Some(entry) = cache.horiz.get(&mkey) else {
        return;
    };
    let Some(main_slot) = atlas.get(&AtlasKey::DesktopText(mkey)).copied() else {
        return;
    };
    let (pw, ph) = atlas.page_size(main_slot.page_idx);
    let main_mode = if main_slot.is_color_bgra {
        QUAD_MODE_COLOR_BGRA
    } else {
        QUAD_MODE_MONO_A8
    };

    let base_alpha = hrow.alpha.clamp(0.0, 1.0);
    if base_alpha <= 0.005 {
        return;
    }

    let origin_x = resolve_horiz_origin(
        hrow.align,
        hrow.origin_x,
        hrow.avail_w,
        entry.main_width,
        hrow.scroll_x,
        hrow.clip_x,
    );
    let pivot_x = match hrow.align {
        LineAlign::Left => origin_x,
        LineAlign::Center => origin_x + entry.main_width * 0.5,
        LineAlign::Right => origin_x + entry.main_width,
    };
    let pivot_y = hrow.y + entry.main_height * 0.5;
    let base_xform = if (hrow.scale - 1.0).abs() > 0.0005 {
        scale_and_translate_about(hrow.scale, pivot_x, pivot_y, 0.0, 0.0)
    } else {
        Matrix3x2::identity()
    };
    let shadow_dy = if is_shadow { shadow.offset_y } else { 0.0 };
    let row_xform = offset_matrix(base_xform, 0.0, shadow_dy);
    let alpha_mul = if is_shadow { shadow.alpha } else { 1.0 };
    let rgb = if is_shadow { shadow.rgb } else { text_rgb };
    let feather_mode = if hrow.clip_x.is_some() { 2.0 } else { 0.0 };

    let row = &hrow.row;
    if row.is_active
        && row.word_timed
        && !entry.word_geoms.is_empty()
        && entry.word_geoms.len() == row.words.len()
        && let Some(masks) = &entry.word_masks
    {
        let line_offset = ((playhead_ms - entry.line_start_ms) / entry.line_duration_ms)
            .clamp(0.0, 1.0) as f32;
        let lit_a = (base_alpha * alpha_mul).clamp(0.0, 1.0);
        let unlit_a = (hrow.unlit_alpha.clamp(0.0, base_alpha) * alpha_mul).clamp(0.0, 1.0);

        for (wi, geom) in entry.word_geoms.iter().enumerate() {
            if geom.is_whitespace || geom.rects.is_empty() {
                continue;
            }
            let word = &row.words[wi];
            let spec = masks.specs[wi];
            let mask_pos = position_at(&masks.keyframes[wi], line_offset);
            let mask_width = spec.total_aspect() * spec.total_width();
            let band_start_local = mask_pos + spec.left_percent() / 100.0 * mask_width;

            if !word.char_emphasis.is_empty() {
                for ce in &word.char_emphasis {
                    let ckey = (geom.utf16_start + ce.utf16_offset, ce.utf16_len);
                    let Some(ce_entry) = entry.char_entries.get(&ckey) else {
                        continue;
                    };
                    let Some(cslot) =
                        atlas.get(&AtlasKey::DesktopChar(mkey, ckey.0, ckey.1)).copied()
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
                        let char_top = hrow.y + m.top;
                        let char_cx = char_left + m.width * 0.5;
                        let char_cy = char_top + m.height * 0.5;
                        let char_xform = scale_and_translate_about(
                            ce.scale.clamp(0.95, 1.12),
                            char_cx,
                            char_cy,
                            ce.shift_x_em * entry.font_size,
                            ce.lift_em * entry.font_size,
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
                            lit_a,
                            unlit_a,
                        );
                        let (r0, r1) = with_clip_x(
                            mat_row0(total_xform),
                            mat_row1(total_xform),
                            hrow.clip_x,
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
                                xform_row0: r0,
                                xform_row1: r1,
                                sweep,
                                color_mode: [rgb[0], rgb[1], rgb[2], cmode],
                                clip_extra: [-1e6, 1e6, 0.0, feather_mode],
                            },
                        });
                    }
                }
                continue;
            }

            let lift_px = word.lift_em * entry.font_size;
            let word_scale = word.scale.clamp(0.85, 1.35);
            let (word_cx, word_cy) = shared_word_center(&entry.word_geoms, &hrow.row.words, wi);
            let word_xform = if (word_scale - 1.0).abs() > 0.0005 || lift_px.abs() > 0.05 {
                let wx = scale_and_translate_about(
                    word_scale,
                    origin_x + word_cx,
                    hrow.y + word_cy,
                    0.0,
                    lift_px,
                );
                mul_matrix(wx, row_xform)
            } else {
                row_xform
            };
            let (r0, r1) = with_clip_x(mat_row0(word_xform), mat_row1(word_xform), hrow.clip_x);

            for rect in &geom.rects {
                if rect.width <= 0.01 {
                    continue;
                }
                let rect_left = origin_x + rect.left;
                let rect_right = rect_left + rect.width;
                let grad_start_x =
                    rect_left - spec.padding + (band_start_local - rect.offset_in_word);
                let grad_end_x = grad_start_x + spec.fade_width;
                let sweep = make_sweep(
                    grad_start_x,
                    grad_end_x,
                    rect_left,
                    rect_right,
                    lit_a,
                    unlit_a,
                );
                let (ct, cb) = word_rect_vertical_bounds(rect, 0.0, entry.font_size);
                let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
                let lx1 = rect.left + rect.width + if rect.is_line_end { 12.0 } else { 0.0 };
                let uv = main_slot.sub_uv(lx0, ct, lx1, cb, pw, ph);
                quads.push(TaggedQuad {
                    page_idx: Some(main_slot.page_idx),
                    inst: QuadInstance {
                        dst_rect: [origin_x + lx0, hrow.y + ct, lx1 - lx0, cb - ct],
                        uv_rect: uv,
                        xform_row0: r0,
                        xform_row1: r1,
                        sweep,
                        color_mode: [rgb[0], rgb[1], rgb[2], main_mode],
                        clip_extra: [-1e6, 1e6, 0.0, feather_mode],
                    },
                });
            }
        }
    } else {
        let a = (base_alpha * alpha_mul).clamp(0.0, 1.0);
        let (r0, r1) = with_clip_x(mat_row0(row_xform), mat_row1(row_xform), hrow.clip_x);
        quads.push(TaggedQuad {
            page_idx: Some(main_slot.page_idx),
            inst: QuadInstance {
                dst_rect: [
                    origin_x + main_slot.dip_x0,
                    hrow.y + main_slot.dip_y0,
                    main_slot.dip_w,
                    main_slot.dip_h,
                ],
                uv_rect: [main_slot.u0, main_slot.v0, main_slot.du, main_slot.dv],
                xform_row0: r0,
                xform_row1: r1,
                sweep: [0.0, 0.0, a, a],
                color_mode: [rgb[0], rgb[1], rgb[2], main_mode],
                clip_extra: [-1e6, 1e6, 0.0, feather_mode],
            },
        });
    }

    // Optional translation sub-line.
    if let Some(tk) = tkey
        && let (Some(tentry), Some(tslot)) = (
            cache.texts.get(&tk),
            atlas.get(&AtlasKey::DesktopText(tk)).copied(),
        )
    {
        let ta = (hrow.trans_alpha.clamp(0.0, 1.0) * alpha_mul).clamp(0.0, 1.0);
        if ta > 0.005 {
            let t_origin_x = resolve_horiz_origin(
                hrow.align,
                hrow.origin_x,
                hrow.avail_w,
                tentry.width,
                hrow.trans_scroll_x,
                hrow.trans_clip_x,
            );
            let sub_y = hrow.y + entry.main_height + 2.0;
            let t_xform = offset_matrix(Matrix3x2::identity(), 0.0, shadow_dy);
            let (r0, r1) = with_clip_x(mat_row0(t_xform), mat_row1(t_xform), hrow.trans_clip_x);
            let t_feather = if hrow.trans_clip_x.is_some() { 2.0 } else { 0.0 };
            let t_col = if is_shadow {
                shadow.rgb
            } else {
                tint_rgb(text_rgb, [0.96, 0.98, 1.0])
            };
            let t_mode = if tslot.is_color_bgra {
                QUAD_MODE_COLOR_BGRA
            } else {
                QUAD_MODE_MONO_A8
            };
            quads.push(TaggedQuad {
                page_idx: Some(tslot.page_idx),
                inst: QuadInstance {
                    dst_rect: [
                        t_origin_x + tslot.dip_x0,
                        sub_y + tslot.dip_y0,
                        tslot.dip_w,
                        tslot.dip_h,
                    ],
                    uv_rect: [tslot.u0, tslot.v0, tslot.du, tslot.dv],
                    xform_row0: r0,
                    xform_row1: r1,
                    sweep: [0.0, 0.0, ta, ta],
                    color_mode: [t_col[0], t_col[1], t_col[2], t_mode],
                    clip_extra: [-1e6, 1e6, 0.0, t_feather],
                },
            });
        }
    }
}

pub(super) fn emit_desktop_horiz_bloom(
    cache: &DesktopRenderCache,
    atlas: &atlas::RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    playhead_ms: f64,
    hrow: &DesktopHorizRow,
    mkey: u64,
) {
    let Some(entry) = cache.horiz.get(&mkey) else {
        return;
    };
    if !hrow.row.word_timed || entry.word_geoms.len() != hrow.row.words.len() {
        return;
    }
    let Some(masks) = &entry.word_masks else {
        return;
    };
    let Some(main_slot) = atlas.get(&AtlasKey::DesktopText(mkey)).copied() else {
        return;
    };
    let (pw, ph) = atlas.page_size(main_slot.page_idx);
    let main_mode = if main_slot.is_color_bgra {
        QUAD_MODE_COLOR_BGRA
    } else {
        QUAD_MODE_MONO_A8
    };
    let origin_x = resolve_horiz_origin(
        hrow.align,
        hrow.origin_x,
        hrow.avail_w,
        entry.main_width,
        hrow.scroll_x,
        hrow.clip_x,
    );
    let pivot_x = match hrow.align {
        LineAlign::Left => origin_x,
        LineAlign::Center => origin_x + entry.main_width * 0.5,
        LineAlign::Right => origin_x + entry.main_width,
    };
    let pivot_y = hrow.y + entry.main_height * 0.5;
    let row_xform = if (hrow.scale - 1.0).abs() > 0.0005 {
        scale_and_translate_about(hrow.scale, pivot_x, pivot_y, 0.0, 0.0)
    } else {
        Matrix3x2::identity()
    };
    let line_offset =
        ((playhead_ms - entry.line_start_ms) / entry.line_duration_ms).clamp(0.0, 1.0) as f32;
    let feather_mode = if hrow.clip_x.is_some() { 2.0 } else { 0.0 };

    for (wi, geom) in entry.word_geoms.iter().enumerate() {
        let word = &hrow.row.words[wi];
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
                let Some(ce_entry) = entry.char_entries.get(&ckey) else {
                    continue;
                };
                let Some(cslot) =
                    atlas.get(&AtlasKey::DesktopChar(mkey, ckey.0, ckey.1)).copied()
                else {
                    continue;
                };
                let glow_a = (ce.glow_alpha * hrow.alpha * 0.90).clamp(0.0, 1.0);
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
                    let char_top = hrow.y + m.top;
                    let char_xform = scale_and_translate_about(
                        ce.scale.clamp(0.95, 1.12),
                        char_left + m.width * 0.5,
                        char_top + m.height * 0.5,
                        ce.shift_x_em * entry.font_size,
                        ce.lift_em * entry.font_size,
                    );
                    let total_xform = mul_matrix(char_xform, row_xform);
                    let grad_start_x = (origin_x + parent.left) - spec.padding
                        + (band_start_local - parent.offset_in_word);
                    let grad_end_x = grad_start_x + spec.fade_width;
                    let sweep =
                        make_sweep(grad_start_x, grad_end_x, char_left, char_right, glow_a, 0.0);
                    let (r0, r1) =
                        with_clip_x(mat_row0(total_xform), mat_row1(total_xform), hrow.clip_x);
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
                            xform_row0: r0,
                            xform_row1: r1,
                            sweep,
                            color_mode: [1.0, 1.0, 1.0, cmode],
                            clip_extra: [-1e6, 1e6, 0.0, feather_mode],
                        },
                    });
                }
            }
            continue;
        }

        let glow_a = (word.glow_alpha * hrow.alpha * 0.85).clamp(0.0, 1.0);
        if glow_a <= 0.004 {
            continue;
        }
        let lift_px = word.lift_em * entry.font_size;
        let word_scale = word.scale.clamp(0.85, 1.35);
        let (word_cx, word_cy) = shared_word_center(&entry.word_geoms, &hrow.row.words, wi);
        let word_xform = if (word_scale - 1.0).abs() > 0.0005 || lift_px.abs() > 0.05 {
            let wx = scale_and_translate_about(
                word_scale,
                origin_x + word_cx,
                hrow.y + word_cy,
                0.0,
                lift_px,
            );
            mul_matrix(wx, row_xform)
        } else {
            row_xform
        };
        let (r0, r1) = with_clip_x(mat_row0(word_xform), mat_row1(word_xform), hrow.clip_x);
        for rect in &geom.rects {
            if rect.width <= 0.01 {
                continue;
            }
            let rect_left = origin_x + rect.left;
            let rect_right = rect_left + rect.width;
            let grad_start_x =
                rect_left - spec.padding + (band_start_local - rect.offset_in_word);
            let grad_end_x = grad_start_x + spec.fade_width;
            let sweep = make_sweep(grad_start_x, grad_end_x, rect_left, rect_right, glow_a, 0.0);
            let (ct, cb) = word_rect_vertical_bounds(rect, 0.0, entry.font_size);
            let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
            let lx1 = rect.left + rect.width + if rect.is_line_end { 12.0 } else { 0.0 };
            let uv = main_slot.sub_uv(lx0, ct, lx1, cb, pw, ph);
            quads.push(TaggedQuad {
                page_idx: Some(main_slot.page_idx),
                inst: QuadInstance {
                    dst_rect: [origin_x + lx0, hrow.y + ct, lx1 - lx0, cb - ct],
                    uv_rect: uv,
                    xform_row0: r0,
                    xform_row1: r1,
                    sweep,
                    color_mode: [1.0, 1.0, 1.0, main_mode],
                    clip_extra: [-1e6, 1e6, 0.0, feather_mode],
                },
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_desktop_vert_col(
    cache: &DesktopRenderCache,
    atlas: &atlas::RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    col: &DesktopVertCol,
    col_keys: &[u64],
    text_rgb: [f32; 3],
    shadow: DesktopShadow,
    is_shadow: bool,
) {
    let base_alpha = col.alpha.clamp(0.0, 1.0);
    if base_alpha <= 0.005 {
        return;
    }
    let clip_x = Some((col.clip_left, col.clip_right));
    let (clip_top, clip_bot, feather_mode) = if col.overflowing {
        (col.vis_top, col.vis_bottom, 3.0)
    } else {
        (-1e6, 1e6, 0.0)
    };
    let shadow_dy = if is_shadow { shadow.offset_y } else { 0.0 };
    let alpha_mul = if is_shadow { shadow.alpha } else { 1.0 };
    let rgb = if is_shadow { shadow.rgb } else { text_rgb };

    for (tok, &tk) in col.tokens.iter().zip(col_keys.iter()) {
        let ea = tok.edge_alpha.clamp(0.0, 1.0);
        if ea <= 0.005 {
            continue;
        }
        let (Some(entry), Some(slot)) = (
            cache.texts.get(&tk),
            atlas.get(&AtlasKey::DesktopText(tk)).copied(),
        ) else {
            continue;
        };
        let mode = if slot.is_color_bgra {
            QUAD_MODE_COLOR_BGRA
        } else {
            QUAD_MODE_MONO_A8
        };
        let lit_a = (base_alpha * ea * alpha_mul).clamp(0.0, 1.0);
        let unlit_a = (col.unlit_alpha.clamp(0.0, base_alpha) * ea * alpha_mul).clamp(0.0, 1.0);
        if lit_a <= 0.004 && unlit_a <= 0.004 {
            continue;
        }

        let origin_x = col.col_cx - entry.width * 0.5;
        let origin_y = tok.cy - entry.height * 0.5;
        let sc = tok.scale.clamp(0.85, 1.35);

        let (xform, sweep) = if tok.rotated {
            let xf = rot90_cw_scale_about(sc, col.col_cx, tok.cy, 0.0, tok.lift_px * 0.45 + shadow_dy);
            let sw = if tok.word_timed {
                let p = tok.sweep_progress.clamp(0.0, 1.0);
                let fade_w = (entry.height * 0.55).max(6.0);
                let g0 = (origin_x - fade_w) + p * (entry.width + fade_w);
                make_sweep(g0, g0 + fade_w, origin_x, origin_x + entry.width, lit_a, unlit_a)
            } else {
                [0.0, 0.0, lit_a, lit_a]
            };
            (xf, sw)
        } else {
            let xf = scale_and_translate_about(
                sc,
                col.col_cx,
                tok.cy,
                0.0,
                tok.lift_px * 0.55 + shadow_dy,
            );
            let sw = if tok.word_timed {
                let p = tok.sweep_progress.clamp(0.0, 1.0);
                if p >= 0.999 {
                    [0.0, 0.0, lit_a, lit_a]
                } else if p <= 0.001 {
                    [0.0, 0.0, unlit_a, unlit_a]
                } else {
                    let fade_h = (entry.height * 0.48).max(4.0);
                    let g0 = (origin_y - fade_h) + p * (entry.height + fade_h);
                    [g0, -1.0 / fade_h, lit_a, unlit_a]
                }
            } else {
                [0.0, 0.0, lit_a, lit_a]
            };
            (xf, sw)
        };

        let (r0, r1) = with_clip_x(mat_row0(xform), mat_row1(xform), clip_x);
        quads.push(TaggedQuad {
            page_idx: Some(slot.page_idx),
            inst: QuadInstance {
                dst_rect: [
                    origin_x + slot.dip_x0,
                    origin_y + slot.dip_y0,
                    slot.dip_w,
                    slot.dip_h,
                ],
                uv_rect: [slot.u0, slot.v0, slot.du, slot.dv],
                xform_row0: r0,
                xform_row1: r1,
                sweep,
                color_mode: [rgb[0], rgb[1], rgb[2], mode],
                clip_extra: [clip_top, clip_bot, 0.0, feather_mode],
            },
        });
    }
}

pub(super) fn emit_desktop_vert_bloom(
    cache: &DesktopRenderCache,
    atlas: &atlas::RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    col: &DesktopVertCol,
    col_keys: &[u64],
) {
    let clip_x = Some((col.clip_left, col.clip_right));
    let (clip_top, clip_bot, feather_mode) = if col.overflowing {
        (col.vis_top, col.vis_bottom, 3.0)
    } else {
        (-1e6, 1e6, 0.0)
    };
    for (tok, &tk) in col.tokens.iter().zip(col_keys.iter()) {
        let glow_a = (tok.glow_alpha * col.alpha * tok.edge_alpha * 0.90).clamp(0.0, 1.0);
        if glow_a <= 0.005 {
            continue;
        }
        let (Some(entry), Some(slot)) = (
            cache.texts.get(&tk),
            atlas.get(&AtlasKey::DesktopText(tk)).copied(),
        ) else {
            continue;
        };
        let mode = if slot.is_color_bgra {
            QUAD_MODE_COLOR_BGRA
        } else {
            QUAD_MODE_MONO_A8
        };
        let origin_x = col.col_cx - entry.width * 0.5;
        let origin_y = tok.cy - entry.height * 0.5;
        let sc = tok.scale.clamp(0.85, 1.35);
        let xform = if tok.rotated {
            rot90_cw_scale_about(sc, col.col_cx, tok.cy, 0.0, tok.lift_px * 0.45)
        } else {
            scale_and_translate_about(sc, col.col_cx, tok.cy, 0.0, tok.lift_px * 0.55)
        };
        let (r0, r1) = with_clip_x(mat_row0(xform), mat_row1(xform), clip_x);
        quads.push(TaggedQuad {
            page_idx: Some(slot.page_idx),
            inst: QuadInstance {
                dst_rect: [
                    origin_x + slot.dip_x0,
                    origin_y + slot.dip_y0,
                    slot.dip_w,
                    slot.dip_h,
                ],
                uv_rect: [slot.u0, slot.v0, slot.du, slot.dv],
                xform_row0: r0,
                xform_row1: r1,
                sweep: [0.0, 0.0, glow_a, glow_a],
                color_mode: [1.0, 1.0, 1.0, mode],
                clip_extra: [clip_top, clip_bot, 0.0, feather_mode],
            },
        });
    }
}

pub(super) fn emit_desktop_interlude(
    quads: &mut Vec<TaggedQuad>,
    inter: &DesktopInterlude,
    text_rgb: [f32; 3],
    shadow: DesktopShadow,
    is_shadow: bool,
) {
    let r = inter.dot_d * 0.5;
    if r <= 0.25 || inter.opacity <= 0.01 {
        return;
    }
    let span = inter.dot_d * 3.0 + inter.dot_g * 2.0;
    let rgb = if is_shadow { shadow.rgb } else { text_rgb };
    let alpha_mul = if is_shadow { shadow.alpha } else { 1.0 };
    let shadow_dy = if is_shadow { shadow.offset_y } else { 0.0 };

    for (di, &dot_a) in inter.dot_opacities.iter().enumerate() {
        let a = (dot_a * inter.opacity * alpha_mul).clamp(0.0, 1.0);
        if a <= 0.008 {
            continue;
        }
        let step = r + di as f32 * (inter.dot_d + inter.dot_g) - span * 0.5;
        let (cx, cy) = if inter.vertical {
            (inter.cx, inter.cy + step + shadow_dy)
        } else {
            (inter.cx + step, inter.cy + shadow_dy)
        };
        quads.push(TaggedQuad {
            page_idx: None,
            inst: QuadInstance {
                dst_rect: [cx - r, cy - r, inter.dot_d, inter.dot_d],
                uv_rect: [0.0; 4],
                xform_row0: [1.0, 0.0, 0.0, 0.0],
                xform_row1: [0.0, 1.0, 0.0, 0.0],
                sweep: [0.0, 0.0, a, a],
                color_mode: [rgb[0], rgb[1], rgb[2], QUAD_MODE_CIRCLE_DOT],
                clip_extra: [-1e6, 1e6, 0.0, 0.0],
            },
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_desktop_fallback(
    cache: &DesktopRenderCache,
    atlas: &atlas::RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    fb: &DesktopFallback,
    fk: u64,
    text_rgb: [f32; 3],
    shadow: DesktopShadow,
    is_shadow: bool,
) {
    let (Some(entry), Some(slot)) = (
        cache.texts.get(&fk),
        atlas.get(&AtlasKey::DesktopText(fk)).copied(),
    ) else {
        return;
    };
    let a = (fb.alpha * if is_shadow { shadow.alpha } else { 1.0 }).clamp(0.0, 1.0);
    if a <= 0.005 {
        return;
    }
    let rgb = if is_shadow { shadow.rgb } else { text_rgb };
    let mode = if slot.is_color_bgra {
        QUAD_MODE_COLOR_BGRA
    } else {
        QUAD_MODE_MONO_A8
    };
    let x = fb.cx - entry.width * 0.5;
    let y = fb.cy - entry.height * 0.5 + if is_shadow { shadow.offset_y } else { 0.0 };
    quads.push(TaggedQuad {
        page_idx: Some(slot.page_idx),
        inst: QuadInstance {
            dst_rect: [x + slot.dip_x0, y + slot.dip_y0, slot.dip_w, slot.dip_h],
            uv_rect: [slot.u0, slot.v0, slot.du, slot.dv],
            xform_row0: [1.0, 0.0, 0.0, 0.0],
            xform_row1: [0.0, 1.0, 0.0, 0.0],
            sweep: [0.0, 0.0, a, a],
            color_mode: [rgb[0], rgb[1], rgb[2], mode],
            clip_extra: [-1e6, 1e6, 0.0, 0.0],
        },
    });
}
