//! End-to-end tests: real git repos, real tree-sitter parsing, real test runs.

use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

struct Repo {
    dir: TempDir,
}

impl Repo {
    /// Build a repo from `<fixture>/before`, commit it, then overlay
    /// `<fixture>/after` (committed or left as working-tree changes).
    fn staged(fixture: &str, commit_after: bool) -> Repo {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = Path::new(FIXTURES).join(fixture);
        copy_tree(&root.join("before"), dir.path());
        git(dir.path(), &["init", "-q"]);
        git(dir.path(), &["config", "user.email", "parrot@example.com"]);
        git(dir.path(), &["config", "user.name", "Parrot Tests"]);
        git(dir.path(), &["add", "-A"]);
        git(dir.path(), &["commit", "-q", "-m", "before"]);
        copy_tree(&root.join("after"), dir.path());
        if commit_after {
            git(dir.path(), &["add", "-A"]);
            git(dir.path(), &["commit", "-q", "-m", "after"]);
        }
        Repo { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn overlay(&self, fixture: &str, layer: &str) {
        copy_tree(&Path::new(FIXTURES).join(fixture).join(layer), self.path());
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_parrot"))
            .current_dir(self.path())
            .args(args)
            .output()
            .expect("run parrot")
    }
}

fn copy_tree(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name == "node_modules" || name == "target" || name == ".git" || name == ".parrot" {
            continue;
        }
        let target = dst.join(name);
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "invalid JSON ({e})\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn rules(v: &Value) -> Vec<String> {
    v["static_findings"]
        .as_array()
        .expect("static_findings")
        .iter()
        .map(|f| f["rule"].as_str().unwrap().to_string())
        .collect()
}

fn findings_for_rule<'a>(v: &'a Value, rule: &str) -> Vec<&'a Value> {
    v["static_findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["rule"] == rule)
        .collect()
}

fn findings_for<'a>(v: &'a Value, needle: &str) -> Vec<&'a Value> {
    v["static_findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["test"].as_str().unwrap_or("").contains(needle))
        .collect()
}

#[test]
fn typescript_static_rules_cover_par001_to_par005() {
    let repo = Repo::staged("typescript", true);
    let out = repo.run(&["diff", "HEAD~1..HEAD", "--static-only", "--format", "json"]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out);
    let found = rules(&v);
    for rule in ["PAR001", "PAR002", "PAR003", "PAR004", "PAR005"] {
        assert!(
            found.contains(&rule.to_string()),
            "{rule} missing: {found:?}"
        );
    }
    assert!(
        findings_for(&v, "independent expectation").is_empty(),
        "clean test was flagged"
    );
    assert!(
        findings_for(&v, "thrown message").is_empty(),
        "toThrow(message) was treated as error-only theater"
    );
    assert_eq!(v["summary"]["by_rule"]["PAR004"], 1);
    assert_eq!(v["files_scanned"], 2);
}

#[test]
fn range_mode_reads_snapshot_fixtures_from_revision() {
    let repo = Repo::staged("ts_snapshot_range", true);
    // Delete the reviewed fixture only in the working tree. Range mode must
    // still see the fixture that exists at HEAD.
    fs::remove_file(repo.path().join("tests/__snapshots__/calc.test.ts.snap")).unwrap();
    let out = repo.run(&["diff", "HEAD~1..HEAD", "--static-only", "--format", "json"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "deleting the working-tree fixture must not invent PAR005"
    );
    let v = json(&out);
    let found = rules(&v);
    assert!(
        !found.contains(&"PAR005".to_string()),
        "revision fixture was ignored: {found:?}\n{v}"
    );
}

#[test]
fn python_static_rules_cover_par001_to_par005() {
    let repo = Repo::staged("python", true);
    let out = repo.run(&["diff", "HEAD~1..HEAD", "--static-only", "--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    let found = rules(&v);
    for rule in ["PAR001", "PAR002", "PAR003", "PAR004", "PAR005"] {
        assert!(
            found.contains(&rule.to_string()),
            "{rule} missing: {found:?}"
        );
    }
    assert_eq!(findings_for(&v, "test_clean").len(), 0);
    assert_eq!(findings_for(&v, "with_pytest").len(), 0);
    assert_eq!(
        findings_for(&v, "raises_with_message").len(),
        0,
        "pytest.raises(match=...) was treated as error-only theater"
    );
}

#[test]
fn rust_static_rules() {
    let repo = Repo::staged("rust_static", true);
    let out = repo.run(&["diff", "HEAD~1..HEAD", "--static-only", "--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    let found = rules(&v);
    for rule in ["PAR001", "PAR002", "PAR004"] {
        assert!(
            found.contains(&rule.to_string()),
            "{rule} missing: {found:?}"
        );
    }
    assert_eq!(findings_for(&v, "clean").len(), 0);
    assert_eq!(
        findings_for(&v, "helper_assertion").len(),
        0,
        "assert_* helper call was treated as a missing assertion"
    );
    assert_eq!(
        findings_for(&v, "panic_with_message").len(),
        0,
        "should_panic(expected) was treated as error-only theater"
    );
}

#[test]
fn working_tree_mode_sees_uncommitted_changes() {
    let repo = Repo::staged("rust_static", false);
    let out = repo.run(&["check", "--static-only", "--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    assert!(rules(&v).contains(&"PAR001".to_string()));
    assert_eq!(v["mode"], "working-tree (vs HEAD)");
}

#[test]
fn mutation_kills_covered_mutants_and_leaves_tree_clean() {
    let repo = Repo::staged("rust_mutation", false);
    let before = fs::read(repo.path().join("src/lib.rs")).unwrap();
    let out = repo.run(&[
        "check",
        "--format",
        "json",
        "--max-mutants",
        "6",
        "--fail-on-survivors",
    ]);
    let after = fs::read(repo.path().join("src/lib.rs")).unwrap();
    assert_eq!(before, after, "working tree was modified by mutation run");
    assert_eq!(
        out.status.code(),
        Some(1),
        "survivors should fail with --fail-on-survivors\nstderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out);
    assert_eq!(v["summary"]["baseline_failed"], false);
    assert!(v["summary"]["mutants"].as_u64().unwrap() <= 6);
    assert!(v["summary"]["killed"].as_u64().unwrap() >= 1, "{v}");
    assert!(v["summary"]["survived"].as_u64().unwrap() >= 1, "{v}");
    assert_eq!(v["mutation"][0]["runner"], "cargo");

    // A survivor must name at least one passing test.
    let results = v["mutation"][0]["results"].as_array().unwrap();
    let survivor = results
        .iter()
        .find(|r| r["status"] == "survived")
        .expect("survivor");
    assert!(!survivor["passing_tests"].as_array().unwrap().is_empty());
    assert!(survivor["mutant"]["operator"]
        .as_str()
        .unwrap()
        .starts_with("MUT_"));
}

#[test]
fn failed_baseline_stops_mutation_with_exit_3() {
    let repo = Repo::staged("rust_baseline_fail", false);
    let out = repo.run(&["check", "--format", "json", "--max-mutants", "2"]);
    assert_eq!(out.status.code(), Some(3));
    let v = json(&out);
    assert_eq!(v["summary"]["baseline_failed"], true);
    assert_eq!(v["mutation"][0]["baseline"]["ok"], false);
    assert_eq!(v["summary"]["killed"], 0);
    assert_eq!(v["summary"]["survived"], 0);
}

#[test]
fn range_mode_executes_right_revision_with_dirty_worktree() {
    let repo = Repo::staged("rust_range", true);
    repo.overlay("rust_range", "dirty");
    let dirty_source = fs::read_to_string(repo.path().join("src/lib.rs")).unwrap();
    assert!(dirty_source.contains("dirty_expectation"));
    assert!(repo.path().join("tests/untracked_failure.rs").exists());

    let out = repo.run(&[
        "diff",
        "HEAD~1..HEAD",
        "--format",
        "json",
        "--max-mutants",
        "3",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "range run must ignore the dirty worktree\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out);
    assert_eq!(v["summary"]["baseline_failed"], false);
    let mutation = &v["mutation"][0];
    assert_eq!(mutation["baseline"]["ok"], true, "{mutation}");
    assert_eq!(mutation["baseline"]["failing"], 0);
    assert_eq!(mutation["baseline"]["passed"], 1);
    assert!(
        v["summary"]["killed"].as_u64().unwrap() >= 1,
        "HEAD's test should kill the mutant: {v}"
    );
    assert!(
        mutation["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] != "baseline_failed"),
        "dirty test leaked into the run: {mutation}"
    );

    // The user's dirty worktree is untouched by the run.
    assert_eq!(
        fs::read_to_string(repo.path().join("src/lib.rs")).unwrap(),
        dirty_source
    );
}

#[test]
fn dry_run_plans_mutants_without_running_tests() {
    let repo = Repo::staged("rust_mutation", false);
    let out = repo.run(&[
        "check",
        "--dry-run",
        "--format",
        "json",
        "--max-mutants",
        "5",
    ]);
    assert_eq!(out.status.code(), Some(0));
    let v = json(&out);
    assert_eq!(v["dry_run"], true);
    assert!(!v["planned_mutants"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(
        v["summary"]["mutants"],
        v["planned_mutants"].as_array().unwrap().len()
    );
    assert!(v["mutation"].as_array().unwrap().is_empty());
    assert_eq!(v["summary"]["killed"], 0);
    assert!(
        !repo.path().join("target").exists(),
        "dry run must not invoke cargo"
    );
}

#[test]
fn max_mutants_caps_execution() {
    let repo = Repo::staged("rust_mutation", false);
    let out = repo.run(&["check", "--format", "json", "--max-mutants", "1"]);
    let v = json(&out);
    assert_eq!(v["summary"]["mutants"], 1);
    let results = v["mutation"][0]["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
}

#[cfg(unix)]
#[test]
fn sigint_exits_130_and_cleans_temp_copies() {
    let repo = Repo::staged("rust_signal", false);
    let before = fs::read(repo.path().join("src/lib.rs")).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_parrot"))
        .current_dir(repo.path())
        .env("TMPDIR", tmp.path())
        .args(["check", "--max-mutants", "1", "--quiet"])
        .spawn()
        .expect("spawn parrot");

    // The baseline test sleeps for 1.5s, so SIGINT lands during a test run.
    std::thread::sleep(std::time::Duration::from_millis(600));
    let kill = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("kill -INT");
    assert!(kill.success(), "failed to signal parrot");
    let status = child.wait().expect("wait");
    assert_eq!(status.code(), Some(130), "parrot must exit 130 on SIGINT");

    assert_eq!(
        fs::read(repo.path().join("src/lib.rs")).unwrap(),
        before,
        "working tree changed during interrupted run"
    );
    let leftovers: Vec<String> = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with("parrot-copy-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "interrupted run left temp copies: {leftovers:?}"
    );
}

#[test]
fn usage_errors_exit_2() {
    let repo = Repo::staged("rust_static", false);
    let out = repo.run(&["check", "--timeout-multiplier", "0.01", "--static-only"]);
    assert_eq!(out.status.code(), Some(2));

    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_parrot"))
        .current_dir(tmp.path())
        .args(["check", "--static-only"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a git repository"));
}

#[test]
fn report_formats_and_report_only() {
    let repo = Repo::staged("typescript", true);

    let sarif = repo.run(&["diff", "HEAD~1..HEAD", "--static-only", "--format", "sarif"]);
    assert_eq!(sarif.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&sarif.stdout).expect("valid SARIF");
    assert_eq!(v["version"], "2.1.0");
    let results = v["runs"][0]["results"].as_array().unwrap();
    assert!(results.len() >= 5, "{v}");
    assert!(results
        .iter()
        .all(|r| r["partialFingerprints"]["parrotFingerprint"]
            .as_str()
            .map(|f| f.len() == 16)
            .unwrap_or(false)));

    let gh = repo.run(&[
        "diff",
        "HEAD~1..HEAD",
        "--static-only",
        "--format",
        "github",
    ]);
    assert_eq!(gh.status.code(), Some(1));
    let text = String::from_utf8_lossy(&gh.stdout);
    assert!(
        text.contains("::error file=") || text.contains("::warning file="),
        "{text}"
    );
    assert!(text.contains("title=PAR"), "{text}");

    let md = repo.run(&[
        "diff",
        "HEAD~1..HEAD",
        "--static-only",
        "--format",
        "markdown",
    ]);
    assert_eq!(md.status.code(), Some(1));
    let text = String::from_utf8_lossy(&md.stdout);
    assert!(text.contains("## Parrot test audit"), "{text}");
    assert!(text.contains("### Static findings"), "{text}");

    let report_only = repo.run(&[
        "diff",
        "HEAD~1..HEAD",
        "--static-only",
        "--format",
        "json",
        "--report-only",
    ]);
    assert_eq!(report_only.status.code(), Some(0));
    let v = json(&report_only);
    assert!(v["summary"]["findings"].as_u64().unwrap() >= 1);
}

#[test]
fn cheat_rules_cover_par006_to_par010() {
    let repo = Repo::staged("cheats", true);
    let out = repo.run(&["diff", "HEAD~1..HEAD", "--static-only", "--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    for rule in ["PAR006", "PAR007", "PAR008", "PAR009", "PAR010"] {
        assert!(
            !findings_for_rule(&v, rule).is_empty(),
            "{rule} missing: {v}"
        );
    }
    assert!(
        findings_for(&v, "clean control").is_empty(),
        "clean control was flagged: {v}"
    );
    let removed = findings_for_rule(&v, "PAR009")
        .into_iter()
        .find(|f| f["test"].as_str().unwrap().contains("removed test"))
        .expect("removed test not reported");
    // `removed test` was at line 5 in the base revision; not line 1.
    assert_eq!(removed["line"], 5, "removed test line: {v}");
    assert!(
        removed["snippet"]
            .as_str()
            .unwrap()
            .contains("removed test"),
        "removed test snippet should quote the old line: {v}"
    );
    assert!(
        findings_for_rule(&v, "PAR009")
            .iter()
            .any(|f| f["test"].as_str().unwrap().contains("weakened test")),
        "weakened test not reported: {v}"
    );
    // A test renamed with completely different words keeps its body and is
    // not reported as removed.
    assert!(
        findings_for_rule(&v, "PAR009").iter().all(|f| {
            let name = f["test"].as_str().unwrap();
            !name.contains("reworded rename source") && !name.contains("validates throttled")
        }),
        "reworded rename reported as removed: {v}"
    );
    // A test moved to another changed test file and reworded is not removed.
    assert!(
        findings_for_rule(&v, "PAR009").iter().all(|f| {
            let name = f["test"].as_str().unwrap();
            !name.contains("handles throttled retry budget")
                && !name.contains("enforces retry limits")
        }),
        "renamed and moved test reported as removed: {v}"
    );
    // Split, merged, and parameterized tests are not reported as removals.
    assert!(
        findings_for_rule(&v, "PAR009").iter().all(|f| {
            let name = f["test"].as_str().unwrap();
            !name.contains("split retained name")
                && !name.contains("split added part")
                && !name.contains("merged alpha")
                && !name.contains("merged beta")
                && !name.contains("maps tier by threshold")
        }),
        "split, merged, or parameterized test reported: {v}"
    );
    // A moved test that lost an assertion is reported as weakened where it
    // now lives, not as removed from the old file.
    let weakened = findings_for_rule(&v, "PAR009")
        .into_iter()
        .find(|f| {
            f["test"]
                .as_str()
                .unwrap()
                .contains("checks diamond tier grant")
        })
        .expect("moved and weakened test not reported");
    assert!(
        weakened["message"]
            .as_str()
            .unwrap()
            .contains("fewer assertions"),
        "moved and weakened finding message: {v}"
    );
    assert!(
        weakened["file"]
            .as_str()
            .unwrap()
            .ends_with("calc_more.test.ts"),
        "moved and weakened finding file: {v}"
    );
    assert!(
        findings_for_rule(&v, "PAR009").iter().all(|f| {
            let msg = f["message"].as_str().unwrap();
            !(msg.contains("was removed") && msg.contains("handles tier boundaries"))
        }),
        "moved and weakened test reported as removed: {v}"
    );
    assert!(
        findings_for(&v, "tautology equality")
            .iter()
            .any(|f| f["rule"] == "PAR006"),
        "self-comparison not reported: {v}"
    );
    assert!(
        findings_for(&v, "tautology literal")
            .iter()
            .any(|f| f["rule"] == "PAR006"),
        "constant comparison not reported: {v}"
    );
    assert!(
        findings_for(&v, "swallowed assertion")
            .iter()
            .any(|f| f["rule"] == "PAR007"),
        "swallowed assertion not reported: {v}"
    );
    assert!(
        findings_for(&v, "skipped test")
            .iter()
            .any(|f| f["rule"] == "PAR008"),
        "skipped test not reported: {v}"
    );
    assert!(
        findings_for(&v, "focused test")
            .iter()
            .any(|f| f["rule"] == "PAR008"),
        "focused test not reported: {v}"
    );
    assert!(
        findings_for(&v, "mock only test")
            .iter()
            .any(|f| f["rule"] == "PAR010"),
        "mock-only test not reported: {v}"
    );
}

#[test]
fn par011_is_off_by_default_and_reports_production_only_changes_when_enabled() {
    let repo = Repo::staged("prod_only", true);
    let out = repo.run(&["diff", "HEAD~1..HEAD", "--static-only", "--format", "json"]);
    assert_eq!(out.status.code(), Some(0));
    let v = json(&out);
    assert!(!rules(&v).contains(&"PAR011".to_string()), "{v}");

    fs::write(
        repo.path().join(".parrot.toml"),
        "[rules]\nPAR011 = \"warning\"\n",
    )
    .unwrap();
    let out = repo.run(&["diff", "HEAD~1..HEAD", "--static-only", "--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    let found = findings_for_rule(&v, "PAR011");
    assert_eq!(found.len(), 1, "{v}");
    assert!(found[0]["message"].as_str().unwrap().contains("value"));
}

#[test]
fn mutation_cache_reuses_results_on_repeat_run() {
    let repo = Repo::staged("rust_mutation", false);
    let args = ["check", "--format", "json", "--max-mutants", "2"];
    let first = repo.run(&args);
    assert_eq!(first.status.code(), Some(0));
    let v1 = json(&first);
    assert_eq!(v1["summary"]["cached"], 0);
    let mutants = v1["summary"]["mutants"].as_u64().unwrap();
    assert!(mutants >= 1, "{v1}");
    assert!(
        repo.path().join(".parrot/cache.json").exists(),
        "cache file was not written"
    );

    let second = repo.run(&args);
    assert_eq!(second.status.code(), Some(0));
    let v2 = json(&second);
    assert_eq!(v2["summary"]["cached"], mutants, "{v2}");
    let first_results = v1["mutation"][0]["results"].as_array().unwrap();
    let second_results = v2["mutation"][0]["results"].as_array().unwrap();
    assert_eq!(first_results.len(), second_results.len());
    for (a, b) in first_results.iter().zip(second_results) {
        assert_eq!(a["status"], b["status"]);
        assert_eq!(b["cached"], true);
    }

    let nocache = repo.run(&[
        "check",
        "--format",
        "json",
        "--max-mutants",
        "2",
        "--no-cache",
    ]);
    let v3 = json(&nocache);
    assert_eq!(v3["summary"]["cached"], 0);
}

#[test]
fn cargo_features_enable_feature_gated_tests_for_mutation() {
    let repo = Repo::staged("rust_features", false);
    let base_args = [
        "check",
        "--format",
        "json",
        "--max-mutants",
        "4",
        "--fail-on",
        "none",
    ];

    // Default features: only adds_zero runs, and it passes with the mutated
    // operator, so the mutants survive.
    let out = repo.run(&base_args);
    let v = json(&out);
    assert_eq!(v["summary"]["baseline_failed"], false, "{v}");
    assert!(
        v["summary"]["survived"].as_u64().unwrap() >= 1,
        "default build should report survivors: {v}"
    );

    // Enabling the `extra` feature compiles the feature-gated test, which kills
    // every mutant. The cache key must change with the feature set too.
    let out = repo.run(&[
        "check",
        "--format",
        "json",
        "--max-mutants",
        "4",
        "--fail-on",
        "none",
        "--cargo-features",
        "extra",
    ]);
    let v = json(&out);
    assert_eq!(v["summary"]["baseline_failed"], false, "{v}");
    assert_eq!(v["summary"]["cached"], 0, "{v}");
    assert_eq!(
        v["summary"]["survived"], 0,
        "feature-gated test should kill all mutants: {v}"
    );
    assert!(v["summary"]["killed"].as_u64().unwrap() >= 1, "{v}");
    assert!(
        v["mutation"][0]["command"]
            .as_str()
            .unwrap()
            .contains("--features extra"),
        "{v}"
    );

    // Conflicting flags are a usage error.
    let bad = repo.run(&[
        "check",
        "--static-only",
        "--cargo-features",
        "extra",
        "--all-features",
    ]);
    assert_eq!(bad.status.code(), Some(2));
}

#[test]
fn inline_ignore_comment_suppresses_par009_and_par011() {
    // PAR009: a `parrot-ignore PAR009` comment above a weakened test accepts it.
    let repo = Repo::staged("cheats", false);
    let test_file = repo.path().join("src/calc.test.ts");
    let content = fs::read_to_string(&test_file).unwrap();
    let patched = content.replace(
        "  it(\"weakened test\", () => {",
        "  // parrot-ignore PAR009 intentional refactor\n  it(\"weakened test\", () => {",
    );
    assert_ne!(content, patched);
    fs::write(&test_file, patched).unwrap();
    let out = repo.run(&["check", "--static-only", "--format", "json"]);
    let v = json(&out);
    assert!(
        findings_for_rule(&v, "PAR009")
            .iter()
            .all(|f| !f["test"].as_str().unwrap().contains("weakened test")),
        "inline ignore did not suppress PAR009: {v}"
    );
    assert!(
        findings_for_rule(&v, "PAR009")
            .iter()
            .any(|f| f["test"].as_str().unwrap().contains("removed test")),
        "other PAR009 findings must stay: {v}"
    );
    assert!(v["summary"]["suppressed_findings"].as_u64().unwrap() >= 1);

    // PAR011: a comment above the changed line accepts the production-only change.
    let repo = Repo::staged("prod_only", false);
    fs::write(
        repo.path().join(".parrot.toml"),
        "[rules]\nPAR011 = \"warning\"\n",
    )
    .unwrap();
    fs::write(
        repo.path().join("src/lib.rs"),
        "pub fn value() -> i32 {\n    // parrot-ignore PAR011 pure refactor\n    2 // touched\n}\n",
    )
    .unwrap();
    let out = repo.run(&["check", "--static-only", "--format", "json"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "inline ignore should accept PAR011\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out);
    assert!(findings_for_rule(&v, "PAR011").is_empty(), "{v}");
    assert!(v["summary"]["suppressed_findings"].as_u64().unwrap() >= 1);
}

#[test]
fn writing_baseline_after_loading_preserves_accepted_entries() {
    let repo = Repo::staged("typescript", true);
    let out = repo.run(&[
        "diff",
        "HEAD~1..HEAD",
        "--static-only",
        "--format",
        "json",
        "--write-baseline",
        "baseline.json",
    ]);
    assert_eq!(out.status.code(), Some(1));
    let original: Value =
        serde_json::from_str(&fs::read_to_string(repo.path().join("baseline.json")).unwrap())
            .unwrap();
    let original_entries = original["entries"].as_array().unwrap().clone();
    assert!(!original_entries.is_empty());

    // Accept the baseline and rewrite it in the same run: nothing new is found,
    // so the rewritten file must still hold the accepted entries.
    let out = repo.run(&[
        "diff",
        "HEAD~1..HEAD",
        "--static-only",
        "--format",
        "json",
        "--baseline",
        "baseline.json",
        "--write-baseline",
        "updated.json",
    ]);
    assert_eq!(out.status.code(), Some(0));
    let updated: Value =
        serde_json::from_str(&fs::read_to_string(repo.path().join("updated.json")).unwrap())
            .unwrap();
    assert_eq!(
        updated["entries"],
        Value::Array(original_entries),
        "rewriting a loaded baseline dropped accepted entries: {updated}"
    );
}

#[test]
fn full_suite_cache_invalidates_when_tests_change() {
    let repo = Repo::staged("rust_mutation", false);
    let args = [
        "check",
        "--format",
        "json",
        "--full-suite",
        "--max-mutants",
        "6",
    ];
    let first = repo.run(&args);
    let v1 = json(&first);
    assert_eq!(v1["summary"]["baseline_failed"], false, "{v1}");
    assert_eq!(v1["summary"]["cached"], 0, "{v1}");
    let survived_before = v1["summary"]["survived"].as_u64().unwrap();
    assert!(survived_before >= 1, "{v1}");

    // Strengthen the suite in the working tree so the survivors are killed.
    // A full-suite cache key must include the test files it runs, otherwise
    // the old survivors are reused from the cache.
    let lib = repo.path().join("src/lib.rs");
    let source = fs::read_to_string(&lib)
        .unwrap()
        .lines()
        .collect::<Vec<_>>()
        .join("\n");
    let patched = source.replace(
        "    fn doubles() {\n        assert_eq!(double(2), 4);\n    }",
        "    fn doubles() {\n        assert_eq!(double(2), 4);\n    }\n\n    #[test]\n    fn totals() {\n        assert_eq!(total(2, 3), 6);\n    }",
    );
    assert_ne!(source, patched, "fixture layout changed");
    fs::write(&lib, patched).unwrap();

    let second = repo.run(&args);
    let v2 = json(&second);
    assert_eq!(v2["summary"]["baseline_failed"], false, "{v2}");
    assert_eq!(
        v2["summary"]["cached"], 0,
        "changed tests must invalidate the full-suite cache: {v2}"
    );
    assert_eq!(
        v2["summary"]["survived"], 0,
        "added test should kill the survivors: {v2}"
    );
}

#[test]
fn test_selection_scopes_unchanged_test_files_that_call_changed_code() {
    let repo = Repo::staged("selection", true);
    let out = repo.run(&[
        "diff",
        "HEAD~1..HEAD",
        "--max-mutants",
        "1",
        "--report-only",
        "--format",
        "json",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out);
    let scope = v["mutation"][0]["scope"].to_string();
    assert!(scope.contains("src/calc.test.js"), "scope: {scope}");
    assert!(
        !scope.contains("src/other.test.js"),
        "unrelated test was selected: {scope}"
    );
}

#[test]
fn jest_fixture_runs_end_to_end_when_jest_is_installed() {
    let fixture = Path::new(FIXTURES).join("jest");
    let modules = fixture.join("node_modules");
    if !modules.join(".bin/jest").exists() {
        eprintln!("skipping jest end-to-end test: fixture node_modules not installed");
        return;
    }
    let repo = Repo::staged("jest", false);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&modules, repo.path().join("node_modules")).unwrap();
    let out = repo.run(&[
        "check",
        "--max-mutants",
        "3",
        "--no-cache",
        "--format",
        "json",
    ]);
    let v = json(&out);
    assert_eq!(v["mutation"][0]["runner"], "jest", "{v}");
    assert_eq!(v["summary"]["baseline_failed"], false, "{v}");
    assert!(v["summary"]["mutants"].as_u64().unwrap() >= 1, "{v}");
    assert!(v["summary"]["killed"].as_u64().unwrap() >= 1, "{v}");
}

#[test]
fn install_agent_writes_skill_and_hook_idempotently() {
    let repo = Repo::staged("typescript", true);
    let root = repo.path();
    let out = repo.run(&["install-agent"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for rel in [
        ".parrot/agent/SKILL.md",
        ".claude/skills/parrot/SKILL.md",
        ".claude/hooks/parrot-stop.sh",
        ".cursor/rules/parrot.mdc",
        ".codex/parrot.md",
        ".claude/settings.json",
    ] {
        assert!(root.join(rel).exists(), "missing {rel}");
    }
    let skill = fs::read_to_string(root.join(".claude/skills/parrot/SKILL.md")).unwrap();
    assert!(skill.contains("parrot check --static-only"), "{skill}");
    assert!(skill.contains("parrot diff main..HEAD"), "{skill}");
    let settings: Value =
        serde_json::from_str(&fs::read_to_string(root.join(".claude/settings.json")).unwrap())
            .unwrap();
    assert_eq!(settings["hooks"]["Stop"].as_array().unwrap().len(), 1);

    let again = repo.run(&["install-agent", "--tool", "claude"]);
    assert_eq!(again.status.code(), Some(0));
    let settings: Value =
        serde_json::from_str(&fs::read_to_string(root.join(".claude/settings.json")).unwrap())
            .unwrap();
    assert_eq!(
        settings["hooks"]["Stop"].as_array().unwrap().len(),
        1,
        "hook was duplicated: {settings}"
    );

    let bad = repo.run(&["install-agent", "--tool", "vim"]);
    assert_eq!(bad.status.code(), Some(2));
}

#[test]
fn config_tunes_rules_and_fail_policy() {
    let repo = Repo::staged("typescript", true);
    fs::write(
        repo.path().join(".parrot.toml"),
        "fail_on = \"errors\"\nmax_mutants = 0\n\n[rules]\nPAR001 = \"off\"\nPAR003 = \"warning\"\n",
    )
    .unwrap();
    let out = repo.run(&["diff", "HEAD~1..HEAD", "--static-only", "--format", "json"]);
    let v = json(&out);
    let found = rules(&v);
    assert!(!found.contains(&"PAR001".to_string()), "{found:?}");
    let p3 = v["static_findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["rule"] == "PAR003")
        .expect("PAR003 finding");
    assert_eq!(p3["severity"], "warning");
    // Only warnings remain, so fail_on = "errors" must exit 0.
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(v["fail_on"], "errors");
}

#[test]
fn inline_ignore_comment_suppresses_matching_finding() {
    // Keep the fixture changes uncommitted, add the ignore comment, then
    // commit everything together so the diff touches production and tests.
    let repo = Repo::staged("typescript", false);
    let test_file = repo.path().join("src/calc.test.ts");
    let content = fs::read_to_string(&test_file).unwrap();
    // Match the line without its newline: checkouts on Windows use CRLF.
    let patched = content.replace(
        "    expect(subtotal(price, qty)).toBe(price * qty);",
        "    // parrot-ignore PAR004 literal from the specification\n    expect(subtotal(price, qty)).toBe(price * qty);",
    );
    assert_ne!(content, patched);
    fs::write(&test_file, &patched).unwrap();
    git(repo.path(), &["add", "-A"]);
    git(repo.path(), &["commit", "-q", "-m", "ignore"]);
    let out = repo.run(&["diff", "HEAD~1..HEAD", "--static-only", "--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    assert!(
        findings_for(&v, "mirrors the implementation").is_empty(),
        "inline ignore did not suppress PAR004: {v}"
    );
    assert!(v["summary"]["suppressed_findings"].as_u64().unwrap() >= 1);
}

#[test]
fn baseline_suppresses_existing_findings() {
    let repo = Repo::staged("typescript", true);
    let out = repo.run(&[
        "diff",
        "HEAD~1..HEAD",
        "--static-only",
        "--format",
        "json",
        "--write-baseline",
        "baseline.json",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(repo.path().join("baseline.json").exists());

    let out2 = repo.run(&[
        "diff",
        "HEAD~1..HEAD",
        "--static-only",
        "--format",
        "json",
        "--baseline",
        "baseline.json",
    ]);
    assert_eq!(
        out2.status.code(),
        Some(0),
        "baselined findings must not fail\nstdout: {}",
        String::from_utf8_lossy(&out2.stdout)
    );
    let v = json(&out2);
    assert_eq!(v["summary"]["findings"], 0);
    assert!(v["summary"]["suppressed_findings"].as_u64().unwrap() >= 5);
}

#[test]
fn diff_without_changes_is_clean() {
    let repo = Repo::staged("typescript", true);
    let out = repo.run(&["diff", "HEAD..HEAD", "--static-only", "--format", "json"]);
    assert_eq!(out.status.code(), Some(0));
    let v = json(&out);
    assert_eq!(v["summary"]["findings"], 0);
    assert_eq!(v["files_scanned"], 0);
}

#[test]
fn text_report_is_grouped_and_tui_falls_back_without_a_terminal() {
    let repo = Repo::staged("typescript", true);

    let text = repo.run(&["diff", "HEAD~1..HEAD", "--static-only"]);
    assert_eq!(text.status.code(), Some(1));
    let out = String::from_utf8_lossy(&text.stdout);
    assert!(out.contains("Static findings"), "{out}");
    assert!(out.contains("Result"), "{out}");
    assert!(out.contains("skipped (--static-only)"), "{out}");
    // Piped output stays plain: no ANSI color codes.
    assert!(!out.contains('\x1b'), "{out:?}");

    // --tui without a terminal falls back to the plain text report.
    let tui = repo.run(&["diff", "HEAD~1..HEAD", "--static-only", "--tui"]);
    assert_eq!(tui.status.code(), Some(1));
    let tui_out = String::from_utf8_lossy(&tui.stdout);
    assert!(tui_out.contains("Static findings"), "{tui_out}");
    let err = String::from_utf8_lossy(&tui.stderr);
    assert!(err.contains("--tui needs an interactive terminal"), "{err}");

    // --tui is a text-only view; machine formats are rejected.
    let bad = repo.run(&["diff", "HEAD~1..HEAD", "--tui", "--format", "json"]);
    assert_eq!(bad.status.code(), Some(2));
}
