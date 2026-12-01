//! Traditional → Simplified normalisation used **only** in the matching layer.
//!
//! LRCLIB and Hong Kong/Taiwan submissions routinely carry traditional titles
//! (`我懷念的`) while SMTC and the mainland sources carry simplified ones
//! (`我怀念的`): the bigram overlap would be zero and the correct record would be
//! thrown out as noise. Content is never rewritten — this runs on comparison
//! strings only.

/// Per-character simplification; delegates to `matching::to_simplified` so
/// there is only one T2S lookup implementation in `oly-engine` (zero HashMap allocation).
pub fn to_simplified(text: &str) -> String {
    crate::matching::to_simplified(text)
}

#[cfg(test)]
mod tests {
    use super::to_simplified;

    #[test]
    fn converts_traditional_and_leaves_the_rest() {
        assert_eq!(to_simplified("我懷念的"), "我怀念的");
        assert_eq!(to_simplified("Lust For Life"), "Lust For Life");
        assert_eq!(to_simplified(""), "");
    }
}
