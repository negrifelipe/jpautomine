use super::DictionaryEntry;

/// Extracts the best (lowest) positive frequency rank from `entry`.
/// If `preferred_dict` is `Some(name)`, only considers that dictionary (case-insensitive).
pub fn extract_frequency_rank(
    entry: &DictionaryEntry,
    preferred_dict: Option<&str>,
) -> Option<u32> {
    let iter = entry.frequencies.iter().filter(|f| {
        if f.value <= 0 {
            return false;
        }
        match preferred_dict {
            Some(pref) => f.dict_name.eq_ignore_ascii_case(pref),
            None => true,
        }
    });

    iter.map(|f| f.value as u32).min()
}

/// Returns `true` if a candidate passes the `max_frequency_rank` threshold.
/// When `max_rank` is `None` or no frequency dictionaries are loaded, all candidates pass.
pub fn passes_frequency_threshold(
    rank: Option<u32>,
    max_rank: Option<u32>,
    has_freq_dicts: bool,
) -> bool {
    let Some(max) = max_rank else {
        return true;
    };
    if !has_freq_dicts {
        return true;
    }
    rank.is_some_and(|r| r <= max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictionary::FrequencyInfo;

    fn entry_with_freqs(freqs: &[(&str, i32)]) -> DictionaryEntry {
        DictionaryEntry {
            expression: "猫".into(),
            reading: "ねこ".into(),
            score: 0,
            glossaries: Vec::new(),
            frequencies: freqs
                .iter()
                .map(|(d, v)| FrequencyInfo {
                    dict_name: (*d).into(),
                    value: *v,
                    display_value: v.to_string(),
                })
                .collect(),
            pitches: Vec::new(),
        }
    }

    #[test]
    fn extracts_preferred_or_global_min_frequency() {
        let entry = entry_with_freqs(&[("JPDB", 1200), ("BCCWJ", 800), ("Zero", 0)]);
        assert_eq!(extract_frequency_rank(&entry, None), Some(800));
        assert_eq!(extract_frequency_rank(&entry, Some("jpdb")), Some(1200));
        assert_eq!(extract_frequency_rank(&entry, Some("Missing")), None);
    }

    #[test]
    fn threshold_checks_boundaries_and_fallback() {
        assert!(passes_frequency_threshold(Some(1000), Some(1000), true));
        assert!(!passes_frequency_threshold(Some(1001), Some(1000), true));
        assert!(!passes_frequency_threshold(None, Some(1000), true));
        assert!(passes_frequency_threshold(None, Some(1000), false));
        assert!(passes_frequency_threshold(Some(50_000), None, true));
    }
}
