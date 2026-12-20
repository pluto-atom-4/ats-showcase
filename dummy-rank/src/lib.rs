pub struct RankedMatch {
    pub index: usize,
    pub highlights: Vec<usize>,
}

/// Returns every candidate in original order with no highlights, ignoring the query.
pub fn rank(query: &str, candidates: &[String]) -> Vec<RankedMatch> {
    let _ = query;
    candidates
        .iter()
        .enumerate()
        .map(|(index, _)| RankedMatch {
            index,
            highlights: Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidates() -> Vec<String> {
        vec![
            "stats".to_string(),
            "query".to_string(),
            "export".to_string(),
        ]
    }

    fn indices(out: &[RankedMatch]) -> Vec<usize> {
        out.iter().map(|m| m.index).collect()
    }

    #[test]
    fn returns_all_candidates_in_original_order() {
        assert_eq!(indices(&rank("st", &candidates())), vec![0, 1, 2]);
    }

    #[test]
    fn highlights_are_empty() {
        assert!(rank("qu", &candidates())
            .iter()
            .all(|m| m.highlights.is_empty()));
    }

    #[test]
    fn empty_candidates_give_empty_result() {
        assert!(rank("anything", &[]).is_empty());
    }

    #[test]
    fn query_does_not_filter() {
        assert_eq!(indices(&rank("zzz", &candidates())), vec![0, 1, 2]);
    }
}
