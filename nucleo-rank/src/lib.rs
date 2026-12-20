use nucleo_matcher::{Config, Matcher as NucleoEngine, Utf32Str};

pub struct RankedMatch {
    pub index: usize,
    pub highlights: Vec<usize>,
}

pub trait Matcher {
    fn rank(&self, query: &str, candidates: &[String]) -> Vec<RankedMatch>;
}

pub struct NucleoMatcher;

impl Matcher for NucleoMatcher {
    fn rank(&self, query: &str, candidates: &[String]) -> Vec<RankedMatch> {
        rank(query, candidates)
    }
}

/// Returns the matching candidates, best score first, ties by original index.
pub fn rank(query: &str, candidates: &[String]) -> Vec<RankedMatch> {
    let mut matcher = NucleoEngine::new(Config::DEFAULT);
    let mut needle_buf = Vec::new();
    let needle = Utf32Str::new(query, &mut needle_buf);
    let mut haystack_buf = Vec::new();
    let mut indices = Vec::new();
    let mut scored: Vec<(u16, RankedMatch)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| {
            indices.clear();
            let haystack = Utf32Str::new(candidate, &mut haystack_buf);
            let score = matcher.fuzzy_indices(haystack, needle, &mut indices)?;
            // Char indices equal columns only because candidates are ASCII; non-ASCII needs a column map.
            let mut highlights: Vec<usize> = indices.iter().map(|&i| i as usize).collect();
            highlights.sort_unstable();
            Some((score, RankedMatch { index, highlights }))
        })
        .collect();
    scored.sort_by(|(sa, a), (sb, b)| sb.cmp(sa).then(a.index.cmp(&b.index)));
    scored.into_iter().map(|(_, m)| m).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats_query_candidates() -> Vec<String> {
        vec!["stats".to_string(), "query".to_string()]
    }

    fn indices(out: &[RankedMatch]) -> Vec<usize> {
        out.iter().map(|m| m.index).collect()
    }

    #[test]
    fn nucleo_matcher_delegates_to_suggest_rank() {
        let c = stats_query_candidates();
        let via_trait = NucleoMatcher.rank("qu", &c);
        let direct = rank("qu", &c);
        assert_eq!(indices(&via_trait), indices(&direct));
        for (a, b) in via_trait.iter().zip(&direct) {
            assert_eq!(a.highlights, b.highlights);
        }
    }

    #[test]
    fn build_matcher_nucleo_is_fuzzy_without_message() {
        let c = stats_query_candidates();
        assert_eq!(indices(&NucleoMatcher.rank("qy", &c)), vec![1]);
    }

    #[test]
    fn qu_ranks_query_first() {
        let c = stats_query_candidates();
        let out = rank("qu", &c);
        assert_eq!(out[0].index, 1);
    }

    #[test]
    fn st_ranks_stats_first() {
        let c = stats_query_candidates();
        let out = rank("st", &c);
        assert_eq!(out[0].index, 0);
    }

    #[test]
    fn zz_returns_empty() {
        let c = stats_query_candidates();
        assert!(rank("zz", &c).is_empty());
    }

    #[test]
    fn highlights_are_correct_char_indices() {
        let c = stats_query_candidates();
        let out = rank("qy", &c);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].index, 1);
        assert_eq!(out[0].highlights, vec![0, 4]);
        let out = rank("ts", &c);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].index, 0);
        assert_eq!(out[0].highlights, vec![3, 4]);
    }

    #[test]
    fn empty_query_matches_all_in_original_order() {
        let c = stats_query_candidates();
        let out = rank("", &c);
        let order: Vec<usize> = out.iter().map(|m| m.index).collect();
        assert_eq!(order, vec![0, 1]);
        assert!(out.iter().all(|m| m.highlights.is_empty()));
    }
}
