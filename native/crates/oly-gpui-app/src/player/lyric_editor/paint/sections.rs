use super::EditorLayout;
use super::super::*;
use crate::player::icons::{self, Icon};
use crate::player::lyric_editor::model::EditorRow;

fn role_color(role: EditorRole) -> u32 {
    match role {
        EditorRole::Lead => 0x2563eb,
        EditorRole::Duet => 0x059669,
        EditorRole::Harmony => 0x7c3aed,
    }
}

fn draw_btn(
    window: &mut Window,
    hovered_hit: Option<Hit>,
    r: Box4,
    label: &str,
    hit: Hit,
    accent: Option<u32>,
    enabled: bool,
    fs: f32,
) {
    let hov = hovered_hit == Some(hit) && enabled;
    let (bg, alpha) = if let Some(c) = accent {
        (c, if hov { 0.94 } else { 0.80 })
    } else if hov {
        (0xffffff, 0.16)
    } else {
        (0xffffff, 0.08)
    };
    draw_rect(window, r, 6.0, bg, alpha);
    let txt_a = if !enabled {
        0.35
    } else if accent.is_some() {
        1.0
    } else {
        0.90
    };
    draw_label_centered(window, r, label, fs, 0xffffff, txt_a, accent.is_some());
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_editor(
    window: &mut Window,
    cx: &mut App,
    l: &EditorLayout,
    play: &EditorPlayState,
    rows_snap: &[EditorRow],
    selected_row: usize,
    selected_word: Option<usize>,
    hovered_hit: Option<Hit>,
    can_undo: bool,
    can_redo: bool,
    dirty: bool,
    active_field: Option<ActiveField>,
    f_text: &TextFieldState,
    f_trans: &TextFieldState,
    f_roma: &TextFieldState,
    f_word: &TextFieldState,
    caret_blink: bool,
    nle_scroll_ms: f64,
    nle_px_per_sec: f32,
    nle_snap: bool,
    nle_follow: bool,
    clip_rects: &[(usize, Box4)],
    detail_span: (i64, i64),
    word_rects: &[(usize, Box4)],
    seam_xs: &[(usize, f32)],
    stage_scroll_y: f32,
    total_stage_h: f32,
    status_msg: &str,
    title_label: &str,
) {
    // 1. Base surfaces (Apple Pro App neutral obsidian graphite scale)
    draw_rect(window, Box4::new(0.0, 0.0, l.vw, l.vh), 0.0, 0x161618, 1.0);
    draw_rect(window, l.insp_rect, 0.0, 0x1c1c1f, 1.0);
    draw_rect(window, l.stage_rect, 0.0, 0x131315, 1.0);
    draw_rect(window, l.nle_rect, 0.0, 0x19191c, 1.0);

    paint_stage(
        window,
        l,
        play,
        rows_snap,
        selected_row,
        hovered_hit,
        f_text,
        caret_blink,
        stage_scroll_y,
        total_stage_h,
    );
    paint_inspector(
        window,
        l,
        rows_snap,
        selected_row,
        selected_word,
        hovered_hit,
        active_field,
        f_text,
        f_trans,
        f_roma,
        f_word,
        caret_blink,
    );
    paint_nle(
        window,
        l,
        play,
        rows_snap,
        selected_row,
        selected_word,
        hovered_hit,
        nle_scroll_ms,
        nle_px_per_sec,
        nle_snap,
        nle_follow,
        clip_rects,
        title_label,
    );
    paint_detail_strip(
        window,
        l,
        play,
        rows_snap,
        selected_row,
        selected_word,
        hovered_hit,
        detail_span,
        word_rects,
        seam_xs,
    );
    paint_chrome(
        window,
        cx,
        l,
        play,
        rows_snap,
        hovered_hit,
        can_undo,
        can_redo,
        dirty,
        status_msg,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_stage(
    window: &mut Window,
    l: &EditorLayout,
    play: &EditorPlayState,
    rows_snap: &[EditorRow],
    selected_row: usize,
    hovered_hit: Option<Hit>,
    f_text: &TextFieldState,
    caret_blink: bool,
    stage_scroll_y: f32,
    total_stage_h: f32,
) {
    window.with_content_mask(Some(content_mask(l.stage_rect)), |window| {
        let play_ms = play.position_ms as i64;
        for (i, card, inline_box) in &l.visible_stage_rows {
            let Some(row) = rows_snap.get(*i) else {
                continue;
            };
            let is_sel = *i == selected_row;
            let is_hov = hovered_hit == Some(Hit::StageRow(*i));
            let is_playing = play_ms >= row.start_ms && play_ms <= row.end_ms;

            if is_sel {
                draw_rect(window, *card, 12.0, role_color(row.role), 0.18);
                draw_border(window, *card, 12.0, 0xffffff, 0.28, 1.25);
            } else if is_hov {
                draw_rect(window, *card, 12.0, 0xffffff, 0.06);
                draw_border(window, *card, 12.0, 0xffffff, 0.10, 1.0);
            }
            if row.is_bg() {
                draw_rect(
                    window,
                    Box4::new(card.x - 12.0, card.y + 8.0, 2.5, card.h - 16.0),
                    1.5,
                    0xa78bfa,
                    0.55,
                );
            }
            if is_playing {
                draw_rect(
                    window,
                    Box4::new(card.x - 10.0, card.y + card.h * 0.5 - 3.0, 6.0, 6.0),
                    3.0,
                    0x60a5fa,
                    0.95,
                );
            }

            if let Some(ib) = inline_box {
                chrome::paint_glass_input_selectable(
                    window,
                    *ib,
                    "输入原歌词（Enter 完成）",
                    &f_text.text,
                    false,
                    true,
                    caret_blink,
                    f_text.caret(),
                    f_text.selection(),
                    0x0a84ff,
                    1.0,
                );
            } else {
                let main_fs = if row.is_bg() { 14.5 } else { 19.0 };
                let main_alpha = if is_sel || is_playing {
                    0.98
                } else if row.is_bg() {
                    0.68
                } else {
                    0.78
                };
                let txt = if row.text.trim().is_empty() {
                    "(空行 · 双击输入)"
                } else {
                    row.text.trim()
                };
                let txt_w = (card.w - 96.0).max(80.0);
                if row.is_duet() {
                    draw_label_right(
                        window,
                        card.right() - 14.0,
                        card.y + 10.0,
                        txt_w,
                        txt,
                        main_fs,
                        0xffffff,
                        main_alpha,
                        is_sel || is_playing,
                    );
                } else {
                    draw_label(
                        window,
                        card.x + 14.0,
                        card.y + 10.0,
                        txt_w,
                        txt,
                        main_fs,
                        0xffffff,
                        main_alpha,
                        is_sel || is_playing,
                    );
                }
            }

            if !row.trans.trim().is_empty() {
                let ty = card.y + if row.is_bg() { 30.0 } else { 38.0 };
                let tw = (card.w - 96.0).max(80.0);
                let alpha = if is_sel { 0.92 } else { 0.65 };
                if row.is_duet() {
                    draw_label_right(
                        window,
                        card.right() - 14.0,
                        ty,
                        tw,
                        row.trans.trim(),
                        12.0,
                        0x9ca3af,
                        alpha,
                        false,
                    );
                } else {
                    draw_label(
                        window,
                        card.x + 14.0,
                        ty,
                        tw,
                        row.trans.trim(),
                        12.0,
                        0x9ca3af,
                        alpha,
                        false,
                    );
                }
            }

            let badge_col = match row.role {
                EditorRole::Lead => 0x3b82f6,
                EditorRole::Duet => 0x10b981,
                EditorRole::Harmony => 0x8b5cf6,
            };
            let meta_x = if row.is_duet() {
                card.x + 10.0
            } else {
                card.right() - 78.0
            };
            let badge_r = Box4::new(meta_x, card.y + 10.0, 18.0, 16.0);
            draw_rect(window, badge_r, 4.0, badge_col, 0.82);
            draw_label_centered(
                window,
                badge_r,
                row.role.short_badge(),
                10.0,
                0xffffff,
                1.0,
                true,
            );
            draw_label(
                window,
                badge_r.right() + 4.0,
                card.y + 11.0,
                54.0,
                &fmt_ruler_short(row.start_ms),
                10.5,
                0x9ca3af,
                0.80,
                false,
            );
            if !row.words.is_empty() {
                let wc = format!("{}词", row.words.len());
                draw_label(window, meta_x, card.y + 30.0, 60.0, &wc, 10.0, 0x60a5fa, 0.78, false);
            }
        }

        if let Some((b_lead, b_bg, b_del)) = l.float_actions {
            let bar_bg = Box4::new(
                b_lead.x - 4.0,
                b_lead.y - 3.0,
                (b_del.right() - b_lead.x) + 8.0,
                28.0,
            );
            draw_rect(window, bar_bg, 8.0, 0x1a1e2a, 0.95);
            draw_border(window, bar_bg, 8.0, 0xffffff, 0.14, 1.0);
            draw_btn(window, hovered_hit, b_lead, "+ 主句", Hit::InsertLead, None, true, 11.0);
            draw_btn(
                window,
                hovered_hit,
                b_bg,
                "+ 和声",
                Hit::InsertHarmony,
                Some(0x6d28d9),
                !rows_snap.is_empty(),
                11.0,
            );
            draw_btn(
                window,
                hovered_hit,
                b_del,
                "删除",
                Hit::DeleteRow,
                Some(0x991b1b),
                !rows_snap.is_empty(),
                11.0,
            );
        }

        if total_stage_h > l.stage_rect.h + 1.0 {
            let max_s = (total_stage_h - l.stage_rect.h).max(1.0);
            let th = ((l.stage_rect.h / total_stage_h) * l.stage_rect.h)
                .clamp(32.0, l.stage_rect.h - 16.0);
            let frac = (stage_scroll_y / max_s).clamp(0.0, 1.0);
            let ty = l.stage_rect.y + 6.0 + frac * (l.stage_rect.h - th - 12.0);
            draw_rect(
                window,
                Box4::new(l.stage_rect.right() - 7.0, ty, 3.5, th),
                2.0,
                0xffffff,
                0.22,
            );
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_inspector(
    window: &mut Window,
    l: &EditorLayout,
    rows_snap: &[EditorRow],
    selected_row: usize,
    selected_word: Option<usize>,
    hovered_hit: Option<Hit>,
    active_field: Option<ActiveField>,
    f_text: &TextFieldState,
    f_trans: &TextFieldState,
    f_roma: &TextFieldState,
    f_word: &TextFieldState,
    caret_blink: bool,
) {
    window.with_content_mask(Some(content_mask(l.insp_rect)), |window| {
        draw_label(
            window,
            l.ix,
            l.b_role_lead.y + 4.0,
            42.0,
            "角色",
            11.5,
            0x9ca3af,
            0.92,
            false,
        );
        let Some(row) = rows_snap.get(selected_row) else {
            return;
        };
        draw_btn(
            window,
            hovered_hit,
            l.b_role_lead,
            EditorRole::Lead.label(),
            Hit::Role(EditorRole::Lead),
            (row.role == EditorRole::Lead).then_some(0x2563eb),
            true,
            11.5,
        );
        draw_btn(
            window,
            hovered_hit,
            l.b_role_duet,
            EditorRole::Duet.label(),
            Hit::Role(EditorRole::Duet),
            (row.role == EditorRole::Duet).then_some(0x059669),
            true,
            11.5,
        );
        draw_btn(
            window,
            hovered_hit,
            l.b_role_bg,
            EditorRole::Harmony.label(),
            Hit::Role(EditorRole::Harmony),
            (row.role == EditorRole::Harmony).then_some(0x7c3aed),
            true,
            11.5,
        );

        draw_label(window, l.ix, l.b_s_m100.y + 4.0, 36.0, "开始", 11.5, 0x9ca3af, 0.92, false);
        draw_btn(window, hovered_hit, l.b_s_m100, "-100", Hit::StartNudge(-100), None, true, 11.0);
        draw_btn(window, hovered_hit, l.b_s_m20, "-20", Hit::StartNudge(-20), None, true, 11.0);
        draw_label(
            window,
            l.s_val_x + 2.0,
            l.b_s_m100.y + 3.0,
            74.0,
            &fmt_ms(row.start_ms),
            12.0,
            0xffffff,
            0.96,
            true,
        );
        draw_btn(window, hovered_hit, l.b_s_now, "当前", Hit::StartSetNow, None, true, 11.0);
        draw_btn(window, hovered_hit, l.b_s_p20, "+20", Hit::StartNudge(20), None, true, 11.0);
        draw_btn(window, hovered_hit, l.b_s_p100, "+100", Hit::StartNudge(100), None, true, 11.0);

        draw_label(window, l.ix, l.b_e_m100.y + 4.0, 36.0, "结束", 11.5, 0x9ca3af, 0.92, false);
        draw_btn(window, hovered_hit, l.b_e_m100, "-100", Hit::EndNudge(-100), None, true, 11.0);
        draw_btn(window, hovered_hit, l.b_e_m20, "-20", Hit::EndNudge(-20), None, true, 11.0);
        draw_label(
            window,
            l.e_val_x + 2.0,
            l.b_e_m100.y + 3.0,
            74.0,
            &fmt_ms(row.end_ms),
            12.0,
            0xffffff,
            0.96,
            true,
        );
        draw_btn(window, hovered_hit, l.b_e_now, "当前", Hit::EndSetNow, None, true, 11.0);
        draw_btn(window, hovered_hit, l.b_e_p20, "+20", Hit::EndNudge(20), None, true, 11.0);
        draw_btn(window, hovered_hit, l.b_e_p100, "+100", Hit::EndNudge(100), None, true, 11.0);

        for (label, rect, placeholder, field, af) in [
            ("原文", l.r_field_text, "输入原歌词文本", f_text, ActiveField::RowText),
            ("译文", l.r_field_trans, "输入翻译（可选）", f_trans, ActiveField::RowTrans),
            ("音译", l.r_field_roma, "输入罗马音/注音（可选）", f_roma, ActiveField::RowRoma),
            ("词块", l.word_field_r, "选中词", f_word, ActiveField::WordText),
        ] {
            draw_label(window, l.ix, rect.y + 6.0, 36.0, label, 11.5, 0x9ca3af, 0.92, false);
            chrome::paint_glass_input_selectable(
                window,
                rect,
                placeholder,
                &field.text,
                false,
                active_field == Some(af),
                caret_blink,
                field.caret(),
                field.selection(),
                0x0a84ff,
                1.0,
            );
        }

        let has_w = selected_word.is_some() && !row.words.is_empty();
        let can_merge = selected_word.is_some_and(|wi| wi + 1 < row.words.len());
        draw_btn(window, hovered_hit, l.b_w_split, "拆分", Hit::WordSplit, None, has_w, 11.0);
        draw_btn(
            window,
            hovered_hit,
            l.b_w_merge,
            "合并下词",
            Hit::WordMerge,
            None,
            can_merge,
            11.0,
        );
        draw_btn(
            window,
            hovered_hit,
            l.b_auto_split,
            "按语种拆词",
            Hit::AutoSplit,
            Some(0x1d4ed8),
            !row.text.trim().is_empty(),
            11.0,
        );
        draw_btn(
            window,
            hovered_hit,
            l.b_w_sno,
            "词起=当前",
            Hit::WordStartNow,
            None,
            has_w,
            11.0,
        );
        draw_btn(
            window,
            hovered_hit,
            l.b_w_eno,
            "词止=当前",
            Hit::WordEndNow,
            None,
            has_w,
            11.0,
        );
        draw_btn(window, hovered_hit, l.b_ins_lead_insp, "+ 主句", Hit::InsertLead, None, true, 11.0);
        draw_btn(
            window,
            hovered_hit,
            l.b_ins_bg_insp,
            "+ 和声",
            Hit::InsertHarmony,
            Some(0x6d28d9),
            !rows_snap.is_empty(),
            11.0,
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_nle(
    window: &mut Window,
    l: &EditorLayout,
    play: &EditorPlayState,
    rows_snap: &[EditorRow],
    selected_row: usize,
    selected_word: Option<usize>,
    hovered_hit: Option<Hit>,
    nle_scroll_ms: f64,
    nle_px_per_sec: f32,
    nle_snap: bool,
    nle_follow: bool,
    clip_rects: &[(usize, Box4)],
    title_label: &str,
) {
    draw_rect(
        window,
        Box4::new(0.0, l.nle_y, l.vw, l.nle_bar_h),
        0.0,
        0x181c26,
        1.0,
    );
    draw_label(
        window,
        12.0,
        l.nle_tb_y + 2.0,
        260.0,
        &format!("全曲时间轴 · {title_label}"),
        11.5,
        0xd1d5db,
        0.92,
        true,
    );
    if let Some(row) = rows_snap.get(selected_row) {
        let info = if let Some(w) = selected_word.and_then(|wi| row.words.get(wi)) {
            format!(
                "选中句 {:.2}s  |  选中词「{}」{} ~ {} ({}ms)",
                (row.end_ms - row.start_ms) as f64 / 1000.0,
                w.text.trim(),
                fmt_ms(w.start_ms),
                fmt_ms(w.end_ms),
                (w.end_ms - w.start_ms).max(0)
            )
        } else {
            format!(
                "选中句 {} ~ {} ({:.2}s)",
                fmt_ms(row.start_ms),
                fmt_ms(row.end_ms),
                (row.end_ms - row.start_ms) as f64 / 1000.0
            )
        };
        draw_label(
            window,
            280.0,
            l.nle_tb_y + 2.0,
            (l.vw - 560.0).max(120.0),
            &info,
            11.0,
            0x60a5fa,
            0.9,
            false,
        );
    }
    draw_btn(window, hovered_hit, l.b_zoom_out, "-", Hit::NleZoomOut, None, true, 12.0);
    draw_label_centered(
        window,
        Box4::new(l.b_zoom_out.right(), l.nle_tb_y, 58.0, 20.0),
        &format!("{}px/s", nle_px_per_sec.round() as i32),
        10.5,
        0x9ca3af,
        0.9,
        false,
    );
    draw_btn(window, hovered_hit, l.b_zoom_in, "+", Hit::NleZoomIn, None, true, 12.0);
    draw_btn(
        window,
        hovered_hit,
        l.b_snap,
        if nle_snap { "🧲 磁吸" } else { "磁吸 关" },
        Hit::NleSnapToggle,
        nle_snap.then_some(0x2563eb),
        true,
        10.5,
    );
    draw_btn(
        window,
        hovered_hit,
        l.b_follow,
        if nle_follow { "跟随 开" } else { "跟随 关" },
        Hit::NleFollowToggle,
        nle_follow.then_some(0x059669),
        true,
        10.5,
    );

    draw_rect(
        window,
        Box4::new(0.0, l.ruler_y, NLE_TRACK_LABEL_W, l.nle_h - l.nle_bar_h),
        0.0,
        0x1d1d21,
        1.0,
    );
    draw_label_centered(
        window,
        Box4::new(0.0, l.lead_track_y, NLE_TRACK_LABEL_W, l.lead_track_h),
        "主唱 / 对唱",
        10.5,
        0x93c5fd,
        0.92,
        true,
    );
    draw_label_centered(
        window,
        Box4::new(0.0, l.bg_track_y, NLE_TRACK_LABEL_W, l.bg_track_h),
        "和声轨",
        10.5,
        0xc4b5fd,
        0.92,
        true,
    );
    draw_label_centered(
        window,
        Box4::new(0.0, l.detail_rect.y, NLE_TRACK_LABEL_W, l.detail_rect.h),
        "逐字精修",
        10.5,
        0x9ca3af,
        0.92,
        true,
    );

    let nle_body_clip = Box4::new(
        l.nle_track_x,
        l.ruler_y,
        l.nle_track_w,
        (l.bg_track_y + l.bg_track_h) - l.ruler_y + 2.0,
    );
    draw_rect(window, l.nle_ruler_rect, 0.0, 0x151518, 1.0);
    draw_rect(
        window,
        Box4::new(l.nle_track_x, l.lead_track_y, l.nle_track_w, l.lead_track_h),
        4.0,
        0x121215,
        1.0,
    );
    draw_rect(
        window,
        Box4::new(l.nle_track_x, l.bg_track_y, l.nle_track_w, l.bg_track_h),
        4.0,
        0x121215,
        1.0,
    );

    window.with_content_mask(Some(content_mask(nle_body_clip)), |window| {
        let step_ms = choose_ruler_step_ms(nle_px_per_sec);
        let minor_ms = (step_ms / 5).max(50);
        let first_minor = ((nle_scroll_ms as i64) / minor_ms) * minor_ms;
        let end_ms = (nle_scroll_ms + l.visible_ms + step_ms as f64) as i64;
        let mut t = first_minor;
        while t <= end_ms {
            let tx = l.nle_track_x
                + (((t as f64 - nle_scroll_ms) / 1000.0) * nle_px_per_sec as f64) as f32;
            if t % step_ms == 0 {
                draw_rect(
                    window,
                    Box4::new(tx, l.ruler_y + 6.0, 1.0, l.ruler_h - 6.0),
                    0.0,
                    0xffffff,
                    0.24,
                );
                draw_rect(
                    window,
                    Box4::new(tx, l.lead_track_y, 1.0, (l.bg_track_y + l.bg_track_h) - l.lead_track_y),
                    0.0,
                    0xffffff,
                    0.05,
                );
                if tx + 46.0 <= l.nle_ruler_rect.right() {
                    draw_label(
                        window,
                        tx + 3.0,
                        l.ruler_y + 2.0,
                        56.0,
                        &fmt_ruler_short(t),
                        10.0,
                        0x9ca3af,
                        0.9,
                        false,
                    );
                }
            } else {
                draw_rect(window, Box4::new(tx, l.ruler_y + 15.0, 1.0, 7.0), 0.0, 0xffffff, 0.12);
            }
            t += minor_ms;
        }

        let paint_clip = |window: &mut Window, ci: usize, cr: Box4| {
            let Some(row) = rows_snap.get(ci) else {
                return;
            };
            let is_sel = ci == selected_row;
            let is_hov = hovered_hit == Some(Hit::NleClip(ci));
            let col = role_color(row.role);
            draw_rect(
                window,
                cr,
                5.0,
                col,
                if is_sel {
                    0.80
                } else if is_hov {
                    0.56
                } else {
                    0.38
                },
            );
            draw_border(
                window,
                cr,
                5.0,
                if is_sel { 0xffffff } else { col },
                if is_sel { 0.95 } else { 0.72 },
                if is_sel { 1.5 } else { 1.0 },
            );
            if cr.w >= 18.0 {
                let ha = if is_sel { 0.90 } else { 0.40 };
                draw_rect(window, Box4::new(cr.x + 2.5, cr.y + 6.0, 2.0, cr.h - 12.0), 1.0, 0xffffff, ha);
                draw_rect(
                    window,
                    Box4::new(cr.right() - 4.5, cr.y + 6.0, 2.0, cr.h - 12.0),
                    1.0,
                    0xffffff,
                    ha,
                );
            }
            if cr.w >= 34.0 {
                let lbl = if row.text.trim().is_empty() {
                    "(空)"
                } else {
                    row.text.trim()
                };
                draw_label(
                    window,
                    cr.x + 8.0,
                    cr.y + (cr.h - 13.0) * 0.5 - 1.0,
                    (cr.w - 16.0).max(12.0),
                    lbl,
                    11.0,
                    0xffffff,
                    0.96,
                    is_sel,
                );
            }
        };
        for (ci, cr) in clip_rects {
            if *ci != selected_row {
                paint_clip(window, *ci, *cr);
            }
        }
        if let Some((_, cr)) = clip_rects.iter().find(|(i, _)| *i == selected_row) {
            paint_clip(window, selected_row, *cr);
        }

        let ph_x = l.nle_track_x
            + (((play.position_ms - nle_scroll_ms) / 1000.0) * nle_px_per_sec as f64) as f32;
        if ph_x >= l.nle_track_x - 4.0 && ph_x <= l.nle_track_x + l.nle_track_w + 4.0 {
            draw_rect(window, Box4::new(ph_x - 4.5, l.ruler_y + 1.0, 9.0, 8.0), 2.0, 0xffffff, 0.95);
            draw_rect(
                window,
                Box4::new(ph_x - 0.8, l.ruler_y + 8.0, 1.6, nle_body_clip.h - 8.0),
                0.0,
                0xff453a,
                0.95,
            );
        }
    });

    draw_rect(window, l.hscroll_rect, 4.0, 0xffffff, 0.06);
    let thumb_frac = (l.visible_ms / l.song_ms).clamp(0.06, 1.0) as f32;
    let thumb_w = (l.hscroll_rect.w * thumb_frac).max(28.0);
    let scroll_frac = if l.max_nle_scroll > 0.0 {
        (nle_scroll_ms / l.max_nle_scroll).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let thumb_x = l.hscroll_rect.x + scroll_frac * (l.hscroll_rect.w - thumb_w);
    draw_rect(
        window,
        Box4::new(thumb_x, l.hscroll_rect.y + 1.0, thumb_w, l.hscroll_rect.h - 2.0),
        3.0,
        0xffffff,
        0.28,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_detail_strip(
    window: &mut Window,
    l: &EditorLayout,
    play: &EditorPlayState,
    rows_snap: &[EditorRow],
    selected_row: usize,
    selected_word: Option<usize>,
    hovered_hit: Option<Hit>,
    detail_span: (i64, i64),
    word_rects: &[(usize, Box4)],
    seam_xs: &[(usize, f32)],
) {
    draw_rect(window, l.detail_rect, 8.0, 0x0c0f16, 1.0);
    window.with_content_mask(Some(content_mask(l.detail_clip)), |window| {
        let Some(row) = rows_snap.get(selected_row) else {
            return;
        };
        let (t0, t1) = detail_span;
        let span = (t1 - t0).max(1) as f32;
        let inner_x = l.detail_rect.x + 10.0;
        let inner_w = (l.detail_rect.w - 20.0).max(80.0);

        let (major_step, minor_step) = choose_detail_ruler_step_ms(span, inner_w);
        let mut t = (t0 / minor_step) * minor_step;
        let mut last_label_right = f32::NEG_INFINITY;
        while t <= t1 {
            if t >= t0 {
                let tx = inner_x + ((t - t0) as f32 / span) * inner_w;
                let is_major = t % major_step == 0;
                draw_rect(
                    window,
                    Box4::new(
                        tx,
                        l.detail_rect.y + if is_major { 16.0 } else { 19.0 },
                        1.0,
                        l.detail_rect.h - 20.0,
                    ),
                    0.0,
                    0xffffff,
                    if is_major { 0.08 } else { 0.035 },
                );
                if is_major {
                    let lx_t = (tx - 26.0).clamp(l.detail_rect.x + 4.0, l.detail_rect.right() - 60.0);
                    if lx_t >= last_label_right + 8.0 {
                        draw_label(
                            window,
                            lx_t,
                            l.detail_rect.y + 3.0,
                            58.0,
                            &fmt_ms(t),
                            9.5,
                            0x6b7280,
                            0.9,
                            false,
                        );
                        last_label_right = lx_t + 58.0;
                    }
                }
            }
            t += minor_step;
        }

        if row.words.is_empty() {
            draw_label_centered(
                window,
                l.detail_rect,
                "当前句为逐行歌词 · 点击左上「按语种拆词」即可在此细化每个字/词的 10ms~100ms 时长",
                12.0,
                0x9ca3af,
                0.85,
                false,
            );
        } else {
            let base_col = role_color(row.role);
            let paint_w = |window: &mut Window, wi: usize, wr: Box4| {
                let Some(w) = row.words.get(wi) else {
                    return;
                };
                let sel_w = selected_word == Some(wi);
                let hov_w = hovered_hit == Some(Hit::DetailWord(wi));
                draw_rect(
                    window,
                    wr,
                    5.0,
                    base_col,
                    if sel_w {
                        0.80
                    } else if hov_w {
                        0.52
                    } else {
                        0.34
                    },
                );
                draw_border(
                    window,
                    wr,
                    5.0,
                    if sel_w { 0xffffff } else { base_col },
                    if sel_w { 0.94 } else { 0.68 },
                    if sel_w { 1.5 } else { 1.0 },
                );
                let disp = w.text.trim();
                let txt = if disp.is_empty() { "␣" } else { disp };
                if wr.w >= 28.0 {
                    draw_label_centered(
                        window,
                        Box4::new(wr.x + 3.0, wr.y + 4.0, (wr.w - 6.0).max(8.0), 22.0),
                        txt,
                        12.5,
                        0xffffff,
                        0.98,
                        sel_w,
                    );
                    let ms_lbl = format!("{}ms", (w.end_ms - w.start_ms).max(0));
                    draw_label_centered(
                        window,
                        Box4::new(wr.x + 2.0, wr.y + 28.0, (wr.w - 4.0).max(8.0), 16.0),
                        &ms_lbl,
                        9.5,
                        0xd1d5db,
                        0.85,
                        false,
                    );
                } else {
                    draw_label_centered(
                        window,
                        Box4::new(wr.x + 1.0, wr.y + 12.0, (wr.w - 2.0).max(6.0), 22.0),
                        txt,
                        10.5,
                        0xffffff,
                        0.95,
                        sel_w,
                    );
                }
            };
            for (wi, wr) in word_rects {
                if selected_word != Some(*wi) {
                    paint_w(window, *wi, *wr);
                }
            }
            if let Some(sw) = selected_word {
                if let Some((_, wr)) = word_rects.iter().find(|(i, _)| *i == sw) {
                    paint_w(window, sw, *wr);
                }
            }
            for (left_wi, sx) in seam_xs {
                if hovered_hit == Some(Hit::DetailSeam(*left_wi)) {
                    draw_rect(
                        window,
                        Box4::new(*sx - 1.5, l.detail_rect.y + 20.0, 3.0, l.detail_rect.h - 24.0),
                        1.5,
                        0x38bdf8,
                        0.95,
                    );
                }
            }
        }

        let ph_ms = play.position_ms as f32;
        if ph_ms >= t0 as f32 && ph_ms <= t1 as f32 {
            let px_x = inner_x + ((ph_ms - t0 as f32) / span) * inner_w;
            draw_rect(
                window,
                Box4::new(px_x - 1.0, l.detail_rect.y + 16.0, 2.0, l.detail_rect.h - 18.0),
                1.0,
                0xff453a,
                0.95,
            );
        }
    });
    draw_border(window, l.detail_rect, 8.0, 0xffffff, 0.10, 1.0);
}

fn choose_detail_ruler_step_ms(span_ms: f32, inner_w: f32) -> (i64, i64) {
    let min_px = 72.0_f32;
    let span = span_ms.max(1.0);
    let w = inner_w.max(1.0);
    for major in [100_i64, 200, 500, 1000, 2000, 5000, 10_000] {
        if (major as f32 / span) * w >= min_px {
            let minor = if major == 100 { 50 } else { (major / 2).max(50) };
            return (major, minor);
        }
    }
    (10_000, 5_000)
}

#[allow(clippy::too_many_arguments)]
fn paint_chrome(
    window: &mut Window,
    cx: &mut App,
    l: &EditorLayout,
    play: &EditorPlayState,
    rows_snap: &[EditorRow],
    hovered_hit: Option<Hit>,
    can_undo: bool,
    can_redo: bool,
    dirty: bool,
    status_msg: &str,
) {
    draw_rect(window, Box4::new(0.0, 0.0, l.vw, TOOLBAR_H), 0.0, 0x1f1f23, 1.0);
    draw_rect(window, Box4::new(0.0, TOOLBAR_H - 1.0, l.vw, 1.0), 0.0, 0xffffff, 0.08);
    draw_btn(
        window,
        hovered_hit,
        l.b_play,
        if play.playing { "⏸ 暂停" } else { "▶ 播放" },
        Hit::PlayToggle,
        None,
        true,
        12.0,
    );
    draw_btn(window, hovered_hit, l.b_back, "-2s", Hit::SeekBack, None, true, 12.0);
    draw_btn(window, hovered_hit, l.b_fwd, "+2s", Hit::SeekFwd, None, true, 12.0);
    let display_pos_ms = if rows_snap.is_empty() && !play.playing {
        0_i64
    } else {
        play.position_ms.round() as i64
    };
    draw_label(
        window,
        l.b_fwd.right() + 10.0,
        l.tb_y + 5.0,
        86.0,
        &fmt_ms(display_pos_ms),
        13.0,
        0x60a5fa,
        0.96,
        true,
    );
    draw_btn(window, hovered_hit, l.b_tap, "⏱ 踩点 (F2)", Hit::TapSync, Some(0x2563eb), true, 12.0);
    draw_btn(window, hovered_hit, l.b_undo, "撤销", Hit::Undo, None, can_undo, 12.0);
    draw_btn(window, hovered_hit, l.b_redo, "重做", Hit::Redo, None, can_redo, 12.0);
    draw_btn(
        window,
        hovered_hit,
        l.b_shift_m,
        "全局-0.1s",
        Hit::ShiftAllMinus,
        None,
        !rows_snap.is_empty(),
        11.5,
    );
    draw_btn(
        window,
        hovered_hit,
        l.b_shift_p,
        "全局+0.1s",
        Hit::ShiftAllPlus,
        None,
        !rows_snap.is_empty(),
        11.5,
    );
    draw_btn(
        window,
        hovered_hit,
        l.b_export,
        "导出 TTML/LRC",
        Hit::Export,
        None,
        !rows_snap.is_empty(),
        11.5,
    );
    draw_btn(
        window,
        hovered_hit,
        l.b_save,
        if dirty { "保存生效 *" } else { "保存生效" },
        Hit::Save,
        Some(0x0a84ff),
        !rows_snap.is_empty(),
        12.0,
    );

    // Subtle divider + borderless window controls (Minimize / Maximize / Close)
    draw_rect(
        window,
        Box4::new(l.b_win_min.x - 8.5, l.tb_y + 5.0, 1.0, 18.0),
        0.0,
        0xffffff,
        0.10,
    );
    let win_btns = [
        (Hit::WinMin, l.b_win_min, Icon::Minimize, false),
        (
            Hit::WinMax,
            l.b_win_max,
            if l.is_maximized { Icon::FullscreenExit } else { Icon::Fullscreen },
            false,
        ),
        (Hit::WinClose, l.b_win_close, Icon::Close, true),
    ];
    for (hit, rect, icon, is_close) in win_btns {
        let hov = hovered_hit == Some(hit);
        if hov {
            draw_rect(
                window,
                rect,
                6.0,
                if is_close { 0xe53935 } else { 0xffffff },
                if is_close { 0.88 } else { 0.14 },
            );
        }
        let (bcx, bcy) = rect.centre();
        let icon_d = 12.5_f32;
        icons::paint(
            window,
            cx,
            icon,
            Box4::new(bcx - icon_d * 0.5, bcy - icon_d * 0.5, icon_d, icon_d),
            hex_hsla(0xffffff, if hov { 0.98 } else { 0.72 }),
        );
    }

    draw_rect(window, Box4::new(l.insp_w, TOOLBAR_H, 1.0, l.upper_h), 0.0, 0xffffff, 0.08);
    draw_rect(window, Box4::new(0.0, l.nle_y, l.vw, 1.0), 0.0, 0xffffff, 0.10);
    draw_rect(
        window,
        Box4::new(NLE_TRACK_LABEL_W - 1.0, l.ruler_y, 1.0, l.nle_h - l.nle_bar_h),
        0.0,
        0xffffff,
        0.06,
    );

    draw_rect(window, Box4::new(0.0, l.vh - STATUS_H, l.vw, STATUS_H), 0.0, 0x1f1f23, 1.0);
    draw_rect(window, Box4::new(0.0, l.vh - STATUS_H, l.vw, 1.0), 0.0, 0xffffff, 0.08);
    chrome::paint_text_fitted_vcentred(
        window,
        status_msg,
        12.0,
        l.vh - STATUS_H * 0.5,
        (l.vw - 380.0).max(160.0),
        11.5,
        400.0,
        hex_hsla(0xd1d5db, 0.92),
    );
    chrome::paint_text_fitted_vcentred(
        window,
        "Space 播放 · F2 踩点 · Ctrl+滚轮缩放时间轴 · Ctrl+Z 撤销 · Ctrl+S 保存",
        l.vw - 368.0,
        l.vh - STATUS_H * 0.5,
        356.0,
        10.5,
        400.0,
        hex_hsla(0x6b7280, 0.92),
    );
}

#[cfg(test)]
mod tests {
    use super::choose_detail_ruler_step_ms;

    #[test]
    fn detail_ruler_step_prevents_label_collision() {
        let (major, minor) = choose_detail_ruler_step_ms(400.0, 900.0);
        assert_eq!(major, 100);
        assert_eq!(minor, 50);
        assert!((major as f32 / 400.0) * 900.0 >= 72.0);

        // Tight span / narrow track must step up so adjacent labels stay >= 72px apart.
        let (major2, _) = choose_detail_ruler_step_ms(4000.0, 600.0);
        assert!((major2 as f32 / 4000.0) * 600.0 >= 72.0);
    }
}
