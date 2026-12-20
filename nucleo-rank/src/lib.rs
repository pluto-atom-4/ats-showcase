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
