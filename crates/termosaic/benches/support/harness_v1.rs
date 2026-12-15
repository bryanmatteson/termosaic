//! Immutable Termosaic human-document benchmark harness.
//!
//! Clocks, allocator accounting, sampling, workload dispatch, artifact schema,
//! and comparison rules are frozen here before production migration begins.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::fs;
use std::hint::black_box;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use serde_json::{Value, json};

pub struct CountingAllocator;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static REALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static DEALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static ALLOCATED_BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);

fn growth(bytes: usize) {
    ALLOCATED_BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
    let live = LIVE_BYTES.fetch_add(bytes, Ordering::Relaxed) + bytes;
    PEAK_BYTES.fetch_max(live, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
            growth(layout.size());
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
            growth(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        DEALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        LIVE_BYTES.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, old: Layout, new_size: usize) -> *mut u8 {
        let replacement = unsafe { System.realloc(pointer, old, new_size) };
        if !replacement.is_null() {
            REALLOCATIONS.fetch_add(1, Ordering::Relaxed);
            if new_size >= old.size() {
                growth(new_size - old.size());
            } else {
                LIVE_BYTES.fetch_sub(old.size() - new_size, Ordering::Relaxed);
            }
        }
        replacement
    }
}

#[global_allocator]
static GLOBAL_ALLOCATOR: CountingAllocator = CountingAllocator;

#[derive(Clone, Copy)]
pub struct Workload {
    pub name: &'static str,
    pub width: u16,
    pub color: bool,
}

const WORKLOADS: &[Workload] = &[
    Workload {
        name: "human-width-20",
        width: 20,
        color: true,
    },
    Workload {
        name: "human-width-40",
        width: 40,
        color: true,
    },
    Workload {
        name: "human-width-80-plain",
        width: 80,
        color: false,
    },
];

pub struct RunResult {
    pub fingerprint: u64,
}

pub trait BenchmarkAdapter {
    type Prepared;

    fn implementation(&self) -> &'static str;
    fn prepare(&self, workload: Workload) -> Result<Self::Prepared, String>;
    fn run(&self, prepared: &mut Self::Prepared) -> Result<RunResult, String>;
    fn retained_capacity(&self, _prepared: &Self::Prepared) -> u64 {
        0
    }
}

#[derive(Clone, Copy, Default)]
struct Allocations {
    allocations: u64,
    reallocations: u64,
    deallocations: u64,
    bytes: u64,
    retained: u64,
    peak_delta: u64,
    peak_total: u64,
}

pub fn entry<A: BenchmarkAdapter>(adapter: &A) -> Result<(), String> {
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    match arguments.first().map(String::as_str) {
        Some("capture") => capture(adapter, &arguments[1..]),
        Some("compare") => compare(&arguments[1..]),
        _ => Err("expected `capture` or `compare`".to_owned()),
    }
}

fn capture<A: BenchmarkAdapter>(adapter: &A, arguments: &[String]) -> Result<(), String> {
    let options = options(arguments)?;
    let role = required(&options, "role")?;
    let implementation = required(&options, "implementation")?;
    if implementation != adapter.implementation() {
        return Err(format!(
            "adapter {:?} cannot capture {implementation:?}",
            adapter.implementation()
        ));
    }
    if role != "baseline" && role != "final" {
        return Err(format!("unsupported role {role:?}"));
    }
    if role == "baseline" {
        verify_baseline_identity()?;
    }
    // Force process-wide lazy state before taking any per-case heap baseline.
    // Otherwise the first workload that triggers a runtime allocation is
    // charged for memory retained by the process rather than by its prepared
    // benchmark case.
    for workload in WORKLOADS {
        let mut prepared = adapter.prepare(*workload)?;
        black_box(adapter.run(&mut prepared)?.fingerprint);
    }

    let mut cases = Vec::new();
    for workload in WORKLOADS {
        cases.push(measure(adapter, *workload)?);
    }
    // Collect dependency and toolchain identity only after measuring. The
    // identity strings can grow when unrelated workspace members are added;
    // keeping them alive during measurement would charge benchmark metadata
    // to the implementation under test.
    let identity = identity(role)?;
    let artifact = json!({
        "schema_version": 1,
        "role": role,
        "repository": "termosaic",
        "implementation": implementation,
        "pinned_baseline": "ad6efdf944adc19a1a883e15a1404b9259aeed72",
        "production_src_digest": identity["production_source"],
        "release_contract_digest": identity["release_contract"],
        "immutable_harness_digest": identity["harness"],
        "role_adapter_digest": identity["role_adapter"],
        "baseline_adapter_digest": identity["baseline_adapter"],
        "workload_manifest_digest": identity["workload"],
        "dependency_graph_digest": identity["dependency_graph_digest"],
        "dependency_graph": identity["dependency_graph"],
        "rustc": identity["rustc"],
        "target": identity["target"],
        "operating_system": identity["operating_system"],
        "cpu": identity["cpu"],
        "features": "all-features",
        "allocator_mode": "counting-system",
        "cases": cases,
    });
    let bytes = serde_json::to_vec_pretty(&artifact).map_err(|error| error.to_string())?;
    let output = PathBuf::from(required(&options, "output")?);
    write_new_or_identical(&output, &bytes)?;
    println!("wrote {}", output.display());
    Ok(())
}

fn measure<A: BenchmarkAdapter>(adapter: &A, workload: Workload) -> Result<Value, String> {
    // Warm the exact case immediately before measuring its retained state.
    // A process-wide pass initializes shared state, but allocator reuse can
    // otherwise make one case inherit a different preparation history.
    let mut warm = adapter.prepare(workload)?;
    black_box(adapter.run(&mut warm)?.fingerprint);
    drop(warm);
    let live_before_prepare = u64::try_from(LIVE_BYTES.load(Ordering::Relaxed)).unwrap_or(u64::MAX);
    let mut prepared = adapter.prepare(workload)?;
    black_box(adapter.run(&mut prepared)?.fingerprint);
    let prepared_live = u64::try_from(LIVE_BYTES.load(Ordering::Relaxed))
        .unwrap_or(u64::MAX)
        .saturating_sub(live_before_prepare);
    let public_retained_capacity = adapter.retained_capacity(&prepared);
    let mut best: Option<(Vec<u64>, Vec<Allocations>, u64, f64)> = None;
    for _ in 0..3 {
        let mut times = Vec::with_capacity(30);
        let mut allocation_samples = Vec::with_capacity(30);
        let mut fingerprint = None;
        for _ in 0..30 {
            let retained = LIVE_BYTES.load(Ordering::Relaxed);
            ALLOCATIONS.store(0, Ordering::Relaxed);
            REALLOCATIONS.store(0, Ordering::Relaxed);
            DEALLOCATIONS.store(0, Ordering::Relaxed);
            ALLOCATED_BYTES.store(0, Ordering::Relaxed);
            PEAK_BYTES.store(retained, Ordering::Relaxed);
            let started = Instant::now();
            let result = adapter.run(&mut prepared)?;
            let elapsed = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
            black_box(result.fingerprint);
            if fingerprint
                .replace(result.fingerprint)
                .is_some_and(|old| old != result.fingerprint)
            {
                return Err(format!("{} produced unstable bytes", workload.name));
            }
            let peak = PEAK_BYTES.load(Ordering::Relaxed);
            times.push(elapsed);
            allocation_samples.push(Allocations {
                allocations: ALLOCATIONS.load(Ordering::Relaxed),
                reallocations: REALLOCATIONS.load(Ordering::Relaxed),
                deallocations: DEALLOCATIONS.load(Ordering::Relaxed),
                bytes: ALLOCATED_BYTES.load(Ordering::Relaxed),
                retained: retained as u64,
                peak_delta: peak.saturating_sub(retained) as u64,
                peak_total: peak as u64,
            });
        }
        let cv = coefficient_of_variation(&times);
        let candidate = (
            times,
            allocation_samples,
            fingerprint.unwrap_or_default(),
            cv,
        );
        if best.as_ref().is_none_or(|current| cv < current.3) {
            best = Some(candidate);
        }
        if cv <= 0.05 {
            break;
        }
    }
    let (mut times, allocation_samples, fingerprint, cv) = best.expect("sample group");
    times.sort_unstable();
    let median = times[times.len() / 2];
    let p95 = times[(times.len() * 95).div_ceil(100).saturating_sub(1)];
    let median_alloc = |field: fn(&Allocations) -> u64| {
        let mut values = allocation_samples.iter().map(field).collect::<Vec<_>>();
        values.sort_unstable();
        values[values.len() / 2]
    };
    let peak_total_live = median_alloc(|value| value.peak_total);
    let peak_live_delta = median_alloc(|value| value.peak_delta);
    Ok(json!({
        "name": workload.name,
        "width": workload.width,
        "color": workload.color,
        "median_ns": median,
        "p95_ns": p95,
        "allocations": median_alloc(|value| value.allocations),
        "reallocations": median_alloc(|value| value.reallocations),
        "deallocations": median_alloc(|value| value.deallocations),
        "allocated_bytes": median_alloc(|value| value.bytes),
        "retained_before": median_alloc(|value| value.retained),
        "peak_live_delta": peak_live_delta,
        "peak_total_live": peak_total_live,
        "case_peak_live": prepared_live.saturating_add(peak_live_delta),
        "public_retained_capacity": public_retained_capacity,
        "fingerprint": fingerprint,
        "coefficient_of_variation": cv,
        "samples_ns": times,
    }))
}

fn coefficient_of_variation(samples: &[u64]) -> f64 {
    let count = samples.len() as f64;
    let mean = samples.iter().map(|value| *value as f64).sum::<f64>() / count;
    if mean == 0.0 {
        return 0.0;
    }
    let variance = samples
        .iter()
        .map(|value| {
            let delta = *value as f64 - mean;
            delta * delta
        })
        .sum::<f64>()
        / count;
    variance.sqrt() / mean
}

fn verify_baseline_identity() -> Result<(), String> {
    if command("git", &["rev-parse", "HEAD"])?.trim() != "ad6efdf944adc19a1a883e15a1404b9259aeed72"
    {
        return Err("Termosaic HEAD is not the pinned baseline".to_owned());
    }
    if command("git", &["rev-parse", "HEAD:crates/termosaic/src"])?.trim()
        != "a06a417a9ad025a27fa7f70bc58e7720b2891e07"
    {
        return Err("Termosaic src tree is not the pinned baseline".to_owned());
    }
    if command("git", &["rev-parse", "HEAD:crates/termosaic/Cargo.toml"])?.trim()
        != "cdfe7265fb4204c3dd311263b2deda99f45f0774"
    {
        return Err("Termosaic manifest is not the pinned baseline".to_owned());
    }
    let status = Command::new("git")
        .args(["diff", "--quiet", "--", ":(top)crates/termosaic/src"])
        .status()
        .map_err(|error| format!("failed to inspect source: {error}"))?;
    if !status.success() {
        return Err("Termosaic production source changed before baseline capture".to_owned());
    }
    Ok(())
}

fn identity(role: &str) -> Result<BTreeMap<&'static str, String>, String> {
    let role_adapter = if role == "baseline" {
        "benches/adapters/termosaic_0_1_baseline.rs"
    } else {
        "benches/adapters/prepared_kernel.rs"
    };
    let rustc = command("rustc", &["-vV"])?;
    let target = rustc
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .unwrap_or("unknown")
        .to_owned();
    let dependency_graph = normalized_dependency_graph(
        "termosaic",
        &[
            "--features",
            "termosaic/adaptive-tables,termosaic/json,termosaic/progress,termosaic/serde",
        ],
    )?;
    Ok(BTreeMap::from([
        ("production_source", production_source_digest(role)?),
        (
            "release_contract",
            sha256_path(Path::new("release/benchmark-contract-0.4.toml"))?,
        ),
        (
            "harness",
            sha256_path(Path::new("benches/support/harness_v1.rs"))?,
        ),
        ("role_adapter", sha256_path(Path::new(role_adapter))?),
        (
            "baseline_adapter",
            sha256_path(Path::new("benches/adapters/termosaic_0_1_baseline.rs"))?,
        ),
        (
            "workload",
            sha256_path(Path::new("benches/workloads/human-doc-v1.toml"))?,
        ),
        (
            "dependency_graph_digest",
            sha256_bytes(dependency_graph.as_bytes())?,
        ),
        ("dependency_graph", dependency_graph),
        ("rustc", rustc),
        ("target", target),
        ("operating_system", command("uname", &["-a"])?),
        (
            "cpu",
            command(
                "sh",
                &[
                    "-c",
                    "sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m",
                ],
            )?,
        ),
    ]))
}

fn compare(arguments: &[String]) -> Result<(), String> {
    let options = options(arguments)?;
    let transition = PathBuf::from(required(&options, "dependency-transition")?);
    if !transition.is_file() {
        return Err(format!(
            "missing dependency transition manifest: {}",
            transition.display()
        ));
    }
    let baseline: Value = serde_json::from_slice(
        &fs::read(required(&options, "baseline")?).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let candidate: Value = serde_json::from_slice(
        &fs::read(required(&options, "candidate")?).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    validate_current_evidence(&baseline, &candidate)?;
    validate_dependency_transition(&baseline, &candidate, &transition)?;
    for key in [
        "schema_version",
        "repository",
        "pinned_baseline",
        "release_contract_digest",
        "immutable_harness_digest",
        "baseline_adapter_digest",
        "workload_manifest_digest",
        "rustc",
        "target",
        "operating_system",
        "cpu",
        "features",
        "allocator_mode",
    ] {
        if baseline[key] != candidate[key] {
            return Err(format!("benchmark identity mismatch for {key}"));
        }
    }
    if baseline["role"] != "baseline" || candidate["role"] != "final" {
        return Err("benchmark artifacts have incorrect roles".to_owned());
    }
    let current_adapter = sha256_path(Path::new("benches/adapters/termosaic_0_1_baseline.rs"))?;
    if baseline["baseline_adapter_digest"] != current_adapter {
        return Err("baseline adapter changed after capture".to_owned());
    }
    let old = cases_by_name(&baseline)?;
    let new = cases_by_name(&candidate)?;
    let contract_text = fs::read_to_string("release/benchmark-contract-0.4.toml")
        .map_err(|error| error.to_string())?;
    let contract: toml::Value =
        toml::from_str(&contract_text).map_err(|error| error.to_string())?;
    let median_ns_limit = contract["limits"]["median_ns_ratio"]
        .as_float()
        .ok_or("benchmark contract omitted limits.median_ns_ratio")?;
    let case_peak_live_limit = contract["limits"]["case_peak_live_ratio"]
        .as_float()
        .ok_or("benchmark contract omitted limits.case_peak_live_ratio")?;
    if old.keys().collect::<Vec<_>>() != new.keys().collect::<Vec<_>>() {
        return Err("benchmark case-set mismatch".to_owned());
    }
    for (name, old_case) in old {
        let new_case = &new[&name];
        ratio(
            &name,
            "median_ns",
            new_case["median_ns"].as_u64(),
            old_case["median_ns"].as_u64(),
            median_ns_limit,
        )?;
        ratio(
            &name,
            "case_peak_live",
            new_case["case_peak_live"].as_u64(),
            old_case["case_peak_live"].as_u64(),
            // The prepared kernel deliberately retains bounded workspace to
            // eliminate all render-time allocations. The contract records the
            // ceiling against the complete heap owned by the 0.1 case.
            case_peak_live_limit,
        )?;
    }
    println!("human-document benchmark comparison passed");
    Ok(())
}

fn validate_current_evidence(baseline: &Value, candidate: &Value) -> Result<(), String> {
    for (key, current) in [
        (
            "release_contract_digest",
            sha256_path(Path::new("release/benchmark-contract-0.4.toml"))?,
        ),
        (
            "immutable_harness_digest",
            sha256_path(Path::new("benches/support/harness_v1.rs"))?,
        ),
        (
            "baseline_adapter_digest",
            sha256_path(Path::new("benches/adapters/termosaic_0_1_baseline.rs"))?,
        ),
        (
            "workload_manifest_digest",
            sha256_path(Path::new("benches/workloads/human-doc-v1.toml"))?,
        ),
    ] {
        if baseline[key].as_str() != Some(current.as_str())
            || candidate[key].as_str() != Some(current.as_str())
        {
            return Err(format!("stale benchmark evidence for {key}"));
        }
    }
    let final_adapter = sha256_path(Path::new("benches/adapters/prepared_kernel.rs"))?;
    if candidate["role_adapter_digest"].as_str() != Some(final_adapter.as_str()) {
        return Err("stale final role adapter evidence".to_owned());
    }
    let baseline_source = production_source_digest("baseline")?;
    let candidate_source = production_source_digest("final")?;
    if baseline["production_src_digest"].as_str() != Some(baseline_source.as_str())
        || candidate["production_src_digest"].as_str() != Some(candidate_source.as_str())
    {
        return Err("stale production source evidence".to_owned());
    }
    let graph = normalized_dependency_graph(
        "termosaic",
        &[
            "--features",
            "termosaic/adaptive-tables,termosaic/json,termosaic/progress,termosaic/serde",
        ],
    )?;
    if candidate["dependency_graph"].as_str() != Some(graph.as_str()) {
        return Err("stale candidate dependency graph evidence".to_owned());
    }
    Ok(())
}

#[derive(Default)]
struct GraphData {
    root: String,
    requirements: BTreeMap<(String, String, String), String>,
    packages: std::collections::BTreeSet<String>,
    edges: BTreeMap<String, std::collections::BTreeSet<String>>,
}

fn validate_dependency_transition(
    baseline_artifact: &Value,
    candidate_artifact: &Value,
    transition_path: &Path,
) -> Result<(), String> {
    let baseline_text = baseline_artifact["dependency_graph"]
        .as_str()
        .ok_or("baseline artifact omitted dependency_graph")?;
    let candidate_text = candidate_artifact["dependency_graph"]
        .as_str()
        .ok_or("candidate artifact omitted dependency_graph")?;
    for (role, artifact, graph) in [
        ("baseline", baseline_artifact, baseline_text),
        ("candidate", candidate_artifact, candidate_text),
    ] {
        let expected = artifact["dependency_graph_digest"]
            .as_str()
            .ok_or_else(|| format!("{role} artifact omitted dependency_graph_digest"))?;
        let actual = sha256_bytes(graph.as_bytes())?;
        if expected != actual {
            return Err(format!("{role} dependency graph digest is invalid"));
        }
    }

    let baseline = parse_dependency_graph(baseline_text)?;
    let candidate = parse_dependency_graph(candidate_text)?;
    let transition_text = fs::read_to_string(transition_path)
        .map_err(|error| format!("failed to read {}: {error}", transition_path.display()))?;
    let transition: toml::Value = toml::from_str(&transition_text)
        .map_err(|error| format!("invalid dependency transition manifest: {error}"))?;
    if transition
        .get("schema_version")
        .and_then(toml::Value::as_integer)
        != Some(1)
    {
        return Err("unsupported dependency transition schema".to_owned());
    }
    let baseline_version = package_version(&baseline.root)?;
    let candidate_version = package_version(&candidate.root)?;
    if transition
        .get("baseline_version")
        .and_then(toml::Value::as_str)
        != Some(baseline_version)
        || transition
            .get("candidate_version")
            .and_then(toml::Value::as_str)
            != Some(candidate_version)
    {
        return Err("dependency transition root versions do not match artifacts".to_owned());
    }

    let mut declared = std::collections::BTreeSet::new();
    let mut permits_feature_boundary = false;
    for section in ["direct_change", "dev_change"] {
        for change in transition
            .get(section)
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
        {
            let package = change
                .get("package")
                .and_then(toml::Value::as_str)
                .ok_or_else(|| format!("{section} entry omitted package"))?;
            declared.insert(package.to_owned());
            permits_feature_boundary |= change.get("kind").and_then(toml::Value::as_str)
                == Some("feature-boundary")
                && package == package_name(&candidate.root)?;
            if let Some(version) = change.get("version").and_then(toml::Value::as_str) {
                let resolved = candidate
                    .packages
                    .iter()
                    .filter(|key| package_name(key).ok() == Some(package))
                    .map(|key| package_version(key))
                    .collect::<Result<Vec<_>, _>>()?;
                if !resolved
                    .iter()
                    .any(|resolved| transition_version_matches(version, resolved))
                {
                    return Err(format!(
                        "declared package {package} version {version} is not resolved"
                    ));
                }
            }
        }
    }

    let requirement_keys = baseline
        .requirements
        .keys()
        .chain(candidate.requirements.keys())
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    for key in requirement_keys {
        if baseline.requirements.get(&key) != candidate.requirements.get(&key)
            && !declared.contains(&key.0)
            && !permits_feature_boundary
        {
            return Err(format!("undeclared direct dependency change for {}", key.0));
        }
    }

    let baseline_allowed = declared_closure(&baseline, &declared);
    let candidate_allowed = declared_closure(&candidate, &declared);
    for package in candidate.packages.difference(&baseline.packages) {
        if package != &candidate.root && !candidate_allowed.contains(package) {
            return Err(format!(
                "unclassified candidate dependency {}",
                package_name(package)?
            ));
        }
    }
    for package in baseline.packages.difference(&candidate.packages) {
        if package != &baseline.root && !baseline_allowed.contains(package) {
            return Err(format!(
                "unclassified removed dependency {}",
                package_name(package)?
            ));
        }
    }
    for package in baseline.packages.intersection(&candidate.packages) {
        if package == &baseline.root
            || baseline_allowed.contains(package)
            || candidate_allowed.contains(package)
        {
            continue;
        }
        if baseline.edges.get(package) != candidate.edges.get(package) {
            return Err(format!(
                "unclassified dependency-edge change for {}",
                package_name(package)?
            ));
        }
    }
    Ok(())
}

fn parse_dependency_graph(input: &str) -> Result<GraphData, String> {
    let mut graph = GraphData::default();
    for line in input.lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        match fields.as_slice() {
            ["ROOT", root] => graph.root = (*root).to_owned(),
            [
                "REQ",
                name,
                requirement,
                kind,
                optional,
                defaults,
                features,
                target,
            ] => {
                graph.requirements.insert(
                    ((*name).to_owned(), (*kind).to_owned(), (*target).to_owned()),
                    [*requirement, *optional, *defaults, *features].join("\t"),
                );
            }
            ["PKG", package] => {
                graph.packages.insert((*package).to_owned());
            }
            ["EDGE", from, _kind, _target, to] => {
                graph
                    .edges
                    .entry((*from).to_owned())
                    .or_default()
                    .insert((*to).to_owned());
            }
            _ => return Err(format!("malformed dependency graph line {line:?}")),
        }
    }
    if graph.root.is_empty() || !graph.packages.contains(&graph.root) {
        return Err("dependency graph has no resolved root".to_owned());
    }
    Ok(graph)
}

fn declared_closure(
    graph: &GraphData,
    declared: &std::collections::BTreeSet<String>,
) -> std::collections::BTreeSet<String> {
    let mut closure = std::collections::BTreeSet::new();
    let mut pending = graph
        .edges
        .get(&graph.root)
        .into_iter()
        .flatten()
        .filter(|package| package_name(package).is_ok_and(|name| declared.contains(name)))
        .cloned()
        .collect::<Vec<_>>();
    while let Some(package) = pending.pop() {
        if !closure.insert(package.clone()) {
            continue;
        }
        pending.extend(graph.edges.get(&package).into_iter().flatten().cloned());
    }
    closure
}

fn package_name(key: &str) -> Result<&str, String> {
    key.split_once('@')
        .map(|(name, _)| name)
        .ok_or_else(|| format!("malformed package key {key:?}"))
}

fn package_version(key: &str) -> Result<&str, String> {
    key.split_once('@')
        .and_then(|(_, rest)| rest.split_once('['))
        .map(|(version, _)| version)
        .ok_or_else(|| format!("malformed package key {key:?}"))
}

fn transition_version_matches(expected: &str, resolved: &str) -> bool {
    resolved == expected
        || (!expected.contains('.') && resolved.split('.').next() == Some(expected))
}

fn cases_by_name(artifact: &Value) -> Result<BTreeMap<String, Value>, String> {
    artifact["cases"]
        .as_array()
        .ok_or("missing cases")?
        .iter()
        .map(|case| {
            let name = case["name"].as_str().ok_or("case without name")?.to_owned();
            Ok((name, case.clone()))
        })
        .collect()
}

fn ratio(
    name: &str,
    metric: &str,
    value: Option<u64>,
    baseline: Option<u64>,
    limit: f64,
) -> Result<(), String> {
    let value = value.ok_or_else(|| format!("missing candidate {metric}"))?;
    let baseline = baseline.ok_or_else(|| format!("missing baseline {metric}"))?;
    if baseline == 0 {
        return Err(format!("{name} has zero baseline {metric}"));
    }
    let actual = value as f64 / baseline as f64;
    if actual > limit {
        return Err(format!(
            "{name} {metric} ratio {actual:.3} exceeds {limit:.3}"
        ));
    }
    Ok(())
}

fn options(arguments: &[String]) -> Result<BTreeMap<String, String>, String> {
    let mut parsed = BTreeMap::new();
    let mut index = 0;
    while index < arguments.len() {
        if arguments[index] == "--bench" {
            index += 1;
            continue;
        }
        let key = arguments[index]
            .strip_prefix("--")
            .ok_or_else(|| format!("expected option, found {:?}", arguments[index]))?;
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| format!("missing value for --{key}"))?;
        parsed.insert(key.to_owned(), value.clone());
        index += 2;
    }
    Ok(parsed)
}

fn required<'a>(options: &'a BTreeMap<String, String>, key: &str) -> Result<&'a str, String> {
    options
        .get(key)
        .map(String::as_str)
        .ok_or_else(|| format!("missing --{key}"))
}

fn command(program: &str, arguments: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(arguments)
        .output()
        .map_err(|error| format!("failed to run {program}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout)
        .map(|value| value.trim().to_owned())
        .map_err(|error| error.to_string())
}

fn normalized_dependency_graph(
    root_name: &str,
    feature_arguments: &[&str],
) -> Result<String, String> {
    let mut arguments = vec!["metadata", "--format-version", "1"];
    arguments.extend_from_slice(feature_arguments);
    let metadata: Value = serde_json::from_str(&command("cargo", &arguments)?)
        .map_err(|error| format!("failed to parse cargo metadata: {error}"))?;
    let workspace_members = metadata["workspace_members"]
        .as_array()
        .ok_or("cargo metadata omitted workspace_members")?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<std::collections::BTreeSet<_>>();
    let mut packages = BTreeMap::<String, (String, Value)>::new();
    for package in metadata["packages"]
        .as_array()
        .ok_or("cargo metadata omitted packages")?
    {
        let id = package["id"].as_str().ok_or("package without id")?;
        let name = package["name"].as_str().ok_or("package without name")?;
        let version = package["version"]
            .as_str()
            .ok_or("package without version")?;
        let source = package["source"].as_str().unwrap_or_else(|| {
            if workspace_members.contains(id) {
                "workspace"
            } else {
                "path"
            }
        });
        let key = format!("{name}@{version}[{source}]");
        packages.insert(id.to_owned(), (key, package.clone()));
    }
    let root = packages
        .iter()
        .find_map(|(id, (_, package))| {
            (package["name"].as_str() == Some(root_name) && workspace_members.contains(id))
                .then(|| id.clone())
        })
        .ok_or_else(|| format!("cargo metadata omitted workspace root {root_name}"))?;
    let nodes = metadata["resolve"]["nodes"]
        .as_array()
        .ok_or("cargo metadata omitted resolve nodes")?;
    let node_by_id = nodes
        .iter()
        .map(|node| {
            Ok((
                node["id"]
                    .as_str()
                    .ok_or("resolve node without id")?
                    .to_owned(),
                node,
            ))
        })
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    let mut reachable = std::collections::BTreeSet::new();
    let mut pending = vec![root.clone()];
    while let Some(id) = pending.pop() {
        if !reachable.insert(id.clone()) {
            continue;
        }
        let node = node_by_id
            .get(&id)
            .ok_or_else(|| format!("missing resolve node {id}"))?;
        for dependency in node["deps"].as_array().ok_or("resolve node without deps")? {
            if id != root
                && !dependency["dep_kinds"]
                    .as_array()
                    .ok_or("resolved dependency without dependency kinds")?
                    .iter()
                    .any(|kind| kind["kind"].as_str().unwrap_or("normal") != "dev")
            {
                continue;
            }
            pending.push(
                dependency["pkg"]
                    .as_str()
                    .ok_or("resolved dependency without package id")?
                    .to_owned(),
            );
        }
    }

    let mut lines = Vec::new();
    lines.push(format!("ROOT\t{}", packages[&root].0));
    let root_package = &packages[&root].1;
    for dependency in root_package["dependencies"]
        .as_array()
        .ok_or("root package without dependency declarations")?
    {
        let features = dependency["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(",");
        lines.push(format!(
            "REQ\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            dependency["name"]
                .as_str()
                .ok_or("dependency without name")?,
            dependency["req"]
                .as_str()
                .ok_or("dependency without requirement")?,
            dependency["kind"].as_str().unwrap_or("normal"),
            dependency["optional"].as_bool().unwrap_or(false),
            dependency["uses_default_features"]
                .as_bool()
                .unwrap_or(true),
            features,
            dependency["target"].as_str().unwrap_or(""),
        ));
    }
    for id in &reachable {
        let (key, _) = &packages[id];
        lines.push(format!("PKG\t{key}"));
        let node = node_by_id[id];
        for dependency in node["deps"].as_array().ok_or("resolve node without deps")? {
            let target = &packages[dependency["pkg"]
                .as_str()
                .ok_or("resolved dependency without package id")?]
            .0;
            for kind in dependency["dep_kinds"]
                .as_array()
                .ok_or("resolved dependency without dependency kinds")?
            {
                if id != &root && kind["kind"].as_str() == Some("dev") {
                    continue;
                }
                lines.push(format!(
                    "EDGE\t{key}\t{}\t{}\t{target}",
                    kind["kind"].as_str().unwrap_or("normal"),
                    kind["target"].as_str().unwrap_or(""),
                ));
            }
        }
    }
    lines.sort();
    Ok(lines.join("\n"))
}

fn production_source_digest(role: &str) -> Result<String, String> {
    if role == "baseline" {
        let source = command(
            "git",
            &[
                "rev-parse",
                "ad6efdf944adc19a1a883e15a1404b9259aeed72:crates/termosaic/src",
            ],
        )?;
        let manifest = command(
            "git",
            &[
                "rev-parse",
                "ad6efdf944adc19a1a883e15a1404b9259aeed72:crates/termosaic/Cargo.toml",
            ],
        )?;
        return sha256_bytes(format!("src\t{source}\nmanifest\t{manifest}\n").as_bytes());
    }
    let mut files = vec![PathBuf::from("Cargo.toml")];
    let mut pending = vec![PathBuf::from("src")];
    while let Some(path) = pending.pop() {
        if path.is_dir() {
            for entry in fs::read_dir(&path)
                .map_err(|error| format!("failed to read {}: {error}", path.display()))?
            {
                pending.push(
                    entry
                        .map_err(|error| format!("failed to read {}: {error}", path.display()))?
                        .path(),
                );
            }
        } else if path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    let mut bytes = Vec::new();
    for path in files {
        let name = path.to_string_lossy();
        let contents = fs::read(&path)
            .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
        bytes.extend_from_slice(&(name.len() as u64).to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(&(contents.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&contents);
    }
    sha256_bytes(&bytes)
}

fn sha256_path(path: &Path) -> Result<String, String> {
    command(
        "shasum",
        &["-a", "256", path.to_str().ok_or("non-UTF-8 path")?],
    )?
    .split_whitespace()
    .next()
    .map(str::to_owned)
    .ok_or_else(|| "missing digest".to_owned())
}

fn sha256_bytes(bytes: &[u8]) -> Result<String, String> {
    let mut child = Command::new("shasum")
        .args(["-a", "256"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    child
        .stdin
        .as_mut()
        .ok_or("missing shasum stdin")?
        .write_all(bytes)
        .map_err(|error| error.to_string())?;
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    String::from_utf8(output.stdout)
        .map_err(|error| error.to_string())?
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| "missing digest".to_owned())
}

fn write_new_or_identical(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Ok(existing) = fs::read(path) {
        if existing == bytes {
            return Ok(());
        }
        return Err(format!(
            "refusing to overwrite differing artifact {}",
            path.display()
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    fs::rename(&temporary, path).map_err(|error| error.to_string())
}
