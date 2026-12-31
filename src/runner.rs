//! Stage 2 execution: baseline tests, isolated mutant runs, timeouts, and
//! guaranteed working-tree restoration.
//!
//! Safety model:
//! * Normal operation never mutates the user's working tree. Each worker gets
//!   its own copy of the repo (reflinked where the filesystem supports it).
//!   Symlinks are preserved, so writes through an absolute symlink still reach
//!   its target.
//! * If copy isolation is impossible, we fall back to in-place
//!   mutation protected by a global restore registry and an RAII `Drop` guard.
//! * SIGINT/SIGTERM restore every registered file, remove temp copies, and exit
//!   130.

use crate::ast::Language;
use crate::mutator::Mutant;
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tempfile::TempDir;

// ---------------------------------------------------------------------------
// Restoration registry & signal handling
// ---------------------------------------------------------------------------

fn restore_registry() -> &'static Mutex<HashMap<PathBuf, Vec<u8>>> {
    static REG: OnceLock<Mutex<HashMap<PathBuf, Vec<u8>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

fn temp_registry() -> &'static Mutex<Vec<PathBuf>> {
    static REG: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(Vec::new()))
}

fn child_registry() -> &'static Mutex<Vec<u32>> {
    static REG: OnceLock<Mutex<Vec<u32>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(Vec::new()))
}

/// Set as soon as the signal handler starts shutting down, so the main thread
/// cannot report the killed child as a baseline failure and exit with code 3.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

/// Park this thread while the signal handler finishes cleanup and exits 130.
pub fn wait_for_signal_exit() -> ! {
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

pub fn exit_with_code(code: i32) -> ! {
    if interrupted() {
        wait_for_signal_exit();
    }
    std::process::exit(code);
}

fn register_child(pid: u32) {
    if let Ok(mut children) = child_registry().lock() {
        children.push(pid);
    }
}

fn unregister_child(pid: u32) {
    if let Ok(mut children) = child_registry().lock() {
        children.retain(|p| *p != pid);
    }
}

/// Kill any test process groups still running when an interrupt arrives, so a
/// SIGINT does not leave compilers or test workers orphaned.
fn kill_children() {
    #[cfg(unix)]
    if let Ok(mut children) = child_registry().lock() {
        for pid in children.drain(..) {
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
                libc::kill(pid as i32, libc::SIGKILL);
            }
        }
    }
}

/// Install SIGINT/SIGTERM handlers that restore mutated files before exiting.
pub fn install_signal_handlers() {
    let _ = ctrlc::set_handler(|| {
        INTERRUPTED.store(true, Ordering::SeqCst);
        kill_children();
        restore_all();
        cleanup_temp_copies();
        eprintln!("\nparrot: interrupted; original files restored");
        std::process::exit(130);
    });
}

fn restore_all() {
    if let Ok(mut map) = restore_registry().lock() {
        for (path, original) in map.drain() {
            let _ = write_replacing(&path, &original);
        }
    }
}

fn cleanup_temp_copies() {
    if let Ok(mut dirs) = temp_registry().lock() {
        for dir in dirs.drain(..) {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

fn register_temp(path: &Path) {
    if let Ok(mut dirs) = temp_registry().lock() {
        dirs.push(path.to_path_buf());
    }
}

fn unregister_temp(path: &Path) {
    if let Ok(mut dirs) = temp_registry().lock() {
        dirs.retain(|p| p != path);
    }
}

/// Write via a temp file + rename so hardlinks to the original inode are broken
/// rather than modified in place.
fn write_replacing(path: &Path, bytes: &[u8]) -> Result<()> {
    static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let seq = WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut attempt = 0u32;
    let mut tmp = parent.join(format!(".parrot-tmp-{}-{seq}", std::process::id()));
    while tmp.exists() {
        attempt += 1;
        tmp = parent.join(format!(
            ".parrot-tmp-{}-{seq}-{attempt}",
            std::process::id()
        ));
    }
    fs::write(&tmp, bytes).with_context(|| format!("failed to write {}", tmp.display()))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("failed to replace {}", path.display()));
    }
    Ok(())
}

/// RAII guard for in-place fallback: restores the original bytes on drop or on
/// a registered signal.
pub struct RestoreGuard {
    path: PathBuf,
}

impl RestoreGuard {
    pub fn new(path: &Path, original: Vec<u8>) -> Result<Self> {
        restore_registry()
            .lock()
            .map_err(|_| anyhow::anyhow!("restore registry poisoned"))?
            .insert(path.to_path_buf(), original);
        Ok(Self {
            path: path.to_path_buf(),
        })
    }
}

impl Drop for RestoreGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = restore_registry().lock() {
            if let Some(original) = map.remove(&self.path) {
                let _ = write_replacing(&self.path, &original);
            }
        }
    }
}

struct TrackedTemp {
    dir: TempDir,
}

impl TrackedTemp {
    fn new() -> Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix("parrot-copy-")
            .tempdir()
            .context("failed to create temporary directory")?;
        register_temp(dir.path());
        Ok(Self { dir })
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for TrackedTemp {
    fn drop(&mut self) {
        unregister_temp(self.dir.path());
    }
}

// ---------------------------------------------------------------------------
// Project detection
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerKind {
    Cargo,
    Vitest,
    Jest,
    Pytest,
    Unknown,
}

impl RunnerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RunnerKind::Cargo => "cargo test",
            RunnerKind::Vitest => "vitest",
            RunnerKind::Jest => "jest",
            RunnerKind::Pytest => "pytest",
            RunnerKind::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Project {
    pub kind: RunnerKind,
    pub language: Language,
    pub root: PathBuf,
    /// Package directory relative to the repository root in a monorepo.
    pub package_dir: PathBuf,
    pub python: String,
    pub reason: Option<String>,
}

impl Project {
    pub fn detect(root: &Path, language: Language) -> Self {
        match language {
            Language::Rust => {
                if root.join("Cargo.toml").exists() {
                    Self::new(RunnerKind::Cargo, root, language)
                } else {
                    Self::unknown(root, language, "no Cargo.toml found")
                }
            }
            Language::Python => {
                let has_python_project = root.join("pyproject.toml").exists()
                    || root.join("setup.cfg").exists()
                    || root.join("pytest.ini").exists()
                    || root.join("tox.ini").exists()
                    || root.join("setup.py").exists();
                if has_python_project {
                    Self::new(RunnerKind::Pytest, root, language)
                } else {
                    // Test files alone are still enough for pytest.
                    Self::new(RunnerKind::Pytest, root, language)
                }
            }
            Language::TypeScript | Language::Tsx | Language::JavaScript => {
                let pkg = root.join("package.json");
                if !pkg.exists() {
                    return Self::unknown(root, language, "no package.json found");
                }
                let text = fs::read_to_string(&pkg).unwrap_or_default();
                let value: serde_json::Value =
                    serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
                let has_vitest = text.contains("\"vitest\"")
                    || root.join("node_modules/.bin/vitest").exists()
                    || root.join("vitest.config.ts").exists()
                    || root.join("vitest.config.js").exists();
                let has_jest = text.contains("\"jest\"")
                    || root.join("node_modules/.bin/jest").exists()
                    || root.join("jest.config.js").exists()
                    || root.join("jest.config.ts").exists();
                let script = value
                    .get("scripts")
                    .and_then(|s| s.get("test"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                if has_vitest || script.contains("vitest") {
                    if root.join("node_modules/.bin/vitest").exists() {
                        Self::new(RunnerKind::Vitest, root, language)
                    } else {
                        Self::unknown(
                            root,
                            language,
                            "vitest configured but node_modules/.bin/vitest is missing",
                        )
                    }
                } else if has_jest || script.contains("jest") {
                    if root.join("node_modules/.bin/jest").exists() {
                        Self::new(RunnerKind::Jest, root, language)
                    } else {
                        Self::unknown(
                            root,
                            language,
                            "jest configured but node_modules/.bin/jest is missing",
                        )
                    }
                } else {
                    Self::unknown(root, language, "no vitest or jest dependency detected")
                }
            }
        }
    }

    /// Detect the runner for changed files, preferring the nearest package
    /// directory that has its own manifest in a monorepo.
    pub fn detect_for(root: &Path, language: Language, changed: &[PathBuf]) -> Self {
        let manifests: &[&str] = match language {
            Language::TypeScript | Language::Tsx | Language::JavaScript => &["package.json"],
            Language::Python => &["pyproject.toml", "setup.cfg", "pytest.ini", "tox.ini"],
            Language::Rust => return Self::detect(root, language),
        };
        let mut seen: Vec<PathBuf> = Vec::new();
        for path in changed {
            let mut dir = path.parent();
            while let Some(d) = dir {
                if d.as_os_str().is_empty() || d == Path::new(".") {
                    break;
                }
                if !seen.contains(&d.to_path_buf())
                    && manifests.iter().any(|m| root.join(d).join(m).exists())
                {
                    seen.push(d.to_path_buf());
                    let detected = Self::detect(&root.join(d), language);
                    if detected.kind != RunnerKind::Unknown {
                        let mut project = detected;
                        project.root = root.to_path_buf();
                        project.package_dir = d.to_path_buf();
                        return project;
                    }
                }
                dir = d.parent();
            }
        }
        Self::detect(root, language)
    }

    /// Directory where the runner executes inside a work root.
    pub fn work_dir(&self, root: &Path) -> PathBuf {
        if self.package_dir.as_os_str().is_empty() {
            root.to_path_buf()
        } else {
            root.join(&self.package_dir)
        }
    }

    fn new(kind: RunnerKind, root: &Path, language: Language) -> Self {
        Self {
            kind,
            language,
            root: root.to_path_buf(),
            package_dir: PathBuf::new(),
            python: detect_python(root),
            reason: None,
        }
    }

    fn unknown(root: &Path, language: Language, reason: &str) -> Self {
        Self {
            kind: RunnerKind::Unknown,
            language,
            root: root.to_path_buf(),
            package_dir: PathBuf::new(),
            python: detect_python(root),
            reason: Some(reason.to_string()),
        }
    }
}

fn detect_python(root: &Path) -> String {
    for candidate in [".venv/bin/python", "venv/bin/python", ".venv/bin/python3"] {
        let p = root.join(candidate);
        if p.exists() {
            return p.to_string_lossy().to_string();
        }
    }
    if let Ok(venv) = std::env::var("VIRTUAL_ENV") {
        let p = PathBuf::from(venv).join("bin/python");
        if p.exists() {
            return p.to_string_lossy().to_string();
        }
    }
    "python3".into()
}

/// Which tests to run for a group of mutants.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub files: Vec<PathBuf>,
    pub filter: Option<String>,
    /// Cargo integration-test target (`cargo test --test <target>`). Needed
    /// because integration test names do not contain the file stem, so a name
    /// filter would select zero tests.
    pub target: Option<String>,
    /// Also run library unit tests with a cargo integration target
    /// (`cargo test --lib --test <target>`). Changed integration tests are
    /// often not the only tests that cover a changed function.
    pub include_lib: bool,
    /// Extra cargo features for Rust runs (`cargo test --features a,b`).
    pub features: Vec<String>,
    /// Run Rust tests with `--all-features`.
    pub all_features: bool,
}

impl Scope {
    fn describe(&self) -> Vec<String> {
        if self.files.is_empty() {
            vec!["<all tests>".into()]
        } else {
            self.files
                .iter()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .collect()
        }
    }
}

// ---------------------------------------------------------------------------
// Process execution
// ---------------------------------------------------------------------------

struct RawOutput {
    success: bool,
    timed_out: bool,
    stdout: String,
    stderr: String,
    duration: Duration,
}

fn run_command(mut cmd: Command, cwd: &Path, timeout: Duration) -> Result<RawOutput> {
    if cmd.get_current_dir().is_none() {
        cmd.current_dir(cwd);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let start = Instant::now();
    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn test command in {}", cwd.display()))?;
    let child_pid = child.id();
    register_child(child_pid);
    if interrupted() {
        // The handler may have run before the child was registered.
        kill_child(&mut child);
        wait_for_signal_exit();
    }

    // Drain pipes on helper threads so large output cannot deadlock the child.
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stdout.as_mut() {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stderr.as_mut() {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });

    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    kill_child(&mut child);
                    timed_out = true;
                    break None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => break None,
        }
    };
    if interrupted() {
        wait_for_signal_exit();
    }
    let duration = start.elapsed();
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    unregister_child(child_pid);
    Ok(RawOutput {
        success: status.map(|s| s.success()).unwrap_or(false) && !timed_out,
        timed_out,
        stdout: String::from_utf8_lossy(&stdout).to_string(),
        stderr: String::from_utf8_lossy(&stderr).to_string(),
        duration,
    })
}

fn kill_child(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // The child is its own process-group leader; kill the whole group.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
            libc::kill(child.id() as i32, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }
    let _ = child.wait();
}

// ---------------------------------------------------------------------------
// Test command construction and result parsing
// ---------------------------------------------------------------------------

impl Project {
    /// Test scope paths relative to the package directory in a monorepo.
    fn scope_paths(&self, scope: &Scope) -> Vec<String> {
        scope
            .files
            .iter()
            .map(|f| {
                if self.package_dir.as_os_str().is_empty() {
                    f.to_string_lossy().to_string()
                } else {
                    f.strip_prefix(&self.package_dir)
                        .unwrap_or(f)
                        .to_string_lossy()
                        .to_string()
                }
            })
            .collect()
    }

    pub fn test_command(&self, root: &Path, scope: &Scope) -> Command {
        let base = self.work_dir(root);
        match self.kind {
            RunnerKind::Cargo => {
                let mut cmd = Command::new("cargo");
                cmd.arg("test");
                self.add_feature_args(&mut cmd, scope);
                if scope.include_lib {
                    cmd.arg("--lib");
                }
                if let Some(target) = &scope.target {
                    cmd.args(["--test", target]);
                } else if let Some(filter) = &scope.filter {
                    cmd.arg(filter);
                }
                cmd.env("CARGO_TERM_COLOR", "never");
                cmd.env("RUST_BACKTRACE", "0");
                cmd
            }
            RunnerKind::Vitest => {
                let mut cmd = Command::new(base.join("node_modules/.bin/vitest"));
                cmd.arg("run").arg("--no-color");
                for f in self.scope_paths(scope) {
                    cmd.arg(f);
                }
                cmd.arg("--reporter=json")
                    .arg("--outputFile=.parrot-report.json");
                cmd.env("CI", "1");
                cmd
            }
            RunnerKind::Jest => {
                let mut cmd = Command::new(base.join("node_modules/.bin/jest"));
                cmd.arg("--json")
                    .arg("--outputFile=.parrot-report.json")
                    .arg("--runInBand")
                    .arg("--no-color");
                for f in self.scope_paths(scope) {
                    cmd.arg(f);
                }
                cmd.env("CI", "1");
                cmd
            }
            RunnerKind::Pytest => {
                let mut cmd = Command::new(&self.python);
                cmd.args(["-m", "pytest", "-v", "--tb=no", "-p", "no:cacheprovider"])
                    .args(["--color=no"]);
                for f in self.scope_paths(scope) {
                    cmd.arg(f);
                }
                cmd.env("PYTHONDONTWRITEBYTECODE", "1");
                // A src-layout package is normally found through an editable
                // install, whose .pth points at the *original* checkout. In
                // range mode that would import the wrong revision (and ignore
                // every mutant). Put the tree under test first instead.
                let mut path = vec![base.join("src"), base.clone()];
                if let Some(existing) = std::env::var_os("PYTHONPATH") {
                    path.extend(std::env::split_paths(&existing));
                }
                if let Ok(joined) = std::env::join_paths(path) {
                    cmd.env("PYTHONPATH", joined);
                }
                cmd
            }
            RunnerKind::Unknown => Command::new("true"),
        }
    }

    /// Add `--all-features` or `--features a,b` for Rust runs. Feature flags
    /// can enable tests that the default build does not compile, which was the
    /// cause of scope-caused false survivors on feature-gated crates.
    fn add_feature_args(&self, cmd: &mut Command, scope: &Scope) {
        if scope.all_features {
            cmd.arg("--all-features");
        } else if !scope.features.is_empty() {
            cmd.arg("--features").arg(scope.features.join(","));
        }
    }

    /// Cargo rebuilds the crate for every mutant. Build first with a separate
    /// budget so the per-mutant timeout only bounds test execution.
    fn compile_command(&self, scope: &Scope) -> Option<Command> {
        if self.kind != RunnerKind::Cargo {
            return None;
        }
        let mut cmd = Command::new("cargo");
        cmd.args(["test", "--no-run"]);
        self.add_feature_args(&mut cmd, scope);
        if scope.include_lib {
            cmd.arg("--lib");
        }
        if let Some(target) = &scope.target {
            cmd.args(["--test", target]);
        } else if let Some(filter) = &scope.filter {
            cmd.arg(filter);
        }
        cmd.env("CARGO_TERM_COLOR", "never");
        cmd.env("RUST_BACKTRACE", "0");
        Some(cmd)
    }

    pub fn command_line(&self, scope: &Scope) -> String {
        let files: Vec<String> = self.scope_paths(scope);
        match self.kind {
            RunnerKind::Cargo => {
                let lib = if scope.include_lib { " --lib" } else { "" };
                let features = if scope.all_features {
                    " --all-features".to_string()
                } else if scope.features.is_empty() {
                    String::new()
                } else {
                    format!(" --features {}", scope.features.join(","))
                };
                format!(
                    "cargo test{features}{lib}{}",
                    scope
                        .target
                        .as_ref()
                        .map(|t| format!(" --test {t}"))
                        .or_else(|| scope.filter.as_ref().map(|f| format!(" {f}")))
                        .unwrap_or_default()
                )
            }
            RunnerKind::Vitest => format!("vitest run {}", files.join(" ")),
            RunnerKind::Jest => format!("jest {}", files.join(" ")),
            RunnerKind::Pytest => format!("{} -m pytest -v {}", self.python, files.join(" ")),
            RunnerKind::Unknown => "true".into(),
        }
    }

    fn parse(&self, root: &Path, raw: &RawOutput) -> (Vec<String>, Vec<String>) {
        match self.kind {
            RunnerKind::Vitest | RunnerKind::Jest => {
                parse_js_json(&root.join(".parrot-report.json"))
                    .unwrap_or_else(|| parse_verbose_lines(&raw.stdout, &raw.stderr))
            }
            RunnerKind::Pytest | RunnerKind::Cargo => parse_verbose_lines(&raw.stdout, &raw.stderr),
            RunnerKind::Unknown => (Vec::new(), Vec::new()),
        }
    }
}

fn parse_js_json(path: &Path) -> Option<(Vec<String>, Vec<String>)> {
    let text = fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let mut passed = Vec::new();
    let mut failed = Vec::new();
    for result in value.get("testResults")?.as_array()? {
        for assertion in result
            .get("assertionResults")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
        {
            let name = assertion
                .get("fullName")
                .and_then(|v| v.as_str())
                .or_else(|| assertion.get("title").and_then(|v| v.as_str()))
                .unwrap_or("<unnamed>")
                .to_string();
            match assertion.get("status").and_then(|v| v.as_str()) {
                Some("passed") => passed.push(name),
                Some("failed") => failed.push(name),
                _ => {}
            }
        }
    }
    Some((passed, failed))
}

fn parse_verbose_lines(stdout: &str, stderr: &str) -> (Vec<String>, Vec<String>) {
    let mut passed = Vec::new();
    let mut failed = Vec::new();
    for line in stdout.lines().chain(stderr.lines()) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("test ") {
            // cargo: "test name ... ok" / "... FAILED"
            if let Some(name) = rest.strip_suffix(" ... ok") {
                passed.push(name.trim().to_string());
            } else if let Some(name) = rest.strip_suffix(" ... FAILED") {
                failed.push(name.trim().to_string());
            }
        }
        // pytest -v: "path::test PASSED [ 50%]" — the status is not the last
        // whitespace-delimited token because of the percentage column. Cargo's
        // lines were already handled above and must not be parsed again.
        if trimmed.starts_with("test ") {
            continue;
        }
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if let Some(status_index) = tokens.iter().position(|t| {
            matches!(
                *t,
                "PASSED" | "FAILED" | "ERROR" | "passed" | "failed" | "error"
            )
        }) {
            if status_index > 0 {
                let name = tokens[..status_index].join(" ");
                // pytest test ids always look like `path.py::test`; this skips
                // the trailing "2 passed in 0.1s" summary line.
                if name.contains("::") {
                    match tokens[status_index] {
                        "PASSED" | "passed" => passed.push(name),
                        _ => failed.push(name),
                    }
                }
            }
        }
    }
    (passed, failed)
}

// ---------------------------------------------------------------------------
// Copy isolation
// ---------------------------------------------------------------------------

fn copy_repo(root: &Path) -> Result<TrackedTemp> {
    let temp = TrackedTemp::new()?;
    let dest = temp.path().join("repo");
    fs::create_dir_all(&dest)?;
    for entry in fs::read_dir(root).context("failed to read repository root")? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".git" || name == ".freebuff" {
            continue;
        }
        let src = entry.path();
        let dst = dest.join(&name);
        copy_path(&src, &dst);
        if !dst.exists() {
            return Err(anyhow::anyhow!(
                "could not copy {} into the isolated test workspace",
                src.display()
            ));
        }
    }
    Ok(temp)
}

/// Extract `rev` into a throwaway tree, then overlay the working tree's
/// gitignored files (node_modules, target, .venv, local .env files) so scoped
/// tests can still run. Tracked, untracked and modified files from the working
/// tree are deliberately excluded: range mode tests exactly the revision.
fn snapshot_revision(repo_root: &Path, rev: &str) -> Result<TrackedTemp> {
    let temp = TrackedTemp::new()?;
    let dest = temp.path().join("repo");
    fs::create_dir_all(&dest)?;

    let mut archive = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["archive", "--format=tar", rev])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to run git archive")?;
    let stdout = archive
        .stdout
        .take()
        .context("git archive produced no stdout")?;
    let tar = Command::new("tar")
        .arg("-x")
        .arg("-C")
        .arg(&dest)
        .stdin(Stdio::from(stdout))
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to run tar (needed to extract the range snapshot)")?;
    let tar_out = tar.wait_with_output().context("tar failed")?;
    let archive_out = archive.wait_with_output().context("git archive failed")?;
    if !archive_out.status.success() {
        return Err(anyhow::anyhow!(
            "git archive {rev} failed: {}",
            String::from_utf8_lossy(&archive_out.stderr).trim()
        ));
    }
    if !tar_out.status.success() {
        return Err(anyhow::anyhow!(
            "tar extraction of {rev} failed: {}",
            String::from_utf8_lossy(&tar_out.stderr).trim()
        ));
    }

    // Overlay only ignored files/dirs: these are dependencies and local
    // configuration, never source belonging to another revision.
    let ignored = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args([
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ])
        .output()
        .context("failed to list gitignored dependencies")?;
    if ignored.status.success() {
        for raw in ignored.stdout.split(|b| *b == 0) {
            let rel = String::from_utf8_lossy(raw).trim().to_string();
            if rel.is_empty()
                || rel == ".git"
                || rel.starts_with(".git/")
                || rel.starts_with(".freebuff")
                || rel.starts_with(".parrot")
            {
                continue;
            }
            let src = repo_root.join(&rel);
            if !src.exists() {
                continue;
            }
            let dst = dest.join(&rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            if dst.exists() {
                // A partially tracked path that also has ignored children.
                if src.is_dir() {
                    for child in fs::read_dir(&src)? {
                        let child = child?;
                        let target = dst.join(child.file_name());
                        if !target.exists() {
                            copy_path(&child.path(), &target);
                        }
                    }
                    continue;
                }
                continue;
            }
            copy_path(&src, &dst);
        }
    }
    Ok(temp)
}

/// Copy `src` to `dst` without sharing inodes. Hardlinks are unsafe here: a
/// test that writes a file in place would write through to the user's tree.
/// `--reflink=auto` keeps the copy cheap on copy-on-write filesystems.
fn copy_path(src: &Path, dst: &Path) {
    let copied = Command::new("cp")
        .args(["-a", "--reflink=auto"])
        .arg(src)
        .arg(dst)
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !copied {
        let _ = Command::new("cp").arg("-a").arg(src).arg(dst).status();
    }
}

// ---------------------------------------------------------------------------
// Execution
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MutantStatus {
    Killed,
    Survived,
    TimedOut,
    BaselineFailed,
    Skipped,
}

impl MutantStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            MutantStatus::Killed => "KILLED",
            MutantStatus::Survived => "SURVIVED",
            MutantStatus::TimedOut => "TIMED_OUT",
            MutantStatus::BaselineFailed => "BASELINE_FAILED",
            MutantStatus::Skipped => "SKIPPED",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "KILLED" => Some(MutantStatus::Killed),
            "SURVIVED" => Some(MutantStatus::Survived),
            "TIMED_OUT" => Some(MutantStatus::TimedOut),
            _ => None,
        }
    }
}

/// Cause label for a survived mutant, so reviews can start with the easiest
/// case. Filled by the orchestration layer after the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SurvivorGroup {
    /// No test in scope calls the changed function.
    NoCoverage,
    /// Tests call the function, but none of them pins this behavior.
    NeedsTest,
}

impl SurvivorGroup {
    pub fn label(self) -> &'static str {
        match self {
            SurvivorGroup::NoCoverage => "no test calls this function",
            SurvivorGroup::NeedsTest => "tests call this function, but none pin this behavior",
        }
    }

    /// Short name that matches the JSON `survivor_group` value.
    pub fn code(self) -> &'static str {
        match self {
            SurvivorGroup::NoCoverage => "no_coverage",
            SurvivorGroup::NeedsTest => "needs_test",
        }
    }

    /// Review order: start with `no_coverage`, the easiest case to act on.
    pub fn rank(self) -> u8 {
        match self {
            SurvivorGroup::NoCoverage => 0,
            SurvivorGroup::NeedsTest => 1,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct MutantResult {
    pub mutant: Mutant,
    pub status: MutantStatus,
    pub duration_ms: u64,
    pub passing_tests: Vec<String>,
    pub failing_tests: Vec<String>,
    pub output_tail: String,
    /// True when the result came from the incremental cache.
    #[serde(default)]
    pub cached: bool,
    /// Group for a survived mutant. Absent for other statuses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub survivor_group: Option<SurvivorGroup>,
    #[serde(skip)]
    pub seq: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct BaselineReport {
    pub ok: bool,
    pub duration_ms: u64,
    pub passed: usize,
    pub failing: usize,
    pub command: String,
    pub output_tail: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RunOutcome {
    pub runner: RunnerKind,
    pub scope: Vec<String>,
    pub command: String,
    pub baseline: BaselineReport,
    pub results: Vec<MutantResult>,
}

#[derive(Clone, Debug)]
pub struct RunnerOptions {
    pub timeout_multiplier: f64,
    pub jobs: usize,
    pub quiet: bool,
    /// Run a survived mutant one more time before reporting it. A second
    /// passing run rules out a flaky pass that would look like a coverage gap.
    pub confirm_survivors: bool,
}

use crate::cache::{self, Cache, CacheEntry};

pub struct Runner {
    project: Project,
    options: RunnerOptions,
}

impl Runner {
    pub fn new(project: Project, options: RunnerOptions) -> Self {
        Self { project, options }
    }

    /// Run baseline + mutants for one language group.
    ///
    /// `sources` maps repo-relative paths to the exact file contents the
    /// mutants were generated from.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &self,
        repo_root: &Path,
        revision: Option<&str>,
        mutants: &[Mutant],
        scope: &Scope,
        sources: &HashMap<PathBuf, String>,
        scope_key: &str,
        cache: Option<&mut Cache>,
    ) -> Result<RunOutcome> {
        // Range mode must test the right-hand revision, not the working tree.
        // Materialize that revision once; gitignored dependency/build dirs are
        // copied in from the user's tree so node_modules/target still work.
        let snapshot = match revision {
            Some(rev) => Some(
                snapshot_revision(repo_root, rev)
                    .with_context(|| format!("failed to materialize revision {rev}"))?,
            ),
            None => None,
        };
        let base_root = snapshot
            .as_ref()
            .map(|s| s.path().join("repo"))
            .unwrap_or_else(|| repo_root.to_path_buf());
        // Detect the runner from the revision being tested, not a dirty
        // working tree whose manifests may not match.
        let project = match revision {
            Some(_) => {
                if self.project.package_dir.as_os_str().is_empty() {
                    Project::detect(&base_root, self.project.language)
                } else {
                    let mut detected = Project::detect(
                        &base_root.join(&self.project.package_dir),
                        self.project.language,
                    );
                    detected.root = base_root.clone();
                    detected.package_dir = self.project.package_dir.clone();
                    detected
                }
            }
            None => self.project.clone(),
        };
        let command = project.command_line(scope);
        if mutants.is_empty() {
            return Ok(RunOutcome {
                runner: project.kind,
                scope: scope.describe(),
                command,
                baseline: BaselineReport {
                    ok: true,
                    duration_ms: 0,
                    passed: 0,
                    failing: 0,
                    command: String::new(),
                    output_tail: String::new(),
                },
                results: Vec::new(),
            });
        }
        if project.kind == RunnerKind::Unknown {
            let reason = self
                .project
                .reason
                .clone()
                .unwrap_or_else(|| "no supported test runner detected".into());
            let results = mutants
                .iter()
                .enumerate()
                .map(|(seq, m)| MutantResult {
                    mutant: m.clone(),
                    status: MutantStatus::Skipped,
                    duration_ms: 0,
                    passing_tests: Vec::new(),
                    failing_tests: Vec::new(),
                    output_tail: reason.clone(),
                    cached: false,
                    survivor_group: None,
                    seq,
                })
                .collect();
            return Ok(RunOutcome {
                runner: RunnerKind::Unknown,
                scope: scope.describe(),
                command: command.clone(),
                baseline: BaselineReport {
                    ok: false,
                    duration_ms: 0,
                    passed: 0,
                    failing: 0,
                    command: command.clone(),
                    output_tail: reason,
                },
                results,
            });
        }

        // Isolation: try separate copies first, fall back to in-place guards.
        let mut copies: Vec<Option<TrackedTemp>> = Vec::new();
        let mut isolated = true;
        let workers = if project.kind == RunnerKind::Cargo {
            1
        } else {
            self.options.jobs.max(1)
        };
        for _ in 0..workers {
            match copy_repo(&base_root) {
                Ok(copy) => copies.push(Some(copy)),
                Err(e) => {
                    if !self.options.quiet {
                        eprintln!(
                            "parrot: isolated copy failed ({e}); falling back to guarded in-place mutation"
                        );
                    }
                    isolated = false;
                    break;
                }
            }
        }

        let baseline = self.baseline(
            &project,
            &base_root,
            scope,
            copies.first().and_then(|c| c.as_ref()),
        )?;
        if !baseline.ok {
            let results = mutants
                .iter()
                .enumerate()
                .map(|(seq, m)| MutantResult {
                    mutant: m.clone(),
                    status: MutantStatus::BaselineFailed,
                    duration_ms: 0,
                    passing_tests: Vec::new(),
                    failing_tests: Vec::new(),
                    output_tail: "baseline tests failed; mutation skipped".into(),
                    cached: false,
                    survivor_group: None,
                    seq,
                })
                .collect();
            return Ok(RunOutcome {
                runner: project.kind,
                scope: scope.describe(),
                command: command.clone(),
                baseline,
                results,
            });
        }

        let timeout = Duration::from_millis(
            ((baseline.duration_ms as f64 * self.options.timeout_multiplier).max(1000.0)) as u64,
        );

        // Incremental cache: reuse stored results for unchanged mutants and
        // execute only the misses.
        let mut combined: Vec<MutantResult> = Vec::new();
        let mut live: Vec<Mutant> = Vec::new();
        let mut live_orig_seq: Vec<usize> = Vec::new();
        for (seq, mutant) in mutants.iter().enumerate() {
            let source = sources.get(&mutant.path).map(String::as_str).unwrap_or("");
            if let Some(cache_ref) = cache.as_deref() {
                let key = cache::mutant_key(mutant, project.language, source, scope_key);
                if let Some(entry) = cache_ref.get(&key) {
                    if let Some(status) = MutantStatus::parse(&entry.status) {
                        if !self.options.quiet {
                            eprintln!(
                                "  [{seq}] {} {} (cached) {}:{}",
                                status.as_str(),
                                mutant.operator.as_str(),
                                mutant.file,
                                mutant.line
                            );
                        }
                        combined.push(MutantResult {
                            mutant: mutant.clone(),
                            status,
                            duration_ms: entry.duration_ms,
                            passing_tests: entry.passing_tests.clone(),
                            failing_tests: entry.failing_tests.clone(),
                            output_tail: entry.output_tail.clone(),
                            cached: true,
                            survivor_group: None,
                            seq,
                        });
                        continue;
                    }
                }
            }
            live.push(mutant.clone());
            live_orig_seq.push(seq);
        }

        if !live.is_empty() {
            let mut ran = if isolated {
                self.run_isolated(
                    &project,
                    &live,
                    scope,
                    sources,
                    &mut copies,
                    timeout,
                    workers,
                )?
            } else {
                self.run_in_place(&project, &base_root, &live, scope, sources, timeout)?
            };
            if let Some(cache_ref) = cache {
                for result in &mut ran {
                    let original_seq = live_orig_seq.get(result.seq).copied().unwrap_or(result.seq);
                    result.seq = original_seq;
                    if !matches!(
                        result.status,
                        MutantStatus::Skipped | MutantStatus::BaselineFailed
                    ) {
                        let source = sources
                            .get(&result.mutant.path)
                            .map(String::as_str)
                            .unwrap_or("");
                        let key =
                            cache::mutant_key(&result.mutant, project.language, source, scope_key);
                        cache_ref.insert(
                            key,
                            CacheEntry {
                                status: result.status.as_str().to_string(),
                                duration_ms: result.duration_ms,
                                passing_tests: result.passing_tests.clone(),
                                failing_tests: result.failing_tests.clone(),
                                output_tail: result.output_tail.clone(),
                            },
                        );
                    }
                }
            }
            combined.extend(ran);
        }
        combined.sort_by_key(|r| r.seq);
        let results = combined;

        Ok(RunOutcome {
            runner: project.kind,
            scope: scope.describe(),
            command,
            baseline,
            results,
        })
    }

    fn baseline(
        &self,
        project: &Project,
        repo_root: &Path,
        scope: &Scope,
        copy: Option<&TrackedTemp>,
    ) -> Result<BaselineReport> {
        let owned;
        let work_root = if let Some(c) = copy {
            c.path().join("repo")
        } else {
            owned = copy_repo(repo_root)?;
            owned.path().join("repo")
        };
        let project_root = project.work_dir(&work_root);
        clear_js_report(&project_root);
        let mut cmd = project.test_command(&work_root, scope);
        cmd.current_dir(&project_root);
        let raw = match run_command(cmd, &work_root, Duration::from_secs(600)) {
            Ok(raw) => raw,
            Err(e) => {
                return Ok(BaselineReport {
                    ok: false,
                    duration_ms: 0,
                    passed: 0,
                    failing: 0,
                    command: project.command_line(scope),
                    output_tail: format!("failed to run tests: {e:#}"),
                })
            }
        };
        let (passed, failing) = project.parse(&project_root, &raw);
        let mut ok = raw.success && !failing.iter().any(|f| !f.is_empty());
        let mut output = format!("{}{}", raw.stdout, raw.stderr);
        if ok && passed.is_empty() {
            // A green run with zero parsed tests means the scope matched
            // nothing (for example a wrong cargo name filter). Reporting
            // every mutant against an empty baseline would be misleading.
            ok = false;
            output.push_str("\nparrot: baseline ran no tests for this scope");
        }
        Ok(BaselineReport {
            ok,
            duration_ms: raw.duration.as_millis() as u64,
            passed: passed.len(),
            failing: failing.len(),
            command: project.command_line(scope),
            output_tail: tail(&output, 4000),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn run_isolated(
        &self,
        project: &Project,
        mutants: &[Mutant],
        scope: &Scope,
        sources: &HashMap<PathBuf, String>,
        copies: &mut [Option<TrackedTemp>],
        timeout: Duration,
        workers: usize,
    ) -> Result<Vec<MutantResult>> {
        use rayon::prelude::*;
        let workers = workers.min(copies.len()).max(1);
        let chunk_size = mutants.len().div_ceil(workers);
        let chunks: Vec<Vec<(usize, &Mutant)>> = mutants
            .iter()
            .enumerate()
            .collect::<Vec<_>>()
            .chunks(chunk_size.max(1))
            .map(|c| c.to_vec())
            .collect();

        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(chunks.len().min(workers))
            .build()
            .context("failed to build worker pool")?;

        let all: Vec<MutantResult> = pool.install(|| {
            chunks
                .par_iter()
                .enumerate()
                .map(|(worker, chunk)| {
                    let copy = copies
                        .get(worker)
                        .and_then(|c| c.as_ref())
                        .expect("worker copy");
                    let work_root = copy.path().join("repo");
                    let mut out = Vec::new();
                    for (seq, mutant) in chunk {
                        let result = self.run_one(
                            project, &work_root, mutant, *seq, scope, sources, timeout, false,
                        );
                        out.push(result);
                    }
                    out
                })
                .flat_map(|v| v)
                .collect()
        });
        let mut all = all;
        all.sort_by_key(|r| r.seq);
        Ok(all)
    }

    fn run_in_place(
        &self,
        project: &Project,
        repo_root: &Path,
        mutants: &[Mutant],
        scope: &Scope,
        sources: &HashMap<PathBuf, String>,
        timeout: Duration,
    ) -> Result<Vec<MutantResult>> {
        let mut out = Vec::new();
        for (seq, mutant) in mutants.iter().enumerate() {
            out.push(self.run_one(
                project, repo_root, mutant, seq, scope, sources, timeout, true,
            ));
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_one(
        &self,
        project: &Project,
        work_root: &Path,
        mutant: &Mutant,
        seq: usize,
        scope: &Scope,
        sources: &HashMap<PathBuf, String>,
        timeout: Duration,
        in_place: bool,
    ) -> MutantResult {
        let source = match sources.get(&mutant.path) {
            Some(s) => s.clone(),
            None => String::new(),
        };
        let mutated = mutant.apply(&source);
        let target = work_root.join(&mutant.path);
        let guard = if in_place {
            match fs::read(&target) {
                Ok(bytes) => RestoreGuard::new(&target, bytes).ok(),
                Err(_) => None,
            }
        } else {
            None
        };
        if let Err(e) = write_replacing(&target, mutated.as_bytes()) {
            return MutantResult {
                mutant: mutant.clone(),
                status: MutantStatus::Skipped,
                duration_ms: 0,
                passing_tests: Vec::new(),
                failing_tests: Vec::new(),
                output_tail: format!("failed to apply mutant: {e}"),
                cached: false,
                survivor_group: None,
                seq,
            };
        }
        let project_root = project.work_dir(work_root);
        clear_js_report(&project_root);
        if let Some(mut compile) = project.compile_command(scope) {
            compile.current_dir(&project_root);
            match run_command(compile, work_root, Duration::from_secs(180)) {
                Ok(r) if r.timed_out => {
                    if !in_place {
                        let _ = write_replacing(&target, source.as_bytes());
                    }
                    drop(guard);
                    return MutantResult {
                        mutant: mutant.clone(),
                        status: MutantStatus::TimedOut,
                        duration_ms: r.duration.as_millis() as u64,
                        passing_tests: Vec::new(),
                        failing_tests: Vec::new(),
                        output_tail: tail(&format!("{}{}", r.stdout, r.stderr), 4000),
                        cached: false,
                        survivor_group: None,
                        seq,
                    };
                }
                Ok(r) if !r.success => {
                    // A mutant that does not compile says nothing about the
                    // tests, so it must not count as killed.
                    if !in_place {
                        let _ = write_replacing(&target, source.as_bytes());
                    }
                    drop(guard);
                    return MutantResult {
                        mutant: mutant.clone(),
                        status: MutantStatus::Skipped,
                        duration_ms: r.duration.as_millis() as u64,
                        passing_tests: Vec::new(),
                        failing_tests: Vec::new(),
                        output_tail: format!(
                            "mutant did not compile\n{}",
                            tail(&format!("{}{}", r.stdout, r.stderr), 4000)
                        ),
                        cached: false,
                        survivor_group: None,
                        seq,
                    };
                }
                Err(e) => {
                    if !in_place {
                        let _ = write_replacing(&target, source.as_bytes());
                    }
                    drop(guard);
                    return MutantResult {
                        mutant: mutant.clone(),
                        status: MutantStatus::Skipped,
                        duration_ms: 0,
                        passing_tests: Vec::new(),
                        failing_tests: Vec::new(),
                        output_tail: format!("failed to compile mutant: {e}"),
                        cached: false,
                        survivor_group: None,
                        seq,
                    };
                }
                _ => {}
            }
        }
        let status;
        let passed;
        let failing;
        let output_tail;
        let mut duration_ms = 0u64;
        let mut attempts = 0u32;
        loop {
            attempts += 1;
            let mut cmd = project.test_command(work_root, scope);
            cmd.current_dir(&project_root);
            let raw = match run_command(cmd, work_root, timeout) {
                Ok(r) => r,
                Err(e) => {
                    if !in_place {
                        let _ = write_replacing(&target, source.as_bytes());
                    }
                    drop(guard);
                    return MutantResult {
                        mutant: mutant.clone(),
                        status: MutantStatus::Skipped,
                        duration_ms: 0,
                        passing_tests: Vec::new(),
                        failing_tests: Vec::new(),
                        output_tail: format!("failed to run tests: {e}"),
                        cached: false,
                        survivor_group: None,
                        seq,
                    };
                }
            };
            let (p, f) = project.parse(&project_root, &raw);
            duration_ms += raw.duration.as_millis() as u64;
            if raw.timed_out {
                status = MutantStatus::TimedOut;
                passed = p;
                failing = f;
                output_tail = tail(&format!("{}{}", raw.stdout, raw.stderr), 4000);
                break;
            }
            if raw.success {
                // A survivor claims that the tests cannot detect this change.
                // Confirm it with one repeat run so a single flaky pass is not
                // reported as a coverage gap.
                if attempts == 1 && self.options.confirm_survivors {
                    continue;
                }
                status = MutantStatus::Survived;
                passed = p;
                failing = f;
                output_tail = tail(&format!("{}{}", raw.stdout, raw.stderr), 4000);
                break;
            }
            status = MutantStatus::Killed;
            passed = p;
            failing = f;
            output_tail = tail(&format!("{}{}", raw.stdout, raw.stderr), 4000);
            break;
        }

        // Restore before classifying so the tree is clean even if logging panics.
        if !in_place {
            let _ = write_replacing(&target, source.as_bytes());
        }
        drop(guard);

        if !self.options.quiet {
            eprintln!(
                "  [{seq}] {} {} {}:{}",
                status.as_str(),
                mutant.operator.as_str(),
                mutant.file,
                mutant.line
            );
        }
        MutantResult {
            mutant: mutant.clone(),
            status,
            duration_ms,
            passing_tests: passed,
            failing_tests: failing,
            output_tail,
            cached: false,
            survivor_group: None,
            seq,
        }
    }
}

fn clear_js_report(root: &Path) {
    let _ = fs::remove_file(root.join(".parrot-report.json"));
}

fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &text[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn run_command_preserves_explicit_working_directory() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        fs::create_dir(&project).unwrap();
        fs::write(root.path().join("marker"), "root").unwrap();
        fs::write(project.join("marker"), "project").unwrap();

        let mut cmd = Command::new("sh");
        cmd.args(["-c", "cat marker"]).current_dir(&project);
        let output = run_command(cmd, root.path(), Duration::from_secs(5)).unwrap();

        assert!(output.success, "{}", output.stderr);
        assert_eq!(output.stdout, "project");
    }

    #[cfg(unix)]
    #[test]
    fn run_command_defaults_to_provided_working_directory() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("marker"), "root").unwrap();

        let mut cmd = Command::new("sh");
        cmd.args(["-c", "cat marker"]);
        let output = run_command(cmd, root.path(), Duration::from_secs(5)).unwrap();

        assert!(output.success, "{}", output.stderr);
        assert_eq!(output.stdout, "root");
    }

    #[test]
    fn restore_guard_restores_and_breaks_hardlinks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        fs::write(&path, b"original").unwrap();
        let link = dir.path().join("link.txt");
        fs::hard_link(&path, &link).unwrap();
        {
            let _guard = RestoreGuard::new(&path, b"original".to_vec()).unwrap();
            write_replacing(&path, b"mutated").unwrap();
            assert_eq!(fs::read_to_string(&link).unwrap(), "original");
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
        assert_eq!(fs::read_to_string(&link).unwrap(), "original");
    }

    #[test]
    fn baseline_reports_spawn_failure_without_erroring() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project {
            kind: RunnerKind::Pytest,
            language: crate::ast::Language::Python,
            root: dir.path().to_path_buf(),
            package_dir: PathBuf::new(),
            python: "/definitely/missing/python".into(),
            reason: None,
        };
        let runner = Runner::new(
            project.clone(),
            RunnerOptions {
                timeout_multiplier: 2.0,
                jobs: 1,
                quiet: true,
                confirm_survivors: false,
            },
        );
        let report = runner
            .baseline(
                &project,
                dir.path(),
                &Scope {
                    files: Vec::new(),
                    filter: None,
                    target: None,
                    include_lib: false,
                    features: Vec::new(),
                    all_features: false,
                },
                None,
            )
            .expect("baseline should return a report");
        assert!(!report.ok);
        assert_eq!(report.passed, 0);
        assert!(
            report.output_tail.contains("failed to run tests"),
            "{}",
            report.output_tail
        );
    }

    #[cfg(unix)]
    #[test]
    fn isolated_copy_does_not_write_through_to_original() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("data")).unwrap();
        let original = dir.path().join("data/notes.txt");
        fs::write(&original, b"precious").unwrap();
        let copy = copy_repo(dir.path()).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(copy.path().join("repo/data/notes.txt"))
            .unwrap()
            .write_all(b" overwritten")
            .unwrap();
        assert_eq!(fs::read_to_string(&original).unwrap(), "precious");
    }

    #[test]
    fn parses_vitest_jest_json_reporter() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".parrot-report.json");
        fs::write(
            &path,
            r#"{"testResults":[{"assertionResults":[
                {"fullName":"calc > adds","status":"passed"},
                {"fullName":"calc > fails","status":"failed"}
            ]}]}"#,
        )
        .unwrap();
        let (passed, failed) = parse_js_json(&path).expect("json");
        assert_eq!(passed, vec!["calc > adds"]);
        assert_eq!(failed, vec!["calc > fails"]);
    }

    #[test]
    fn detects_runner_in_monorepo_package() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("package.json"),
            r#"{"name":"mono","private":true}"#,
        )
        .unwrap();
        let web = dir.path().join("packages/web");
        fs::create_dir_all(web.join("node_modules/.bin")).unwrap();
        fs::create_dir_all(web.join("src")).unwrap();
        fs::write(
            web.join("package.json"),
            r#"{"name":"web","devDependencies":{"jest":"29.0.0"}}"#,
        )
        .unwrap();
        fs::write(web.join("node_modules/.bin/jest"), "").unwrap();
        let changed = vec![PathBuf::from("packages/web/src/app.test.js")];
        let project = Project::detect_for(dir.path(), crate::ast::Language::JavaScript, &changed);
        assert_eq!(project.kind, RunnerKind::Jest);
        assert_eq!(project.package_dir, PathBuf::from("packages/web"));
        let scope = Scope {
            files: changed,
            filter: None,
            target: None,
            include_lib: false,
            features: Vec::new(),
            all_features: false,
        };
        assert_eq!(project.scope_paths(&scope), vec!["src/app.test.js"]);
        assert_eq!(
            project.work_dir(dir.path()),
            dir.path().join("packages/web")
        );
        // Without a package manifest the repo root detection is used.
        let root_only = Project::detect_for(
            dir.path(),
            crate::ast::Language::JavaScript,
            &[PathBuf::from("src/app.test.js")],
        );
        assert_eq!(root_only.package_dir, PathBuf::new());
        assert_eq!(root_only.kind, RunnerKind::Unknown);
    }

    #[test]
    fn detects_node_test_runners() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("package.json"),
            r#"{"devDependencies":{"vitest":"3.0.0"}}"#,
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("node_modules/.bin")).unwrap();
        fs::write(dir.path().join("node_modules/.bin/vitest"), "").unwrap();
        assert_eq!(
            Project::detect(dir.path(), crate::ast::Language::TypeScript).kind,
            RunnerKind::Vitest
        );

        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("package.json"),
            r#"{"devDependencies":{"jest":"30.0.0"}}"#,
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("node_modules/.bin")).unwrap();
        fs::write(dir.path().join("node_modules/.bin/jest"), "").unwrap();
        assert_eq!(
            Project::detect(dir.path(), crate::ast::Language::JavaScript).kind,
            RunnerKind::Jest
        );
    }

    #[test]
    fn cargo_scope_passes_feature_flags() {
        let project = Project {
            kind: RunnerKind::Cargo,
            language: crate::ast::Language::Rust,
            root: PathBuf::from("."),
            package_dir: PathBuf::new(),
            python: "python3".into(),
            reason: None,
        };
        let scope = Scope {
            files: Vec::new(),
            filter: None,
            target: Some("macros".into()),
            include_lib: true,
            features: vec!["kv".into(), "std".into()],
            all_features: false,
        };
        assert_eq!(
            project.command_line(&scope),
            "cargo test --features kv,std --lib --test macros"
        );
        let args: Vec<String> = project
            .test_command(Path::new("/tmp"), &scope)
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert_eq!(
            args,
            vec!["test", "--features", "kv,std", "--lib", "--test", "macros"]
        );
        let compile: Vec<String> = project
            .compile_command(&scope)
            .expect("compile command")
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert_eq!(
            compile,
            vec![
                "test",
                "--no-run",
                "--features",
                "kv,std",
                "--lib",
                "--test",
                "macros"
            ]
        );

        let all = Scope {
            all_features: true,
            features: Vec::new(),
            ..scope
        };
        assert_eq!(
            project.command_line(&all),
            "cargo test --all-features --lib --test macros"
        );
        let args: Vec<String> = project
            .test_command(Path::new("/tmp"), &all)
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert_eq!(
            args,
            vec!["test", "--all-features", "--lib", "--test", "macros"]
        );
    }

    #[test]
    fn parses_cargo_and_pytest_lines() {
        let (p, f) = parse_verbose_lines(
            "test parser::tests::adds ... ok\ntest parser::tests::fails ... FAILED\n\
             tests/test_x.py::test_ok PASSED [ 50%]\ntests/test_x.py::test_bad FAILED [100%]\n",
            "",
        );
        assert!(p.iter().any(|n| n.contains("adds")));
        assert_eq!(f.iter().filter(|n| n.contains("fails")).count(), 1, "{f:?}");
        assert!(p.iter().any(|n| n.contains("test_ok")), "{p:?}");
        assert!(f.iter().any(|n| n.contains("test_bad")), "{f:?}");
    }
}

#[cfg(test)]
mod timeout_tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn timeout_kills_process_group_quickly() {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 5"]);
        let started = Instant::now();
        let out = run_command(cmd, dir.path(), Duration::from_millis(150)).unwrap();
        assert!(out.timed_out);
        assert!(!out.success);
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn restore_guard_restores_after_panic() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        fs::write(&path, b"original").unwrap();
        let p = path.clone();
        let result = std::panic::catch_unwind(move || {
            let _guard = RestoreGuard::new(&p, b"original".to_vec()).unwrap();
            write_replacing(&p, b"mutated").unwrap();
            panic!("boom");
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    }
}
