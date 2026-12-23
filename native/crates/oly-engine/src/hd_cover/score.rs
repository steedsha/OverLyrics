//! Strict title/artist/album scoring rules for HD cover candidate selection.

use crate::crosslang::norm_txt;
use crate::identity::{artist_ok, is_cross_script, title_ok};

fn is_single_ep_label(s: &str) -> bool {
    let low = s.to_lowercase();
    low.contains("- single")
        || low.contains("- ep")
        || low.ends_with(" (single)")
        || low.ends_with(" (ep)")
}

fn strip_single_ep_suffix(s: &str) -> &str {
    let trimmed = s.trim();
    for suffix in [" - single", " - ep", " (single)", " (ep)"] {
        if let Some(start) = trimmed.len().checked_sub(suffix.len()) {
            if let Some(tail) = trimmed.get(start..) {
                if start > 0 && tail.eq_ignore_ascii_case(suffix) {
                    return trimmed[..start].trim_end();
                }
            }
        }
    }
    trimmed
}

fn is_bare_self_titled(album: &str, title: &str) -> bool {
    let trimmed = album.trim();
    if trimmed.is_empty() || is_single_ep_label(trimmed) {
        return false;
    }
    let na = norm_txt(trimmed);
    let nt = norm_txt(title);
    !na.is_empty() && !nt.is_empty() && na == nt
}

fn has_unmatched_edition_tag(cand_album: &str, want_album: &str) -> bool {
    let low_c = cand_album.to_lowercase();
    let low_w = want_album.to_lowercase();
    for tag in [
        "deluxe",
        "live",
        "remix",
        "plus",
        "version",
        "remaster",
        "acoustic",
        "anniversary",
        "expanded",
        "complete",
        "instrumental",
        "special",
        "edition",
        "demo",
        "重制",
        "重生",
        "现场",
        "精选",
    ] {
        if low_c.contains(tag) && !low_w.contains(tag) {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(super) fn score_candidate(
    cand_title: &str,
    cand_artist: &str,
    cand_album: &str,
    title: &str,
    artist: &str,
    album: &str,
    strict_single_label: bool,
    allow_cross_script_artist: bool,
) -> Option<i32> {
    if !title_ok(cand_title, title, Some(artist)) {
        return None;
    }
    let a_ok = artist_ok(&[cand_artist.to_string()], artist);
    let cross_script_artist = !a_ok
        && allow_cross_script_artist
        && is_cross_script(artist, &[cand_artist.to_string()]);
    if !a_ok && !cross_script_artist {
        return None;
    }
    let mut score = 100;
    let nt = norm_txt(title);
    let nct = norm_txt(cand_title);
    let exact_title = nct == nt;
    if exact_title {
        score += 40;
    }
    if cross_script_artist && (!exact_title || album.is_empty() || cand_album.is_empty()) {
        return None;
    }
    if !album.is_empty() {
        if cand_album.is_empty() {
            return None;
        }
        let na = norm_txt(album);
        let nca = norm_txt(cand_album);
        let na_base = norm_txt(strip_single_ep_suffix(album));
        let nca_base = norm_txt(strip_single_ep_suffix(cand_album));
        let want_single = is_single_ep_label(album);
        let cand_single = is_single_ep_label(cand_album);
        let bare_self_titled = is_bare_self_titled(album, title);
        if strict_single_label {
            if want_single && !cand_single {
                return None;
            }
            if !want_single && cand_single && !bare_self_titled {
                return None;
            }
        } else {
            if !want_single && cand_single && !bare_self_titled {
                return None;
            }
            if want_single
                && !cand_single
                && (na_base.is_empty() || nca_base != na_base || na_base != nt)
            {
                return None;
            }
        }
        if nca == na {
            score += 45;
        } else if !na_base.is_empty() && nca_base == na_base {
            score += 35;
        } else if !cross_script_artist
            && !want_single
            && !cand_single
            && na.chars().count() >= 6
            && nca.chars().count() >= 6
            && (nca.contains(&na) || na.contains(&nca))
            && !has_unmatched_edition_tag(cand_album, album)
        {
            score += 12;
        } else {
            return None;
        }
    }
    let low_query = title.to_lowercase();
    let low_cand = cand_title.to_lowercase();
    for tag in ["翻唱", "cover", "live", "伴奏", "instrumental", "dj", "remix"] {
        if low_cand.contains(tag) && !low_query.contains(tag) {
            score -= 45;
        }
    }
    if score < 100 {
        return None;
    }
    Some(score)
}
