use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use syn::{Item, Visibility};
use walkdir::WalkDir;

const INVALID_CASES_PATH: &str = "tests/fixtures/console-invalid-cases.toml";
const COLOR_CASES_PATH: &str = "tests/fixtures/console-color-quantization.toml";
const ANSI_MATRIX_PATH: &str = "tests/fixtures/console-ansi-style-matrix.toml";

#[test]
fn package_and_feature_contract_is_exact() {
    let manifest = read_toml(Path::new("Cargo.toml"));
    let package = manifest["package"].as_table().expect("package table");
    assert_eq!(package["name"].as_str(), Some("termosaic"));
    assert_eq!(package["version"].as_str(), Some("0.4.0"));
    assert_eq!(package["rust-version"].as_str(), Some("1.88"));
    assert_eq!(
        package["repository"].as_str(),
        Some("https://github.com/bryanmatteson/termosaic")
    );

    let expected = BTreeMap::from([
        ("default", BTreeSet::from(["json", "progress"])),
        ("serde", BTreeSet::from(["dep:serde"])),
        ("json", BTreeSet::from(["dep:serde_json", "serde"])),
        ("progress", BTreeSet::from(["dep:indicatif"])),
        ("adaptive-tables", BTreeSet::from(["dep:comfy-table"])),
        ("background-probe", BTreeSet::from(["dep:libc"])),
        ("laidout-research", BTreeSet::from(["laidout/research"])),
        ("typography", BTreeSet::from(["laidout/typography"])),
    ]);
    let features = manifest["features"].as_table().expect("features table");
    assert_eq!(
        features.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        expected.keys().copied().collect::<BTreeSet<_>>()
    );
    for (name, expected_edges) in expected {
        let actual = features[name]
            .as_array()
            .expect("feature edges")
            .iter()
            .map(|edge| edge.as_str().expect("string feature edge"))
            .collect::<BTreeSet<_>>();
        assert_eq!(actual, expected_edges, "feature {name}");
    }

    let dependencies = manifest["dependencies"]
        .as_table()
        .expect("dependencies table");
    for required in [
        "console",
        "laidout",
        "unicode-width",
        "unicode-segmentation",
        "thiserror",
    ] {
        assert!(dependencies.contains_key(required), "missing {required}");
    }
    assert!(!dependencies.contains_key("colored"));
    assert_eq!(dependencies["console"].as_str(), Some("=0.16.4"));
    let indicatif = dependencies["indicatif"]
        .as_table()
        .expect("indicatif dependency");
    assert_eq!(indicatif["version"].as_str(), Some("0.18.6"));
    assert_eq!(indicatif["optional"].as_bool(), Some(true));
    assert_eq!(indicatif["default-features"].as_bool(), Some(false));
    assert_eq!(
        indicatif["features"]
            .as_array()
            .expect("indicatif features")
            .iter()
            .map(|feature| feature.as_str().expect("indicatif feature"))
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["unicode-width"])
    );
    let laidout = dependencies["laidout"]
        .as_table()
        .expect("laidout dependency");
    assert_eq!(laidout["version"].as_str(), Some("=0.4.0"));
    assert_eq!(laidout["path"].as_str(), Some("../laidout"));
    assert!(
        manifest["dev-dependencies"]
            .as_table()
            .expect("dev-dependencies table")
            .contains_key("proptest")
    );
}

#[test]
fn tree_sitter_package_contract_is_publishable_and_exact() {
    let root = Path::new("../termosaic-tree-sitter");
    let manifest = read_toml(&root.join("Cargo.toml"));
    let package = manifest["package"].as_table().expect("package table");
    assert_eq!(package["name"].as_str(), Some("termosaic-tree-sitter"));
    assert_eq!(package["version"].as_str(), Some("0.3.0"));
    assert_eq!(package["rust-version"].as_str(), Some("1.88"));
    assert_eq!(package["license"].as_str(), Some("MIT"));
    assert_eq!(package["readme"].as_str(), Some("README.md"));
    assert_eq!(
        package["repository"].as_str(),
        Some("https://github.com/bryanmatteson/termosaic")
    );
    assert!(root.join("README.md").is_file());
    assert!(root.join("LICENSE").is_file());

    let dependencies = manifest["dependencies"]
        .as_table()
        .expect("dependencies table");
    let termosaic = dependencies["termosaic"]
        .as_table()
        .expect("termosaic dependency");
    assert_eq!(termosaic["version"].as_str(), Some("0.4.0"));
    assert_eq!(termosaic["path"].as_str(), Some("../termosaic"));
    assert_eq!(termosaic["default-features"].as_bool(), Some(false));
    assert_eq!(dependencies["tree-sitter"].as_str(), Some("0.26.11"));
    assert_eq!(
        dependencies["tree-sitter-highlight"].as_str(),
        Some("0.26.11")
    );
}

#[test]
fn ratatui_package_contract_is_publishable_and_exact() {
    let root = Path::new("../termosaic-ratatui");
    let manifest = read_toml(&root.join("Cargo.toml"));
    let package = manifest["package"].as_table().expect("package table");
    assert_eq!(package["name"].as_str(), Some("termosaic-ratatui"));
    assert_eq!(package["version"].as_str(), Some("0.3.0"));
    assert_eq!(package["rust-version"].as_str(), Some("1.88"));
    assert_eq!(package["license"].as_str(), Some("MIT"));
    assert_eq!(package["readme"].as_str(), Some("README.md"));
    assert_eq!(
        package["repository"].as_str(),
        Some("https://github.com/bryanmatteson/termosaic")
    );
    assert!(root.join("README.md").is_file());
    assert!(root.join("LICENSE").is_file());

    let dependencies = manifest["dependencies"]
        .as_table()
        .expect("dependencies table");
    let termosaic = dependencies["termosaic"]
        .as_table()
        .expect("termosaic dependency");
    assert_eq!(termosaic["version"].as_str(), Some("0.4.0"));
    assert_eq!(termosaic["path"].as_str(), Some("../termosaic"));
    assert_eq!(termosaic["default-features"].as_bool(), Some(false));
    assert_eq!(dependencies["ratatui-core"].as_str(), Some("0.1.2"));
}

#[test]
fn benchmark_transition_parser_is_document_aware() {
    let source =
        fs::read_to_string("benches/support/harness_v1.rs").expect("read benchmark harness");
    assert!(source.contains("toml::from_str(&transition_text)"));
    assert!(!source.contains("let transition: toml::Value = fs::read_to_string"));
    assert!(source.contains("ad6efdf944adc19a1a883e15a1404b9259aeed72:crates/termosaic/src"));
    assert!(
        source.contains("ad6efdf944adc19a1a883e15a1404b9259aeed72:crates/termosaic/Cargo.toml")
    );
    let production_identity = source
        .split_once("fn production_source_digest")
        .expect("production source identity function")
        .1
        .split_once("fn sha256_path")
        .expect("bounded production source identity function")
        .0;
    assert!(!production_identity.contains("\"HEAD:crates/termosaic/src\""));
    assert!(!production_identity.contains("\"HEAD:crates/termosaic/Cargo.toml\""));

    let release_contract = read_toml(Path::new("release/benchmark-contract-0.4.toml"));
    assert_eq!(release_contract["schema_version"].as_integer(), Some(1));
    assert_eq!(release_contract["package"].as_str(), Some("termosaic"));
    assert_eq!(release_contract["release"].as_str(), Some("0.4.0"));
    assert_eq!(
        release_contract["limits"]["median_ns_ratio"].as_float(),
        Some(1.15)
    );
    assert_eq!(
        release_contract["limits"]["case_peak_live_ratio"].as_float(),
        Some(1.30)
    );

    let transition = read_toml(Path::new("docs/benchmark-dependency-transition-0.4.toml"));
    assert_eq!(transition["schema_version"].as_integer(), Some(1));
    assert_eq!(transition["candidate_version"].as_str(), Some("0.4.0"));
    assert!(
        transition["direct_change"]
            .as_array()
            .is_some_and(|changes| !changes.is_empty())
    );
}

#[test]
fn public_api_exposes_only_the_declared_dependency_surface() {
    let mut offenses = Vec::new();
    for path in rust_sources(Path::new("src")) {
        let source = fs::read_to_string(&path).expect("read source");
        let syntax = syn::parse_file(&source).expect("parse source");
        collect_public_backend_leaks(&path, &syntax.items, &mut offenses);
    }
    assert!(offenses.is_empty(), "{}", offenses.join("\n"));
}

#[test]
fn laidout_is_a_complete_namespaced_crate_reexport() {
    let doc: termosaic::laidout::Doc<()> =
        termosaic::laidout::Doc::group(termosaic::laidout::Doc::concat([
            termosaic::laidout::Doc::text("release"),
            termosaic::laidout::Doc::line(),
            termosaic::laidout::Doc::text("ready"),
        ]));
    let direct: laidout::Doc<()> = doc;
    let options =
        termosaic::laidout::RenderOptions::new(std::num::NonZeroU32::new(80).expect("nonzero"));
    let rendered = termosaic::laidout::render(&direct, options).expect("render through re-export");
    assert_eq!(rendered.text(), "release ready");

    let _: termosaic::laidout::prelude::Doc<()> = direct;

    #[cfg(feature = "laidout-research")]
    let _: std::rc::Rc<termosaic::laidout::research::Out> =
        termosaic::laidout::research::out_empty();
}

#[test]
fn invalid_fixture_matches_the_public_error_vocabulary() {
    let matrix = read_toml(Path::new(INVALID_CASES_PATH));
    assert_eq!(matrix["schema_version"].as_integer(), Some(1));
    let cases = matrix["case"].as_array().expect("invalid case array");
    let mut ids = BTreeSet::new();
    let mut covered = BTreeSet::new();
    for case in cases {
        let case = case.as_table().expect("invalid case table");
        assert!(ids.insert(case["id"].as_str().expect("case id")));
        assert!(!case["trigger"].as_str().expect("case trigger").is_empty());
        covered.insert(case["error"].as_str().expect("case error").to_owned());
    }

    let mut public_variants = BTreeSet::new();
    for path in rust_sources(Path::new("src")) {
        let source = fs::read_to_string(&path).expect("read source");
        let syntax = syn::parse_file(&source).expect("parse source");
        collect_error_variants(&syntax.items, &mut public_variants);
    }
    assert!(!public_variants.is_empty());
    for forbidden in ["Other", "Unknown"] {
        assert!(
            !public_variants
                .iter()
                .any(|variant| variant.ends_with(&format!("::{forbidden}")))
        );
    }
    assert_eq!(public_variants, covered);

    let corpus = rust_corpus(Path::new("."));
    assert!(corpus.contains("console-invalid-cases.toml"));
}

#[test]
fn color_vectors_match_an_independent_reference() {
    let matrix = read_toml(Path::new(COLOR_CASES_PATH));
    assert_eq!(matrix["schema_version"].as_integer(), Some(1));
    let required = BTreeSet::from([
        "black-endpoint",
        "white-endpoint",
        "cube-exact",
        "gray-exact",
        "cube-gray-boundary-low",
        "cube-gray-boundary-high",
        "lowest-index-tie",
    ]);
    let mut ids = BTreeSet::new();
    for case in matrix["case"].as_array().expect("color case array") {
        let case = case.as_table().expect("color case table");
        let id = case["id"].as_str().expect("color case id");
        assert!(ids.insert(id));
        let red = u8::try_from(case["red"].as_integer().expect("red")).expect("red range");
        let green = u8::try_from(case["green"].as_integer().expect("green")).expect("green range");
        let blue = u8::try_from(case["blue"].as_integer().expect("blue")).expect("blue range");
        let expected = u8::try_from(case["expected_index"].as_integer().expect("expected index"))
            .expect("expected index range");
        assert_eq!(reference_ansi256(red, green, blue), expected, "{id}");
    }
    assert!(required.is_subset(&ids));

    let corpus = rust_corpus(Path::new("."));
    assert!(corpus.contains("console-color-quantization.toml"));
}

#[test]
fn ansi_matrix_is_pinned_to_the_exact_private_oracle() {
    let matrix = read_toml(Path::new(ANSI_MATRIX_PATH));
    assert_eq!(matrix["schema_version"].as_integer(), Some(1));
    assert_eq!(matrix["oracle_package"].as_str(), Some("console"));
    assert_eq!(matrix["oracle_version"].as_str(), Some("0.16.4"));
    assert_eq!(matrix["ansi_foregrounds"].as_integer(), Some(16));
    assert_eq!(matrix["attribute_combinations"].as_integer(), Some(8));
    assert_eq!(matrix["rgb_vectors"].as_integer(), Some(9));

    let manifest = read_toml(Path::new("Cargo.toml"));
    assert_eq!(
        manifest["dependencies"]["console"].as_str(),
        Some("=0.16.4")
    );
    assert!(rust_corpus(Path::new(".")).contains("console-ansi-style-matrix.toml"));
}

fn read_toml(path: &Path) -> toml::Value {
    let source = fs::read_to_string(path).expect("read TOML fixture");
    toml::from_str(&source).expect("parse TOML fixture")
}

fn rust_sources(root: &Path) -> Vec<PathBuf> {
    WalkDir::new(root)
        .into_iter()
        .map(|entry| entry.expect("walk source tree"))
        .filter(|entry| {
            entry.file_type().is_file()
                && entry.path().extension().and_then(|value| value.to_str()) == Some("rs")
        })
        .map(|entry| entry.into_path())
        .collect()
}

fn rust_corpus(root: &Path) -> String {
    rust_sources(root)
        .into_iter()
        .map(|path| fs::read_to_string(path).expect("read Rust corpus"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn collect_public_backend_leaks(path: &Path, items: &[Item], offenses: &mut Vec<String>) {
    for item in items {
        match item {
            Item::Fn(value) if is_public(&value.vis) => {
                check_backend_debug(path, &value.sig, offenses)
            }
            Item::Struct(value) if is_public(&value.vis) => {
                for field in &value.fields {
                    if is_public(&field.vis) {
                        check_backend_debug(path, &field.ty, offenses);
                    }
                }
            }
            Item::Enum(value) if is_public(&value.vis) => {
                check_backend_debug(path, value, offenses)
            }
            Item::Type(value) if is_public(&value.vis) => {
                check_backend_debug(path, value, offenses)
            }
            Item::Trait(value) if is_public(&value.vis) => {
                check_backend_debug(path, value, offenses)
            }
            Item::Union(value) if is_public(&value.vis) => {
                check_backend_debug(path, value, offenses)
            }
            Item::Const(value) if is_public(&value.vis) => {
                check_backend_debug(path, &value.ty, offenses)
            }
            Item::Static(value) if is_public(&value.vis) => {
                check_backend_debug(path, &value.ty, offenses)
            }
            Item::Use(value) if is_public(&value.vis) => {
                check_backend_debug(path, &value.tree, offenses)
            }
            Item::Impl(value) => {
                for impl_item in &value.items {
                    match impl_item {
                        syn::ImplItem::Fn(method) if is_public(&method.vis) => {
                            check_backend_debug(path, &method.sig, offenses);
                        }
                        syn::ImplItem::Const(constant) if is_public(&constant.vis) => {
                            check_backend_debug(path, &constant.ty, offenses);
                        }
                        syn::ImplItem::Type(ty) if is_public(&ty.vis) => {
                            check_backend_debug(path, &ty.ty, offenses);
                        }
                        _ => {}
                    }
                }
            }
            Item::Mod(module) => {
                if let Some((_, nested)) = &module.content {
                    collect_public_backend_leaks(path, nested, offenses);
                }
            }
            _ => {}
        }
    }
}

fn is_public(visibility: &Visibility) -> bool {
    matches!(visibility, Visibility::Public(_))
}

fn check_backend_debug(path: &Path, value: &impl std::fmt::Debug, offenses: &mut Vec<String>) {
    let rendered = format!("{value:?}");
    for backend in ["console", "indicatif", "comfy_table", "serde_json"] {
        if rendered.contains(&format!("Ident({backend})")) {
            offenses.push(format!(
                "{}: public signature names private backend `{backend}`",
                path.display()
            ));
        }
    }
}

fn collect_error_variants(items: &[Item], variants: &mut BTreeSet<String>) {
    for item in items {
        match item {
            Item::Enum(value)
                if is_public(&value.vis) && value.ident.to_string().ends_with("Error") =>
            {
                for variant in &value.variants {
                    variants.insert(format!("{}::{}", value.ident, variant.ident));
                }
            }
            Item::Mod(module) => {
                if let Some((_, nested)) = &module.content {
                    collect_error_variants(nested, variants);
                }
            }
            _ => {}
        }
    }
}

fn reference_ansi256(red: u8, green: u8, blue: u8) -> u8 {
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let mut best = (u64::MAX, u8::MAX);
    for (index, (candidate_red, candidate_green, candidate_blue)) in CUBE
        .iter()
        .flat_map(|red| {
            CUBE.iter()
                .flat_map(move |green| CUBE.iter().map(move |blue| (*red, *green, *blue)))
        })
        .enumerate()
    {
        let palette_index = 16 + index as u8;
        let distance = red_mean_distance(
            red,
            green,
            blue,
            candidate_red,
            candidate_green,
            candidate_blue,
        );
        best = best.min((distance, palette_index));
    }
    for gray_index in 0..24u8 {
        let value = 8 + 10 * gray_index;
        let palette_index = 232 + gray_index;
        let distance = red_mean_distance(red, green, blue, value, value, value);
        best = best.min((distance, palette_index));
    }
    best.1
}

fn red_mean_distance(
    red: u8,
    green: u8,
    blue: u8,
    candidate_red: u8,
    candidate_green: u8,
    candidate_blue: u8,
) -> u64 {
    let red_mean = (u64::from(red) + u64::from(candidate_red)) / 2;
    let red_delta = i64::from(red) - i64::from(candidate_red);
    let green_delta = i64::from(green) - i64::from(candidate_green);
    let blue_delta = i64::from(blue) - i64::from(candidate_blue);
    let red_squared = red_delta.unsigned_abs().pow(2);
    let green_squared = green_delta.unsigned_abs().pow(2);
    let blue_squared = blue_delta.unsigned_abs().pow(2);
    (((512 + red_mean) * red_squared) >> 8)
        + 4 * green_squared
        + (((767 - red_mean) * blue_squared) >> 8)
}
