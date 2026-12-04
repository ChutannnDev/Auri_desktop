use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub latest_version: String,
    pub release_url: String,
}

fn parse_semver(v: &str) -> Option<(u32, u32, u32)> {
    let clean = v.trim().trim_start_matches(['v', 'V']);
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch_raw = parts.next().unwrap_or("0");
    let patch = patch_raw
        .split('-')
        .next()
        .unwrap_or("0")
        .parse::<u32>()
        .ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

/// Checks GitHub Releases for a newer version. Returns `None` when `repo_slug` is empty
/// (pre-release) or when the current version is up to date.
pub fn check_for_updates(current_version: &str, repo_slug: &str) -> Option<UpdateInfo> {
    let slug = repo_slug.trim();
    if slug.is_empty() {
        return None;
    }
    let url = format!("https://api.github.com/repos/{slug}/releases/latest");
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(5))
        .user_agent("Auri/0.2.0")
        .build();

    let resp = agent.get(&url).call().ok()?;
    let val: Value = resp.into_json().ok()?;
    let tag = val.get("tag_name")?.as_str()?;
    if !is_newer_version(current_version, tag) {
        return None;
    }
    let release_url = val
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Some(UpdateInfo {
        latest_version: tag.trim_start_matches(['v', 'V']).to_string(),
        release_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_tags_correctly() {
        assert!(is_newer_version("0.2.0", "v0.2.1"));
        assert!(is_newer_version("0.2.0", "0.3.0"));
        assert!(!is_newer_version("0.2.0", "v0.2.0"));
        assert!(!is_newer_version("0.2.1", "v0.2.0"));
    }

    #[test]
    fn empty_repo_slug_is_noop() {
        assert!(check_for_updates("0.2.0", "").is_none());
    }
}
