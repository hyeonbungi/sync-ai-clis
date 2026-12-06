//! Best-effort version parsing shared by `doctor` and `check`.
//! Only compare recognizable releases, preserving SemVer prerelease order.

/// Parse the first version token in a tool's output. Two-part versions are
/// normalized with a zero patch, and build metadata does not affect precedence.
pub fn version_key(output: &str) -> Option<semver::Version> {
    output
        .split(|c: char| c.is_whitespace() || "()[]{}=,:\"'".contains(c))
        .find_map(|token| {
            let token = token.strip_prefix('v').unwrap_or(token);
            let (release, suffix) = token
                .find(['-', '+'])
                .map(|index| token.split_at(index))
                .unwrap_or((token, ""));
            let normalized;
            let candidate = if release.split('.').count() == 2 {
                normalized = format!("{release}.0{suffix}");
                normalized.as_str()
            } else {
                token
            };
            let mut version = semver::Version::parse(candidate).ok()?;
            // semver::Version's total ordering includes build metadata, while
            // update checks must compare release precedence only.
            version.build = semver::BuildMetadata::EMPTY;
            Some(version)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_keys_parse_real_tool_outputs_best_effort() {
        assert_eq!(
            version_key("2.1.170 (Claude Code)"),
            Some(semver::Version::new(2, 1, 170))
        );
        assert_eq!(
            version_key("codex-cli 0.139.0"),
            Some(semver::Version::new(0, 139, 0))
        );
        assert_eq!(
            version_key("kiro-cli v3.8.2"),
            Some(semver::Version::new(3, 8, 2))
        );
        assert_eq!(version_key("no digits here"), None);
    }

    #[test]
    fn stable_release_is_newer_than_prerelease() {
        assert!(version_key("1.2.3-rc.1") < version_key("1.2.3"));
        assert!(version_key("1.2.3-beta.2") < version_key("1.2.3-beta.10"));
        assert!(version_key("1.2.3-beta.10") < version_key("1.2.3-rc.1"));
    }

    #[test]
    fn optional_patch_and_build_metadata_do_not_change_precedence() {
        assert_eq!(version_key("1.2"), version_key("1.2.0"));
        assert_eq!(version_key("1.2.3+build.5"), version_key("1.2.3+build.9"));
        assert_eq!(version_key("1.2-rc.1"), version_key("1.2.0-rc.1"));
    }

    #[test]
    fn malformed_versions_are_not_reported_as_valid_releases() {
        for value in ["1..2", "1.2.", ".1.2", "01.2.3", "1.2.3-", "1.2.3-alpha..1"] {
            assert_eq!(version_key(value), None, "{value}");
        }
    }
}
