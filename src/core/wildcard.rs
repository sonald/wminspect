//! Wildcard matching: `*` is any run of characters, `?` is exactly one character,
//! everything else is literal.

use regex::{Regex, RegexSet};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// Cache for compiled wildcard patterns
static GLOB_CACHE: LazyLock<Mutex<HashMap<String, Regex>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Optimized wildcard matcher using pre-compiled patterns
pub struct OptimizedWildcardMatcher;

/// Regex equivalent of a wildcard pattern. Works on characters, so `?` matches one
/// character of a non-ASCII title, and brackets or braces have no special meaning.
fn wildcard_to_regex(pattern: &str) -> String {
    let mut out = String::from(r"(?s)\A");
    for ch in pattern.chars() {
        match ch {
            '*' => out.push_str(".*"),
            '?' => out.push('.'),
            other => out.push_str(&regex::escape(other.encode_utf8(&mut [0; 4]))),
        }
    }
    out.push_str(r"\z");
    out
}

impl OptimizedWildcardMatcher {
    /// Match a string against a pattern with caching. A pattern without wildcards
    /// matches anywhere in the text.
    pub fn match_pattern(pattern: &str, text: &str) -> bool {
        if pattern.is_empty() {
            return text.is_empty();
        }
        if !Self::is_wildcard_pattern(pattern) {
            return text.contains(pattern);
        }

        let compiled = {
            let mut cache = GLOB_CACHE.lock().unwrap();
            match cache.get(pattern) {
                Some(cached) => cached.clone(),
                None => match Regex::new(&wildcard_to_regex(pattern)) {
                    Ok(compiled) => {
                        cache.insert(pattern.to_string(), compiled.clone());
                        compiled
                    }
                    // Only a pattern beyond the regex size limit gets here.
                    Err(_) => return crate::dsl::filter::wild_match(pattern, text),
                },
            }
        };
        compiled.is_match(text)
    }

    /// Check if pattern contains wildcard characters
    fn is_wildcard_pattern(pattern: &str) -> bool {
        pattern.contains(['*', '?'])
    }

    /// Clear the pattern cache (useful for testing and memory management)
    pub fn clear_cache() {
        GLOB_CACHE.lock().unwrap().clear();
    }

    /// Get cache statistics
    pub fn cache_stats() -> usize {
        GLOB_CACHE.lock().unwrap().len()
    }

    /// Batch match multiple patterns against a single text
    pub fn batch_match(patterns: &[&str], text: &str) -> Vec<bool> {
        patterns
            .iter()
            .map(|pattern| Self::match_pattern(pattern, text))
            .collect()
    }

    /// Create a matcher for multiple patterns that can be reused
    pub fn create_batch_matcher(patterns: &[&str]) -> Result<BatchMatcher, regex::Error> {
        let set = RegexSet::new(patterns.iter().map(|pattern| {
            if Self::is_wildcard_pattern(pattern) {
                wildcard_to_regex(pattern)
            } else {
                regex::escape(pattern)
            }
        }))?;

        Ok(BatchMatcher {
            set,
            patterns: patterns.iter().map(|s| s.to_string()).collect(),
        })
    }
}

/// A batch matcher for multiple patterns
pub struct BatchMatcher {
    set: RegexSet,
    patterns: Vec<String>,
}

impl BatchMatcher {
    /// Match text against all patterns and return which ones matched
    pub fn match_all(&self, text: &str) -> Vec<usize> {
        self.set.matches(text).into_iter().collect()
    }

    /// Check if text matches any pattern
    pub fn matches_any(&self, text: &str) -> bool {
        self.set.is_match(text)
    }

    /// Get the patterns this matcher was created with
    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simple_wildcard() {
        assert!(OptimizedWildcardMatcher::match_pattern("test*", "test123"));
        assert!(OptimizedWildcardMatcher::match_pattern("*test", "123test"));
        assert!(!OptimizedWildcardMatcher::match_pattern("test*", "example"));
    }

    #[test]
    fn test_question_mark_wildcard() {
        assert!(OptimizedWildcardMatcher::match_pattern("t?st", "test"));
        assert!(OptimizedWildcardMatcher::match_pattern("t?st", "tast"));
        assert!(!OptimizedWildcardMatcher::match_pattern("t?st", "toast"));
    }

    #[test]
    fn test_complex_patterns() {
        assert!(OptimizedWildcardMatcher::match_pattern("*t*st*", "testing"));
        assert!(OptimizedWildcardMatcher::match_pattern("a*b*c", "aabbcc"));
        assert!(!OptimizedWildcardMatcher::match_pattern("a*b*c", "aabbdd"));
    }

    #[test]
    fn test_non_wildcard_patterns() {
        assert!(OptimizedWildcardMatcher::match_pattern("test", "test123"));
        assert!(OptimizedWildcardMatcher::match_pattern(
            "test",
            "123test456"
        ));
        assert!(!OptimizedWildcardMatcher::match_pattern("test", "example"));
    }

    #[test]
    fn test_batch_matching() {
        let patterns = vec!["test*", "*example*", "exact"];
        let results = OptimizedWildcardMatcher::batch_match(&patterns, "test123");
        assert_eq!(results, vec![true, false, false]);

        let results = OptimizedWildcardMatcher::batch_match(&patterns, "example_text");
        assert_eq!(results, vec![false, true, false]);
    }

    #[test]
    fn test_batch_matcher() {
        let patterns = vec!["test*", "*example*", "exact"];
        let matcher = OptimizedWildcardMatcher::create_batch_matcher(&patterns).unwrap();

        assert!(matcher.matches_any("test123"));
        assert!(matcher.matches_any("example_text"));
        assert!(!matcher.matches_any("other"));

        let matches = matcher.match_all("test123");
        assert_eq!(matches, vec![0]); // First pattern matches
    }

    #[test]
    fn test_cache_behavior() {
        // Test basic cache functionality - the cache mechanism works correctly
        // Note: In parallel test execution, exact cache size assertions are unreliable
        // due to race conditions, so we focus on functional correctness

        // Use extremely unique patterns that are unlikely to be used by other tests
        let unique_pattern1 = "cache_behavior_test_pattern_xyz_123_unique_alpha*";
        let unique_pattern2 = "*cache_behavior_test_pattern_xyz_456_unique_beta";

        // Test that wildcard patterns work correctly (cache is internal implementation detail)
        let result1 = OptimizedWildcardMatcher::match_pattern(
            unique_pattern1,
            "cache_behavior_test_pattern_xyz_123_unique_alpha_match",
        );
        assert!(result1, "First wildcard pattern should match correctly");

        // Test pattern reuse - should work correctly regardless of cache state
        let result2 = OptimizedWildcardMatcher::match_pattern(
            unique_pattern1,
            "cache_behavior_test_pattern_xyz_123_unique_alpha_different",
        );
        assert!(
            result2,
            "Reusing same wildcard pattern should match correctly"
        );

        // Test different pattern - should also work correctly
        let result3 = OptimizedWildcardMatcher::match_pattern(
            unique_pattern2,
            "match_cache_behavior_test_pattern_xyz_456_unique_beta",
        );
        assert!(result3, "Different wildcard pattern should match correctly");

        // Verify the cache is being used (non-empty after wildcard operations)
        let final_cache_size = OptimizedWildcardMatcher::cache_stats();
        assert!(
            final_cache_size > 0,
            "Cache should contain entries after wildcard pattern operations"
        );

        // Test that non-wildcard patterns work (these bypass cache)
        let result4 = OptimizedWildcardMatcher::match_pattern("exact_match", "exact_match");
        assert!(result4, "Exact pattern matching should work correctly");

        let result5 = OptimizedWildcardMatcher::match_pattern("no_match", "different");
        assert!(
            !result5,
            "Non-matching patterns should return false correctly"
        );
    }

    #[test]
    fn test_only_star_and_question_mark_are_special() {
        // These used to be read as a character class and an alternation.
        assert!(OptimizedWildcardMatcher::match_pattern(
            "[1/3] *",
            "[1/3] Copying"
        ));
        assert!(!OptimizedWildcardMatcher::match_pattern(
            "*{a,b}*", "only a"
        ));
        assert!(OptimizedWildcardMatcher::match_pattern(
            "*{a,b}*",
            "literal {a,b} here"
        ));
        assert!(OptimizedWildcardMatcher::match_pattern("a\\*", "a\\b"));
    }

    #[test]
    fn test_question_mark_is_one_character_not_one_byte() {
        assert!(OptimizedWildcardMatcher::match_pattern(
            "新建文?",
            "新建文档"
        ));
        assert!(!OptimizedWildcardMatcher::match_pattern("新建??", "新建文"));
    }

    #[test]
    fn test_edge_cases() {
        assert!(OptimizedWildcardMatcher::match_pattern("*", "anything"));
        assert!(OptimizedWildcardMatcher::match_pattern("", ""));
        assert!(!OptimizedWildcardMatcher::match_pattern("test", ""));
        assert!(!OptimizedWildcardMatcher::match_pattern("", "test"));
    }
}
