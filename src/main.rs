use clap::{Parser, Subcommand};
use parrot::git::DiffMode;
use parrot::report::{FailOn, Format};
use parrot::{report, runner, Options};
use std::io::IsTerminal;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "parrot",
    version,
    about = "Diff-scoped AST linting + mutation testing for parroted AI-generated tests",
    long_about = "parrot audits only the lines, functions and tests touched by a git diff.\n\n\
        Stage 1 anchors tree-sitter AST rules (PAR001-PAR011) to changed test\n\
        functions; Stage 2 generates mutants on changed production expressions and\n\
        runs scoped tests with strict timeouts and guaranteed restoration.\n\n\
        Use `parrot install-agent` to set up coding agents.\n\n\
        Exit codes: 0 clean, 1 findings (or survivors with --fail-on-survivors),\n\
        2 usage/internal error, 3 baseline tests failed, 130 interrupted.",
    after_help = "Examples:\n  parrot\n  parrot --tui\n  parrot diff main..HEAD\n  parrot check --static-only\n  parrot diff main..HEAD --format json --fail-on-survivors\n  parrot diff --max-mutants 25 --timeout-multiplier 3"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Output format
    #[arg(long, global = true, value_enum, default_value_t = Format::Text)]
    format: Format,

    /// Run only the static AST rules (no test execution)
    #[arg(long, global = true)]
    static_only: bool,

    /// Maximum number of mutants to run (default: 25)
    #[arg(long, global = true)]
    max_mutants: Option<usize>,

    /// Per-mutant timeout as a multiple of the baseline test duration (default: 3)
    #[arg(long, global = true)]
    timeout_multiplier: Option<f64>,

    /// Exit non-zero when any finding is reported or any mutant survives
    #[arg(long, global = true)]
    fail_on_survivors: bool,

    /// When to exit 1: none, errors, findings (default), or survivors
    #[arg(long, global = true, value_enum)]
    fail_on: Option<FailOn>,

    /// Ignore findings and survivors listed in a baseline JSON file
    #[arg(long, global = true, value_name = "FILE")]
    baseline: Option<PathBuf>,

    /// Write current findings and survivors to a baseline JSON file
    #[arg(long, global = true, value_name = "FILE")]
    write_baseline: Option<PathBuf>,

    /// Config file path (default: .parrot.toml at the repository root)
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,

    /// Parallel isolated workers for JS/Python mutants (Rust runs serially to
    /// reuse its incremental target directory)
    #[arg(long, global = true)]
    jobs: Option<usize>,

    /// Generate the mutant plan without executing any tests
    #[arg(long, global = true)]
    dry_run: bool,

    /// Suppress progress output on stderr
    #[arg(long, global = true)]
    quiet: bool,

    /// Browse the results in an interactive terminal view after the run
    #[arg(long, global = true)]
    tui: bool,

    /// Always exit 0 when the run completes, even with findings or survivors
    #[arg(long, global = true)]
    report_only: bool,

    /// Disable the incremental mutation cache (.parrot/cache.json)
    #[arg(long, global = true)]
    no_cache: bool,

    /// Disable call-based test selection (run every test file in scope)
    #[arg(long, global = true)]
    no_test_selection: bool,

    /// Run every test for each language instead of the narrowed scope
    #[arg(long, global = true)]
    full_suite: bool,

    /// Report a survivor after one passing run (skip the confirmation re-run)
    #[arg(long, global = true)]
    no_confirm_survivors: bool,

    /// Extra cargo features for Rust test runs (comma-separated, repeatable)
    #[arg(long, global = true, value_name = "FEATURES", value_delimiter = ',')]
    cargo_features: Vec<String>,

    /// Run Rust tests with --all-features
    #[arg(long, global = true)]
    all_features: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Inspect a branch or commit range (default: working tree vs HEAD)
    Diff {
        /// e.g. main..HEAD, origin/main...feature
        range: Option<String>,
    },
    /// Same as diff, but with an explicit static-only switch
    Check {
        /// e.g. main..HEAD
        range: Option<String>,
        /// Skip mutation execution
        #[arg(long)]
        static_only: bool,
    },
    /// Install agent skill files and a Stop hook (Claude Code, Codex, Cursor)
    InstallAgent {
        /// claude, codex, cursor, or all
        #[arg(long, default_value = "all")]
        tool: String,
    },
    /// Run a small MCP server (stdio) so coding agents can call Parrot
    Mcp,
}

fn main() {
    let cli = Cli::parse();
    runner::install_signal_handlers();

    if matches!(cli.command, Some(Command::Mcp)) {
        if let Err(e) = parrot::mcp::serve() {
            eprintln!("parrot: {e:#}");
            runner::exit_with_code(2);
        }
        runner::exit_with_code(0);
    }

    if let Some(Command::InstallAgent { tool }) = &cli.command {
        let result = std::env::current_dir()
            .map_err(anyhow::Error::from)
            .and_then(|cwd| parrot::git::Repo::discover(&cwd))
            .and_then(|repo| parrot::agent::install(&repo.root, tool));
        match result {
            Ok(files) => {
                for file in files {
                    println!("wrote {}", file.display());
                }
                println!(
                    "Add .parrot/ to .gitignore and commit the agent files you want to share."
                );
                runner::exit_with_code(0);
            }
            Err(e) => {
                eprintln!("parrot: {e:#}");
                runner::exit_with_code(2);
            }
        }
    }

    let (range, static_only) = match &cli.command {
        Some(Command::Diff { range }) => (range.clone(), cli.static_only),
        Some(Command::Check { range, static_only }) => {
            (range.clone(), cli.static_only || *static_only)
        }
        Some(Command::InstallAgent { .. }) | Some(Command::Mcp) | None => (None, cli.static_only),
    };
    let mode = match range {
        Some(r) if !r.trim().is_empty() => DiffMode::Range(r),
        _ => DiffMode::WorkingTree,
    };
    if cli.tui && cli.format != Format::Text {
        eprintln!("parrot: --tui works only with --format text");
        runner::exit_with_code(2);
    }
    if let Some(multiplier) = cli.timeout_multiplier {
        if !(0.1..=100.0).contains(&multiplier) {
            eprintln!("parrot: --timeout-multiplier must be between 0.1 and 100");
            runner::exit_with_code(2);
        }
    }

    let options = Options {
        mode,
        static_only,
        max_mutants: cli.max_mutants,
        timeout_multiplier: cli.timeout_multiplier,
        jobs: cli.jobs,
        quiet: cli.quiet || cli.format.is_machine(),
        dry_run: cli.dry_run,
        fail_on: cli.fail_on,
        fail_on_survivors: cli.fail_on_survivors,
        baseline: cli.baseline,
        write_baseline: cli.write_baseline,
        config: cli.config,
        no_cache: cli.no_cache,
        no_test_selection: cli.no_test_selection,
        full_suite: cli.full_suite,
        confirm_survivors: !cli.no_confirm_survivors,
        cargo_features: cli.cargo_features,
        all_features: cli.all_features,
    };

    match parrot::run(options) {
        Ok(outcome) => {
            if cli.tui && std::io::stdout().is_terminal() {
                if let Err(e) = parrot::tui::run(&outcome) {
                    eprintln!("parrot: {e:#}");
                    runner::exit_with_code(2);
                }
            } else {
                if cli.tui && !cli.quiet {
                    eprintln!("parrot: --tui needs an interactive terminal; showing text output");
                }
                report::print(&outcome, cli.format);
            }
            let code = if cli.report_only {
                0
            } else {
                outcome.exit_code()
            };
            runner::exit_with_code(code);
        }
        Err(e) => {
            eprintln!("parrot: {e:#}");
            runner::exit_with_code(2);
        }
    }
}
