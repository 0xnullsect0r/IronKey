//! Recursive file search (by name glob and/or content pattern).

use anyhow::Result;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use walkdir::WalkDir;

/// Default cap on the number of results returned by a search.
pub const DEFAULT_MAX_RESULTS: usize = 10_000;

/// Maximum number of bytes scanned per file when matching `content_pattern`.
/// Prevents reading a multi-gigabyte file entirely into memory during search.
const MAX_CONTENT_SCAN_BYTES: u64 = 8 * 1024 * 1024; // 8 MiB

/// Options controlling a file search.
#[derive(Debug, Clone)]
pub struct SearchOpts {
    /// Glob pattern for file names (e.g. "*.rs")
    pub name_glob: Option<String>,
    /// Substring to find in file content
    pub content_pattern: Option<String>,
    /// Maximum directory depth (None = unlimited)
    pub max_depth: Option<usize>,
    /// Minimum file size in bytes
    pub min_size: Option<u64>,
    /// Maximum file size in bytes
    pub max_size: Option<u64>,
    /// Whether to follow symlinks. When `false` (the default), symlinks are not
    /// traversed, so symlink loops cannot cause the walk to run forever.
    pub follow_symlinks: bool,
    /// Maximum number of results to collect before stopping. `None` means
    /// unbounded; defaults to [`DEFAULT_MAX_RESULTS`].
    pub max_results: Option<usize>,
    /// Wall-clock budget for the whole search. When exceeded, the search stops
    /// and returns the results gathered so far. `None` means no time limit.
    pub max_duration: Option<Duration>,
}

impl Default for SearchOpts {
    fn default() -> Self {
        SearchOpts {
            name_glob: None,
            content_pattern: None,
            max_depth: None,
            min_size: None,
            max_size: None,
            follow_symlinks: false,
            max_results: Some(DEFAULT_MAX_RESULTS),
            max_duration: None,
        }
    }
}

/// A single search result.
#[derive(Debug, Clone)]
pub struct SearchResult {
    /// Path to the matching file
    pub path: PathBuf,
    /// Matching line and its 1-based line number (for content search)
    pub match_line: Option<(usize, String)>,
}

/// Search `root` for files matching `opts`.
///
/// The search is bounded: it stops after `opts.max_results` matches and/or
/// `opts.max_duration` of wall-clock time, and it never traverses symlink loops
/// unless `follow_symlinks` is set (in which case `walkdir`'s own loop
/// detection applies). Unreadable directories and files are skipped gracefully
/// rather than aborting the whole search. Content matching reads at most
/// [`MAX_CONTENT_SCAN_BYTES`] per file so a giant file cannot exhaust memory.
pub fn search_directory(root: &Path, opts: &SearchOpts) -> Result<Vec<SearchResult>> {
    let mut results = Vec::new();
    let start = Instant::now();

    let mut walker = WalkDir::new(root).follow_links(opts.follow_symlinks);
    if let Some(depth) = opts.max_depth {
        walker = walker.max_depth(depth);
    }

    for entry in walker.into_iter() {
        // Stop if we've hit the result cap.
        if let Some(max) = opts.max_results {
            if results.len() >= max {
                break;
            }
        }
        // Stop if we've exhausted the time budget.
        if let Some(budget) = opts.max_duration {
            if start.elapsed() >= budget {
                break;
            }
        }

        // Unreadable dir/entry (EACCES, broken link with follow, loop): skip.
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                log::debug!("search: skipping entry: {e}");
                continue;
            }
        };

        if !entry.file_type().is_file() {
            continue;
        }

        let path = entry.path();

        // Name filter
        if let Some(ref pattern) = opts.name_glob {
            let file_name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if !glob_match(pattern, &file_name) {
                continue;
            }
        }

        // Size filters
        if let Ok(meta) = entry.metadata() {
            let size = meta.len();
            if let Some(min) = opts.min_size {
                if size < min {
                    continue;
                }
            }
            if let Some(max) = opts.max_size {
                if size > max {
                    continue;
                }
            }
        }

        // Content pattern
        if let Some(ref pattern) = opts.content_pattern {
            match scan_file_for_pattern(path, pattern) {
                Ok(Some((line_num, line))) => {
                    results.push(SearchResult {
                        path: path.to_path_buf(),
                        match_line: Some((line_num, line)),
                    });
                }
                // No match, unreadable, or not text: skip the file.
                Ok(None) => continue,
                Err(e) => {
                    log::debug!("search: cannot scan {}: {e}", path.display());
                    continue;
                }
            }
        } else {
            results.push(SearchResult {
                path: path.to_path_buf(),
                match_line: None,
            });
        }
    }

    Ok(results)
}

/// Scan up to [`MAX_CONTENT_SCAN_BYTES`] of `path` for the first line containing
/// `pattern`. Returns `Ok(Some((line_number, line)))` on a match, `Ok(None)` if
/// no match was found within the scanned window, and `Err` on an I/O error.
fn scan_file_for_pattern(path: &Path, pattern: &str) -> Result<Option<(usize, String)>> {
    let file = std::fs::File::open(path)?;
    let mut limited = file.take(MAX_CONTENT_SCAN_BYTES);
    let mut buf = Vec::new();
    limited.read_to_end(&mut buf)?;

    // Lossy decode so non-UTF-8 files are still searchable (and never panic).
    let text = String::from_utf8_lossy(&buf);
    for (idx, line) in text.lines().enumerate() {
        if line.contains(pattern) {
            return Ok(Some((idx + 1, line.to_string())));
        }
    }
    Ok(None)
}

/// Minimal glob matching supporting `*` and `?` wildcards.
fn glob_match(pattern: &str, name: &str) -> bool {
    // Case-insensitive comparison
    let pattern = pattern.to_lowercase();
    let name = name.to_lowercase();
    glob_match_inner(&pattern, &name)
}

fn glob_match_inner(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let mut dp = vec![vec![false; n.len() + 1]; p.len() + 1];
    dp[0][0] = true;

    // Handle leading '*'
    for i in 1..=p.len() {
        if p[i - 1] == '*' {
            dp[i][0] = dp[i - 1][0];
        }
    }

    for i in 1..=p.len() {
        for j in 1..=n.len() {
            if p[i - 1] == '*' {
                dp[i][j] = dp[i - 1][j] || dp[i][j - 1];
            } else if p[i - 1] == '?' || p[i - 1] == n[j - 1] {
                dp[i][j] = dp[i - 1][j - 1];
            }
        }
    }

    dp[p.len()][n.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_star() {
        assert!(glob_match("*.rs", "main.rs"));
        assert!(!glob_match("*.rs", "main.py"));
    }

    #[test]
    fn glob_question() {
        // '?' matches exactly one character
        assert!(glob_match("ma?n.rs", "main.rs"));
        // Two characters where '?' expects one → no match
        assert!(!glob_match("ma?n.rs", "maiin.rs"));
    }

    #[test]
    fn glob_no_wildcard() {
        assert!(glob_match("main.rs", "main.rs"));
        assert!(!glob_match("main.rs", "main.py"));
    }

    #[test]
    fn glob_case_insensitive() {
        assert!(glob_match("*.RS", "main.rs"));
    }

    use tempfile::tempdir;

    fn make_tree() -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("a.rs"), b"fn main() {}\nlet needle = 1;\n").unwrap();
        std::fs::write(root.join("b.rs"), b"no match here\n").unwrap();
        std::fs::write(root.join("c.txt"), b"plain text needle\n").unwrap();
        std::fs::create_dir(root.join("sub")).unwrap();
        std::fs::write(root.join("sub").join("d.rs"), b"nested\n").unwrap();
        dir
    }

    #[test]
    fn name_glob_filter() {
        let dir = make_tree();
        let opts = SearchOpts {
            name_glob: Some("*.rs".to_string()),
            ..Default::default()
        };
        let res = search_directory(dir.path(), &opts).unwrap();
        let names: Vec<String> = res
            .iter()
            .map(|r| r.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(names.len(), 3, "a.rs, b.rs, sub/d.rs");
        assert!(names.iter().all(|n| n.ends_with(".rs")));
    }

    #[test]
    fn max_depth_limits_recursion() {
        let dir = make_tree();
        let opts = SearchOpts {
            name_glob: Some("*.rs".to_string()),
            max_depth: Some(1),
            ..Default::default()
        };
        let res = search_directory(dir.path(), &opts).unwrap();
        // Depth 1 excludes sub/d.rs.
        assert_eq!(res.len(), 2);
    }

    #[test]
    fn content_pattern_reports_line() {
        let dir = make_tree();
        let opts = SearchOpts {
            content_pattern: Some("needle".to_string()),
            ..Default::default()
        };
        let res = search_directory(dir.path(), &opts).unwrap();
        // a.rs (line 2) and c.txt (line 1) contain "needle".
        assert_eq!(res.len(), 2);
        let a = res
            .iter()
            .find(|r| r.path.file_name().unwrap() == "a.rs")
            .unwrap();
        assert_eq!(a.match_line.as_ref().unwrap().0, 2);
    }

    #[test]
    fn size_filters() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("small"), b"hi").unwrap();
        std::fs::write(dir.path().join("big"), vec![0u8; 5000]).unwrap();

        let opts = SearchOpts {
            min_size: Some(1000),
            ..Default::default()
        };
        let res = search_directory(dir.path(), &opts).unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].path.file_name().unwrap(), "big");

        let opts = SearchOpts {
            max_size: Some(1000),
            ..Default::default()
        };
        let res = search_directory(dir.path(), &opts).unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].path.file_name().unwrap(), "small");
    }

    #[test]
    fn max_results_bounds_output() {
        let dir = tempdir().unwrap();
        for i in 0..20 {
            std::fs::write(dir.path().join(format!("f{i}.dat")), b"x").unwrap();
        }
        let opts = SearchOpts {
            max_results: Some(5),
            ..Default::default()
        };
        let res = search_directory(dir.path(), &opts).unwrap();
        assert_eq!(res.len(), 5);
    }

    #[test]
    fn content_scan_handles_binary_without_panic() {
        let dir = tempdir().unwrap();
        // Invalid UTF-8 bytes; must be scanned lossily, never panic.
        std::fs::write(
            dir.path().join("bin"),
            [0xFF, 0xFE, b'n', b'e', b'e', b'd', b'l', b'e'],
        )
        .unwrap();
        let opts = SearchOpts {
            content_pattern: Some("needle".to_string()),
            ..Default::default()
        };
        let res = search_directory(dir.path(), &opts).unwrap();
        assert_eq!(res.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_loop_does_not_hang_by_default() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("d")).unwrap();
        // Self-referential loop: d/loop -> d
        std::os::unix::fs::symlink(root.join("d"), root.join("d").join("loop")).unwrap();
        std::fs::write(root.join("d").join("x.rs"), b"hi").unwrap();

        let opts = SearchOpts {
            name_glob: Some("*.rs".to_string()),
            ..Default::default()
        };
        // follow_symlinks defaults to false, so this must terminate quickly.
        let res = search_directory(root, &opts).unwrap();
        assert_eq!(res.len(), 1);
    }

    #[test]
    fn default_opts_bound_results() {
        assert_eq!(SearchOpts::default().max_results, Some(DEFAULT_MAX_RESULTS));
        assert!(!SearchOpts::default().follow_symlinks);
    }
}
