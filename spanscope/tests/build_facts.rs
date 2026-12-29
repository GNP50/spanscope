//! The profile says how the program was compiled.
#![cfg(feature = "enabled")]

use spanscope::collection::snapshot;
use spanscope::config::{ConfigBuilder, OutputFormat};
use spanscope::profile::{Build, BuildOptions, Profile};

#[spanscope::trace(root)]
fn work() {}

#[test]
fn the_profile_holds_the_compiler_options_of_the_traced_crate() {
    work();
    let path = std::env::temp_dir().join(format!("spanscope-build-{}.json", std::process::id()));
    let config = ConfigBuilder::new()
        .output(&path)
        .format(OutputFormat::Json)
        .auto_flush(false)
        .resolve()
        .unwrap();
    spanscope::export::write_snapshot(&snapshot(), &config).unwrap();
    let profile: Profile = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    std::fs::remove_file(path).unwrap();

    let build = profile.meta.build.unwrap();
    assert_eq!(build.debug_assertions, cfg!(debug_assertions));
    assert_eq!(build.options.len(), 1);
    assert_eq!(build.options[0].functions, 1);
    assert!(build.options[0].values.contains_key("opt-level"));
    let mut insights = profile.analysis.insights.iter();
    let warned = insights.any(|insight| insight.kind == "capture.unoptimized");
    assert_eq!(warned, build.is_unoptimized());
}

fn build(features: &[&str], options: &[(&str, &str)]) -> Build {
    let owned = |text: &&str| (*text).to_owned();
    Build {
        debug_assertions: false,
        target_features: features.iter().map(owned).collect(),
        options: vec![BuildOptions {
            values: options.iter().map(|(k, v)| (owned(k), owned(v))).collect(),
            functions: 1,
        }],
    }
}

#[test]
fn differences_name_the_setting() {
    let plain = build(&[], &[("opt-level", "3")]);
    let tuned = build(&["avx2"], &[("opt-level", "3"), ("lto", "fat")]);
    assert_eq!(plain.differences(&plain), Vec::<String>::new());
    assert_eq!(
        plain.differences(&tuned),
        ["processor features: none and avx2", "lto: default and fat"]
    );
    // Only manual spans: nothing is known about the options.
    let mut unknown = plain.clone();
    unknown.options.clear();
    assert_eq!(unknown.differences(&plain), Vec::<String>::new());
}
