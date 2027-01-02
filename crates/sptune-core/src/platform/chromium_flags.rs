use std::path::PathBuf;

/// Embedded default Spotify Desktop Chromium flags (override at `~/.config/sptune/chromium_flags.yml`).
const DEFAULT_FLAGS_YML: &str = include_str!("../../../../chromium_flags.yml.example");

pub fn chromium_flags_path() -> PathBuf {
  dirs::home_dir()
    .unwrap_or_else(|| PathBuf::from("."))
    .join(".config")
    .join("sptune")
    .join("chromium_flags.yml")
}

#[derive(serde::Deserialize, Debug)]
struct YmlFlags {
  flags: Vec<String>,
}

fn parse_flags_yml(s: &str) -> Option<Vec<String>> {
  let v = serde_saphyr::from_str::<YmlFlags>(s).ok()?;
  let filtered: Vec<String> = v
    .flags
    .into_iter()
    .map(|f| f.trim().to_string())
    .filter(|f| !f.is_empty())
    .collect();
  (!filtered.is_empty()).then_some(filtered)
}

// chromium_flags.yml overrides the embedded default flags when present and non-empty.
pub fn load_flags() -> Vec<String> {
  let p = chromium_flags_path();
  if let Ok(s) = std::fs::read_to_string(&p) {
    if let Some(flags) = parse_flags_yml(&s) {
      return flags;
    }
  }
  parse_flags_yml(DEFAULT_FLAGS_YML).unwrap_or_default()
}

pub fn flags_to_arg_string(flags: &[String]) -> String {
  flags.join(" ")
}

pub fn is_network_service(cmd: &str) -> bool {
  cmd.contains("--utility-sub-type=network.mojom.NetworkService")
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn default_flags_well_formed() {
    let owned = parse_flags_yml(DEFAULT_FLAGS_YML).expect("embedded chromium_flags.yml.example");
    assert!(!owned.is_empty());
    for f in &owned {
      assert!(!f.trim().is_empty(), "empty flag");
      assert!(f.starts_with("--"), "flag must start with --: {f}");
    }
    let joined = flags_to_arg_string(&owned);
    assert!(!joined.contains("  "));
    assert!(joined.starts_with("--"));
  }
  #[test]
  fn network_filter() {
    assert!(is_network_service(
      "foo --utility-sub-type=network.mojom.NetworkService bar"
    ));
    assert!(!is_network_service(
      "foo --utility-sub-type=audio.mojom.AudioService bar"
    ));
  }
}
