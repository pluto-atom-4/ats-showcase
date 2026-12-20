pub struct RankedMatch {
    pub index: usize,
    pub highlights: Vec<usize>,
}

pub trait Matcher {
    fn rank(&self, query: &str, candidates: &[String]) -> Vec<RankedMatch>;
}

#[cfg(feature = "matcher-nucleo")]
pub struct NucleoMatcher;

#[cfg(feature = "matcher-nucleo")]
impl Matcher for NucleoMatcher {
    fn rank(&self, query: &str, candidates: &[String]) -> Vec<RankedMatch> {
        nucleo_rank::rank(query, candidates)
            .into_iter()
            .map(|m| RankedMatch {
                index: m.index,
                highlights: m.highlights,
            })
            .collect()
    }
}

/// Placeholder matcher from dummy-rank: keeps every candidate in order, no highlights.
#[cfg(feature = "matcher-dummy")]
pub struct DummyMatcher;

#[cfg(feature = "matcher-dummy")]
impl Matcher for DummyMatcher {
    fn rank(&self, query: &str, candidates: &[String]) -> Vec<RankedMatch> {
        dummy_rank::rank(query, candidates)
            .into_iter()
            .map(|m| RankedMatch {
                index: m.index,
                highlights: m.highlights,
            })
            .collect()
    }
}

/// Case-insensitive substring match; keeps candidate order and does not score.
pub struct SubstringMatcher;

impl Matcher for SubstringMatcher {
    fn rank(&self, query: &str, candidates: &[String]) -> Vec<RankedMatch> {
        let needle: Vec<char> = query.chars().collect();
        candidates
            .iter()
            .enumerate()
            .filter_map(|(index, candidate)| {
                let haystack: Vec<char> = candidate.chars().collect();
                let start = find_span(&haystack, &needle)?;
                let highlights: Vec<usize> = (start..start + needle.len()).collect();
                Some(RankedMatch { index, highlights })
            })
            .collect()
    }
}

fn find_span(haystack: &[char], needle: &[char]) -> Option<usize> {
    if needle.len() > haystack.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&start| {
        haystack[start..start + needle.len()]
            .iter()
            .zip(needle)
            .all(|(&h, &n)| chars_eq(h, n))
    })
}

// Per-char folding (not str::to_lowercase) keeps indices aligned with candidate chars.
fn chars_eq(a: char, b: char) -> bool {
    a.to_lowercase().eq(b.to_lowercase())
}

#[cfg(feature = "matcher-nucleo")]
pub const DEFAULT_MATCHER: &str = "nucleo";
#[cfg(not(feature = "matcher-nucleo"))]
pub const DEFAULT_MATCHER: &str = "substring";

pub struct MatcherFactory {
    pub name: &'static str,
    pub build: fn() -> Box<dyn Matcher>,
}

#[cfg(feature = "matcher-nucleo")]
fn build_nucleo() -> Box<dyn Matcher> {
    Box::new(NucleoMatcher)
}

#[cfg(feature = "matcher-dummy")]
fn build_dummy() -> Box<dyn Matcher> {
    Box::new(DummyMatcher)
}

fn build_substring() -> Box<dyn Matcher> {
    Box::new(SubstringMatcher)
}

const REGISTRY: &[MatcherFactory] = &[
    #[cfg(feature = "matcher-nucleo")]
    MatcherFactory {
        name: "nucleo",
        build: build_nucleo,
    },
    #[cfg(feature = "matcher-dummy")]
    MatcherFactory {
        name: "dummy",
        build: build_dummy,
    },
    MatcherFactory {
        name: "substring",
        build: build_substring,
    },
];

pub fn registry() -> &'static [MatcherFactory] {
    REGISTRY
}

fn lookup(name: &str) -> Option<&'static MatcherFactory> {
    registry().iter().find(|factory| factory.name == name)
}

pub fn build_matcher(name: &str) -> (Box<dyn Matcher>, Option<String>) {
    match lookup(name) {
        Some(factory) => ((factory.build)(), None),
        None => {
            let fallback = lookup(DEFAULT_MATCHER).expect("default matcher is registered");
            (
                (fallback.build)(),
                Some(format!("unknown matcher `{name}`, using {DEFAULT_MATCHER}")),
            )
        }
    }
}

#[cfg(test)]
pub(crate) fn stats_query_candidates() -> Vec<String> {
    vec!["stats".to_string(), "query".to_string()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn indices(out: &[RankedMatch]) -> Vec<usize> {
        out.iter().map(|m| m.index).collect()
    }

    #[cfg(feature = "matcher-nucleo")]
    #[test]
    fn nucleo_matcher_delegates_to_nucleo_rank() {
        let c = stats_query_candidates();
        let via_trait = NucleoMatcher.rank("qu", &c);
        let direct = nucleo_rank::rank("qu", &c);
        let direct_indices: Vec<usize> = direct.iter().map(|m| m.index).collect();
        assert_eq!(indices(&via_trait), direct_indices);
        for (a, b) in via_trait.iter().zip(&direct) {
            assert_eq!(a.highlights, b.highlights);
        }
    }

    #[test]
    fn substring_hit_is_case_insensitive() {
        let c = names(&["Stats", "query"]);
        let out = SubstringMatcher.rank("ST", &c);
        assert_eq!(indices(&out), vec![0]);
        assert_eq!(out[0].highlights, vec![0, 1]);
    }

    #[test]
    fn substring_miss_returns_empty() {
        let c = stats_query_candidates();
        assert!(SubstringMatcher.rank("zz", &c).is_empty());
    }

    #[test]
    fn substring_highlights_leftmost_span_in_candidate_order() {
        let c = names(&["query", "alpha_query"]);
        let out = SubstringMatcher.rank("ery", &c);
        assert_eq!(indices(&out), vec![0, 1]);
        assert_eq!(out[0].highlights, vec![2, 3, 4]);
        assert_eq!(out[1].highlights, vec![8, 9, 10]);
    }

    #[test]
    fn substring_rejects_fuzzy_only_match() {
        let c = stats_query_candidates();
        assert!(SubstringMatcher.rank("qy", &c).is_empty());
    }

    #[test]
    fn substring_empty_query_matches_all_without_highlights() {
        let c = stats_query_candidates();
        let out = SubstringMatcher.rank("", &c);
        assert_eq!(indices(&out), vec![0, 1]);
        assert!(out.iter().all(|m| m.highlights.is_empty()));
    }

    #[cfg(feature = "matcher-nucleo")]
    #[test]
    fn build_matcher_nucleo_is_fuzzy_without_message() {
        let c = stats_query_candidates();
        let (m, msg) = build_matcher("nucleo");
        assert!(msg.is_none());
        assert_eq!(indices(&m.rank("qy", &c)), vec![1]);
    }

    #[test]
    fn build_matcher_substring_is_strict_without_message() {
        let c = stats_query_candidates();
        let (m, msg) = build_matcher("substring");
        assert!(msg.is_none());
        assert!(m.rank("qy", &c).is_empty());
        assert_eq!(indices(&m.rank("ery", &c)), vec![1]);
    }

    #[cfg(feature = "matcher-nucleo")]
    #[test]
    fn build_matcher_unknown_falls_back_to_nucleo_with_message() {
        let c = stats_query_candidates();
        let (m, msg) = build_matcher("bogus");
        assert_eq!(
            msg.as_deref(),
            Some("unknown matcher `bogus`, using nucleo")
        );
        assert_eq!(indices(&m.rank("qy", &c)), vec![1]);
    }

    #[test]
    fn registry_lists_substring_and_default() {
        let names: Vec<&str> = registry().iter().map(|f| f.name).collect();
        assert!(names.contains(&"substring"));
        assert!(names.contains(&DEFAULT_MATCHER));
    }

    #[cfg(feature = "matcher-nucleo")]
    #[test]
    fn default_matcher_is_nucleo_with_feature() {
        assert_eq!(DEFAULT_MATCHER, "nucleo");
        let c = stats_query_candidates();
        let (m, _) = build_matcher(DEFAULT_MATCHER);
        assert_eq!(indices(&m.rank("qy", &c)), vec![1]);
    }

    #[cfg(not(feature = "matcher-nucleo"))]
    #[test]
    fn default_matcher_is_substring_without_feature() {
        assert_eq!(DEFAULT_MATCHER, "substring");
        let c = stats_query_candidates();
        let (m, msg) = build_matcher(DEFAULT_MATCHER);
        assert!(msg.is_none());
        assert!(m.rank("qy", &c).is_empty());
        let (_, msg) = build_matcher("nucleo");
        assert_eq!(
            msg.as_deref(),
            Some("unknown matcher `nucleo`, using substring")
        );
    }

    #[cfg(feature = "matcher-dummy")]
    #[test]
    fn dummy_matcher_returns_all_candidates_in_order_without_highlights() {
        let c = stats_query_candidates();
        let (m, msg) = build_matcher("dummy");
        assert!(msg.is_none());
        let out = m.rank("zz", &c);
        assert_eq!(indices(&out), vec![0, 1]);
        assert!(out.iter().all(|r| r.highlights.is_empty()));
    }

    #[cfg(feature = "matcher-dummy")]
    #[test]
    fn switching_dummy_to_nucleo_changes_results() {
        let c = stats_query_candidates();
        let (dummy, _) = build_matcher("dummy");
        let dummy_out = dummy.rank("zz", &c);
        let (nucleo, _) = build_matcher("nucleo");
        let nucleo_out = nucleo.rank("zz", &c);
        assert_ne!(indices(&dummy_out), indices(&nucleo_out));
    }

    #[cfg(feature = "matcher-dummy")]
    #[test]
    fn dummy_feature_keeps_default_matcher() {
        let expected = if cfg!(feature = "matcher-nucleo") {
            "nucleo"
        } else {
            "substring"
        };
        assert_eq!(DEFAULT_MATCHER, expected);
    }

    #[test]
    fn build_matcher_unknown_uses_default_matcher_name() {
        let (_, msg) = build_matcher("bogus");
        assert_eq!(
            msg,
            Some(format!("unknown matcher `bogus`, using {DEFAULT_MATCHER}"))
        );
    }
}
