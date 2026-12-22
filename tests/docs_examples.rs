//! Drift-prevention tests checking consistency across `Cargo.toml`, `Makefile`, and `book/src/`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// Parses `[[example]]` blocks from `Cargo.toml` into `name -> path`.
fn cargo_examples() -> BTreeMap<String, String> {
    let manifest = fs::read_to_string("Cargo.toml").expect("read Cargo.toml");
    let mut examples = BTreeMap::new();
    let mut in_example = false;
    let mut name: Option<String> = None;
    let mut path: Option<String> = None;

    let flush = |examples: &mut BTreeMap<String, String>,
                 name: &mut Option<String>,
                 path: &mut Option<String>| {
        if let (Some(n), Some(p)) = (name.take(), path.take()) {
            examples.insert(n, p);
        }
    };

    for raw in manifest.lines() {
        let line = raw.trim();
        if line == "[[example]]" {
            flush(&mut examples, &mut name, &mut path);
            in_example = true;
            continue;
        }
        if line.starts_with('[') {
            flush(&mut examples, &mut name, &mut path);
            in_example = false;
            continue;
        }
        if !in_example {
            continue;
        }
        if let Some(rest) = line.strip_prefix("name = \"")
            && let Some(val) = rest.strip_suffix('"')
        {
            name = Some(val.to_owned());
        } else if let Some(rest) = line.strip_prefix("path = \"")
            && let Some(val) = rest.strip_suffix('"')
        {
            path = Some(val.to_owned());
        }
    }
    flush(&mut examples, &mut name, &mut path);
    examples
}

/// Parses a `VAR = a b c` assignment from `Makefile`.
fn makefile_list(makefile: &str, var: &str) -> Vec<String> {
    let prefix = format!("{var} =");
    makefile
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .expect("expected variable in Makefile")
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

fn cargo_target_name(make_name: &str) -> &str {
    if make_name == "cozy_castle" {
        "cozy_castle_3d"
    } else {
        make_name
    }
}

#[test]
fn every_cargo_example_is_documented_in_book_examples_index() {
    let examples = cargo_examples();
    assert!(
        !examples.is_empty(),
        "expected at least one [[example]] in Cargo.toml"
    );
    let index = fs::read_to_string("book/src/examples.md").expect("read book/src/examples.md");
    let mut missing = Vec::new();
    for name in examples.keys() {
        let needle = format!("`{name}`");
        if !index.contains(&needle) {
            missing.push(name.as_str());
        }
    }
    assert!(
        missing.is_empty(),
        "examples missing from book/src/examples.md: {missing:?}"
    );
}

#[test]
fn every_summary_chapter_exists_on_disk() {
    let summary = fs::read_to_string("book/src/SUMMARY.md").expect("read book/src/SUMMARY.md");
    let book_dir = Path::new("book/src");
    let mut missing = Vec::new();
    for line in summary.lines() {
        if let Some(start) = line.find("](")
            && let Some(end) = line[start + 2..].find(')')
        {
            let rel = &line[start + 2..start + 2 + end];
            if Path::new(rel)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                && !book_dir.join(rel).exists()
            {
                missing.push(rel.to_owned());
            }
        }
    }
    assert!(
        missing.is_empty(),
        "SUMMARY.md links missing files: {missing:?}"
    );
}

#[test]
fn makefile_screenshot_targets_match_real_examples_and_screenshot_plugins() {
    let examples = cargo_examples();
    let makefile = fs::read_to_string("Makefile").expect("read Makefile");
    let stills = makefile_list(&makefile, "STILLS");
    let animations = makefile_list(&makefile, "ANIMATIONS");

    let mut seen = BTreeSet::new();
    for name in stills.iter().chain(animations.iter()) {
        assert!(seen.insert(name.clone()), "duplicate Makefile entry: {name}");
        let cargo_name = cargo_target_name(name);
        let path = examples.get(cargo_name).unwrap_or_else(|| {
            panic!("Makefile entry `{name}` (cargo `{cargo_name}`) is not in Cargo.toml")
        });
        let source = fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("failed to read `{path}` for `{name}`: {e}"));
        assert!(
            source.contains("AutoScreenshotPlugin"),
            "`{path}` is listed in Makefile STILLS/ANIMATIONS but has no AutoScreenshotPlugin"
        );
        if animations.contains(name) {
            assert!(
                source.contains(".animation("),
                "`{path}` is listed in Makefile ANIMATIONS but does not call `.animation(...)`"
            );
            assert!(
                source.contains("ScriptedDragPlugin") || source.contains("TourPlugin"),
                "`{path}` is listed in Makefile ANIMATIONS without ScriptedDragPlugin or TourPlugin"
            );
        }
        if name != "cozy_castle" {
            let feat_key = format!("feat_{name} =");
            assert!(
                makefile.lines().any(|l| l.starts_with(&feat_key)),
                "Makefile is missing `{feat_key}` mapping for `{name}`"
            );
        }
    }
}

fn example_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).expect("read examples directory") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            example_rs_files(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn examples_only_use_post_update_for_ordered_label_projection() {
    // Regression guard matching bevy_gradmesh 0.3.22: on single-threaded WASM, unordered
    // PostUpdate systems registered after DefaultPlugins run after TransformSystems::Propagate
    // and VisibilitySystems::CheckVisibility, leaving spawned or mutated entities invisible.
    let mut files = Vec::new();
    example_rs_files(Path::new("examples"), &mut files);
    files.sort();
    assert!(!files.is_empty(), "expected example .rs files");

    for path in files {
        let src = fs::read_to_string(&path).expect("read example source");
        let mut search = src.as_str();
        while let Some(pos) = search.find("PostUpdate") {
            let snippet = &search[pos..search.len().min(pos + 160)];
            assert!(
                snippet.contains("position_labels")
                    && snippet.contains("TransformSystems::Propagate"),
                "{} registers a PostUpdate system that is not position_labels ordered after TransformSystems::Propagate:\n{}",
                path.display(),
                snippet.lines().take(4).collect::<Vec<_>>().join("\n")
            );
            search = &search[pos + "PostUpdate".len()..];
        }
    }
}

#[test]
fn example_code_contains_no_unsupported_non_ascii_glyphs() {
    // Bevy's bundled default font lacks symbols such as degree signs and Unicode arrows,
    // rendering them as missing-glyph boxes in HUD banners and labels.
    let mut files = Vec::new();
    example_rs_files(Path::new("examples"), &mut files);
    files.sort();

    let mut offenders = Vec::new();
    for path in files {
        let src = fs::read_to_string(&path).expect("read example source");
        for (idx, line) in src.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            let code = line.split("//").next().unwrap_or(line);
            let bad: Vec<char> = code.chars().filter(|ch| !ch.is_ascii()).collect();
            if !bad.is_empty() {
                offenders.push(format!("{}:{}: {:?}", path.display(), idx + 1, bad));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "non-ASCII characters found in example code (risk missing-glyph boxes in default font):\n{}",
        offenders.join("\n")
    );
}
