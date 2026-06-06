//! Find `image:` references in YAML manifests and decide which ones are worth
//! version-checking (third-party, tag-pinned, not git-SHA / `latest`).

use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

/// Prefixes whose images are first-party and CI-deployed (git-SHA / `latest`
/// tags) — never version-checked. Extendable via `--ignore` on the CLI.
pub const DEFAULT_IGNORE_PREFIXES: &[&str] = &["ghcr.io/80rian/", "ghcr.io/marshallku/"];

fn image_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // `image:` as a YAML key (start of line or after a `- `), value optionally
    // quoted. Leading-`#` (commented) lines are rejected by the caller.
    RE.get_or_init(|| Regex::new(r#"(?m)^\s*(?:-\s+)?image:\s*["']?([^"'#\s]+)["']?\s*$"#).unwrap())
}

/// Extract image refs from a single file's text. Skips commented lines.
pub fn extract_images_from_str(content: &str) -> Vec<String> {
    let re = image_re();
    let mut out = Vec::new();
    for line in content.lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        if let Some(c) = re.captures(line) {
            out.push(c[1].to_string());
        }
    }
    out
}

/// Rewrite every `image:` line whose ref is exactly `oldref` to use `newref`,
/// touching only the ref token (quotes, indentation, `image:` key and line
/// endings are preserved). Returns the rewritten text and the replacement count.
pub fn replace_image_in_str(content: &str, oldref: &str, newref: &str) -> (String, usize) {
    let re = image_re();
    let mut out = String::with_capacity(content.len());
    let mut count = 0;
    // split_inclusive keeps each line's trailing '\n', so the file round-trips
    // byte-for-byte except where we substitute.
    for seg in content.split_inclusive('\n') {
        if seg.trim_start().starts_with('#') {
            out.push_str(seg);
            continue;
        }
        match re.captures(seg).and_then(|c| c.get(1)) {
            Some(m) if &seg[m.start()..m.end()] == oldref => {
                out.push_str(&seg[..m.start()]);
                out.push_str(newref);
                out.push_str(&seg[m.end()..]);
                count += 1;
            }
            _ => out.push_str(seg),
        }
    }
    (out, count)
}

/// Apply [`replace_image_in_str`] across every `.yaml`/`.yml` file under `root`,
/// writing changed files back in place. Returns the list of changed files and
/// the total number of replacements.
pub fn replace_in_tree(
    root: &Path,
    oldref: &str,
    newref: &str,
) -> std::io::Result<(Vec<std::path::PathBuf>, usize)> {
    let mut files = Vec::new();
    yaml_files(root, &mut files);

    let mut changed = Vec::new();
    let mut total = 0;
    for file in files {
        let Ok(content) = fs::read_to_string(&file) else {
            continue;
        };
        let (new_content, count) = replace_image_in_str(&content, oldref, newref);
        if count > 0 {
            fs::write(&file, new_content)?;
            changed.push(file);
            total += count;
        }
    }
    Ok((changed, total))
}

/// A 7-40 char lowercase hex string — a git short/long SHA used by first-party
/// CI tags. Defensive: third-party images are not SHA-tagged.
fn looks_like_git_sha(tag: &str) -> bool {
    let len = tag.len();
    (7..=40).contains(&len)
        && tag.chars().all(|c| c.is_ascii_hexdigit())
        && tag.chars().any(|c| c.is_ascii_digit())
}

/// Decide whether a ref should be version-checked.
pub fn is_checkable(image_ref: &str, ignore_prefixes: &[String]) -> bool {
    if ignore_prefixes
        .iter()
        .any(|p| image_ref.starts_with(p.as_str()))
    {
        return false;
    }
    // Digest-pinned refs (`repo:tag@sha256:...`) are effectively locked and out
    // of scope for tag bumping — bumping the tag while keeping the old digest
    // would be nonsensical, so skip them entirely.
    if image_ref.contains('@') {
        return false;
    }
    let r = crate::reference::parse(image_ref);
    match r.tag.as_deref() {
        None => false, // digest-pinned or untagged
        Some("latest") => false,
        Some(tag) if looks_like_git_sha(tag) => false,
        Some(tag) => crate::version::parse_tag(tag).is_some(), // must be rankable
    }
}

/// Recursively collect `.yaml`/`.yml` files under `root`.
fn yaml_files(root: &Path, acc: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if name == ".git" || name == "target" || name == "node_modules" {
                continue;
            }
            yaml_files(&path, acc);
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("yaml") | Some("yml")
        ) {
            acc.push(path);
        }
    }
}

/// Scan `root`, returning the deduped, sorted set of checkable third-party refs.
pub fn scan(root: &Path, ignore_prefixes: &[String]) -> Vec<String> {
    let mut files = Vec::new();
    yaml_files(root, &mut files);

    let mut refs: Vec<String> = Vec::new();
    for file in files {
        let Ok(content) = fs::read_to_string(&file) else {
            continue;
        };
        for image in extract_images_from_str(&content) {
            if is_checkable(&image, ignore_prefixes) && !refs.contains(&image) {
                refs.push(image);
            }
        }
    }
    refs.sort();
    refs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> Vec<String> {
        DEFAULT_IGNORE_PREFIXES
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    #[test]
    fn replace_only_touches_exact_ref_and_preserves_formatting() {
        let yaml = "services:\n  db:\n    image: postgres:16-alpine\n  cache:\n    image: \"postgres:16-alpine\"\n  other:\n    image: postgres:16\n";
        let (out, n) = replace_image_in_str(yaml, "postgres:16-alpine", "postgres:18-alpine");
        assert_eq!(n, 2, "both 16-alpine refs, quoted and unquoted");
        // exact-match only: `postgres:16` (substring of nothing here) is untouched
        assert!(out.contains("    image: postgres:18-alpine\n"));
        assert!(
            out.contains("    image: \"postgres:18-alpine\"\n"),
            "quotes preserved"
        );
        assert!(
            out.contains("    image: postgres:16\n"),
            "different ref untouched"
        );
    }

    #[test]
    fn replace_is_noop_when_ref_absent() {
        let yaml = "    image: redis:7-alpine\n";
        let (out, n) = replace_image_in_str(yaml, "postgres:16-alpine", "postgres:18-alpine");
        assert_eq!(n, 0);
        assert_eq!(out, yaml);
    }

    #[test]
    fn replace_skips_commented_lines() {
        let yaml = "    # image: postgres:16-alpine\n    image: postgres:16-alpine\n";
        let (out, n) = replace_image_in_str(yaml, "postgres:16-alpine", "postgres:18-alpine");
        assert_eq!(n, 1, "only the live line, not the comment");
        assert!(out.contains("    # image: postgres:16-alpine\n"));
        assert!(out.contains("    image: postgres:18-alpine\n"));
    }

    #[test]
    fn replace_preserves_missing_final_newline() {
        let yaml = "    image: postgres:16-alpine";
        let (out, n) = replace_image_in_str(yaml, "postgres:16-alpine", "postgres:18-alpine");
        assert_eq!(n, 1);
        assert_eq!(out, "    image: postgres:18-alpine");
    }

    #[test]
    fn extracts_quoted_and_unquoted_and_list_items() {
        let yaml = r#"
services:
  db:
    image: postgres:16-alpine
  cache:
    image: "redis:7-alpine"
spec:
  containers:
    - image: quay.io/argoproj/argocd:v3.3.5
    # image: should/not:match
      name: x
"#;
        let imgs = extract_images_from_str(yaml);
        assert_eq!(
            imgs,
            vec![
                "postgres:16-alpine",
                "redis:7-alpine",
                "quay.io/argoproj/argocd:v3.3.5",
            ]
        );
    }

    #[test]
    fn first_party_and_latest_and_sha_are_skipped() {
        assert!(!is_checkable(
            "ghcr.io/80rian/maji-web:2faf05b1cf2738296622f38bbebcc136f78c1bd7",
            &defaults()
        ));
        assert!(!is_checkable(
            "ghcr.io/marshallku/blog-backend:latest",
            &defaults()
        ));
        assert!(!is_checkable(
            "ghcr.io/marshallku/traffic-switcher:22",
            &defaults()
        )); // ignored by prefix
        assert!(!is_checkable(
            "ghcr.io/80rian/irang-web:prd-placeholder",
            &defaults()
        ));
        // bare sha tag on some hypothetical third-party
        assert!(!is_checkable(
            "example.com/foo/bar:7640a62bcb7977e8e801e11fd6abc3d932ee1dab",
            &defaults()
        ));
        // digest-pinned (tag + digest) is out of scope for bumping
        assert!(!is_checkable("redis:7-alpine@sha256:abc123", &defaults()));
        assert!(!is_checkable("redis@sha256:abc123", &defaults()));
    }

    #[test]
    fn third_party_pinned_tags_are_checkable() {
        for img in [
            "postgres:16-alpine",
            "quay.io/argoproj/argocd:v3.3.5",
            "grafana/grafana:12.3.2",
            "wordpress:6.9.0-php8.5-apache",
            "cloudflare/cloudflared:2025.4.2",
            "public.ecr.aws/docker/library/redis:8.2.3-alpine",
        ] {
            assert!(is_checkable(img, &defaults()), "{img} should be checkable");
        }
    }

    #[test]
    fn sha_heuristic() {
        assert!(looks_like_git_sha(
            "2faf05b1cf2738296622f38bbebcc136f78c1bd7"
        ));
        assert!(looks_like_git_sha("7640a62"));
        assert!(!looks_like_git_sha("16")); // too short / version
        assert!(!looks_like_git_sha("v3.3.5"));
        assert!(!looks_like_git_sha("alpine")); // no digit
    }
}
