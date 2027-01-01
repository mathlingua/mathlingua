use crate::events::{EventFilter, Level, Scope};
use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(name = "mlg")]
#[command(version, about, long_about = None)]
#[command(arg_required_else_help = true)]
pub struct Cli {
    #[arg(
        long = "scope",
        value_enum,
        value_delimiter = ',',
        global = true,
        hide = true
    )]
    pub scopes: Vec<CliEventScope>,

    #[arg(
        long = "level",
        value_enum,
        value_delimiter = ',',
        global = true,
        hide = true
    )]
    pub levels: Vec<CliEventLevel>,

    #[arg(
        long = "show-markers",
        global = true,
        default_value_t = false,
        hide = true
    )]
    pub show_markers: bool,

    #[command(subcommand)]
    pub command: Command,
}

impl Cli {
    pub fn event_filter(&self) -> EventFilter {
        let scopes = if self.scopes.is_empty() {
            vec![Scope::User]
        } else {
            self.scopes.iter().copied().map(Into::into).collect()
        };
        let levels = if self.levels.is_empty() {
            Level::all().to_vec()
        } else {
            self.levels.iter().copied().map(Into::into).collect()
        };

        EventFilter::new()
            .with_scopes(scopes)
            .with_levels(levels)
            .include_markers(self.show_markers)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum CliEventScope {
    User,
    System,
}

impl From<CliEventScope> for Scope {
    fn from(value: CliEventScope) -> Self {
        match value {
            CliEventScope::User => Scope::User,
            CliEventScope::System => Scope::System,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum CliEventLevel {
    Log,
    Warning,
    Error,
    Debug,
}

impl From<CliEventLevel> for Level {
    fn from(value: CliEventLevel) -> Self {
        match value {
            CliEventLevel::Log => Level::Log,
            CliEventLevel::Warning => Level::Warning,
            CliEventLevel::Error => Level::Error,
            CliEventLevel::Debug => Level::Debug,
        }
    }
}

#[derive(Clone, Debug, Subcommand)]
pub enum Command {
    /// Check the collection for errors
    #[command(
        long_about = "Check the collection for errors. If any top-level item is missing an Id: section, run `mlg id` to generate missing IDs before checking again."
    )]
    Check(CheckArgs),

    /// Delete the collection's exported site if it exists
    Clean,

    #[command(hide = true)]
    Debug,

    /// Export the collection to a static site
    Export(ExportArgs),

    #[command(hide = true)]
    Extract(ExtractArgs),

    /// Format the collection's files
    Format,

    /// Generate and insert missing Id: sections on top-level items
    Id,

    /// Print high-level statistics for the collection
    Info(InfoArgs),

    /// Scaffold a new collection
    Init,

    /// Search theorems and axioms to synthesize missing Appendix: . justification: entries
    Justify(JustifyArgs),

    #[command(hide = true)]
    Lsp,

    /// Record a new release in the collection's metadata
    #[command(hide = true)]
    Release(ReleaseArgs),

    #[command(hide = true)]
    Report(ReportArgs),

    /// Search items and definitions in the collection
    #[command(hide = true)]
    Search(SearchArgs),

    /// Inspect the collection layout, table of contents, and items
    #[command(hide = true)]
    Structure(StructureArgs),

    /// Print the mlg version
    Version,

    /// View the collection while watching for changes
    View(ViewArgs),

    #[command(name = "whte_rbt.obj", hide = true)]
    WhteRbtObj,
}

#[derive(Clone, Debug, Args, PartialEq, Eq)]
pub struct JustifyArgs {
    /// Maximum backward-chaining proof depth
    #[arg(long = "max-depth", default_value_t = 3)]
    pub max_depth: usize,

    /// Preview proposed justifications without modifying source files
    #[arg(long = "dry-run", default_value_t = false)]
    pub dry_run: bool,

    /// Display unified diffs of proposed justification edits
    #[arg(long = "diff", default_value_t = false)]
    pub diff: bool,

    /// Optional source file paths to justify (defaults to all files in the collection)
    pub paths: Vec<PathBuf>,
}

#[derive(Clone, Debug, Args, PartialEq, Eq)]
pub struct CheckArgs {
    #[arg(long, default_value_t = false, conflicts_with = "watch", hide = true)]
    pub json: bool,

    #[arg(
        long = "diagnostic-schema",
        default_value_t = false,
        conflicts_with = "watch",
        hide = true
    )]
    pub diagnostic_schema: bool,

    /// Recheck on Mathlingua source or collection configuration changes.
    #[arg(long, default_value_t = false)]
    pub watch: bool,

    #[arg(value_name = "PATH")]
    pub paths: Vec<PathBuf>,
}

#[derive(Clone, Debug, Args, PartialEq, Eq)]
pub struct ExportArgs {
    /// Sub-path the site is served from, e.g. `/my-repo`. When omitted, it is
    /// inferred from the git remote for GitHub Pages project sites; pass `/` to
    /// deploy at a domain root.
    #[arg(long, value_name = "PATH")]
    pub base_path: Option<String>,

    /// Custom domain to write to a `CNAME` file (also serves the site at the root).
    #[arg(long, value_name = "DOMAIN")]
    pub cname: Option<String>,

    /// Replace the output directory if it already exists and is not empty.
    #[arg(long, default_value_t = false)]
    pub force: bool,
}

#[derive(Clone, Debug, Args, PartialEq, Eq)]
pub struct ExtractArgs {
    /// The `Id:` of the top-level item to extract.
    #[arg(value_name = "ID")]
    pub id: String,
}

#[derive(Clone, Debug, Args, PartialEq, Eq)]
pub struct ReportArgs {
    /// The `Id:` of each top-level item to include in the report.
    #[arg(value_name = "ID", required = true, num_args = 1..)]
    pub ids: Vec<String>,
}

#[derive(Clone, Debug, Args, PartialEq, Eq)]
pub struct ReleaseArgs {
    #[arg(long, value_name = "TEXT")]
    pub summary: String,

    /// Show what the release would record without writing any files.
    #[arg(long, default_value_t = false)]
    pub dry_run: bool,

    /// Also show a diff of each item whose contents changed.
    #[arg(long, default_value_t = false)]
    pub diff: bool,
}

#[derive(Clone, Debug, Args, PartialEq, Eq)]
pub struct ViewArgs {
    #[arg(long, default_value_t = 3000)]
    pub port: u16,

    /// Keep running through source errors and refresh when files change.
    #[arg(long, default_value_t = false)]
    pub watch: bool,

    /// Internal option: only refresh the rendered view for this specific file path.
    #[arg(long = "focus-file", hide = true)]
    pub focus_file: Option<PathBuf>,
}

#[derive(Clone, Debug, Args, PartialEq, Eq)]
pub struct SearchArgs {
    /// The search term or query string to find across items and definitions.
    #[arg(value_name = "QUERY")]
    pub query: String,

    /// Output results in JSON format.
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Clone, Debug, Args, PartialEq, Eq)]
pub struct InfoArgs {
    /// Output statistics in JSON format.
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Clone, Debug, Args, PartialEq, Eq)]
pub struct StructureArgs {
    /// Output collection structure in JSON format.
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::{
        CheckArgs, Cli, CliEventLevel, CliEventScope, Command, ExportArgs, ExtractArgs, InfoArgs,
        JustifyArgs, ReleaseArgs, ReportArgs, ViewArgs,
    };
    use clap::{CommandFactory, Parser};
    use std::path::PathBuf;

    #[test]
    fn verify_cli() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_check_without_paths() {
        let cli = Cli::parse_from(["mlg", "check"]);

        assert!(matches!(
            cli.command,
            Command::Check(CheckArgs {
                json: false,
                diagnostic_schema: false,
                watch: false,
                paths,
            }) if paths.is_empty()
        ));
    }

    #[test]
    fn parses_check_with_multiple_paths() {
        let cli = Cli::parse_from(["mlg", "check", "content", "notes/example.mlg"]);

        assert!(matches!(
            cli.command,
            Command::Check(CheckArgs {
                json: false,
                diagnostic_schema: false,
                watch: false,
                paths,
            })
                if paths == vec![PathBuf::from("content"), PathBuf::from("notes/example.mlg")]
        ));
    }

    #[test]
    fn parses_format() {
        let cli = Cli::parse_from(["mlg", "format"]);
        assert!(matches!(cli.command, Command::Format));
    }

    #[test]
    fn format_rejects_ids_flag() {
        assert!(Cli::try_parse_from(["mlg", "format", "--ids"]).is_err());
    }

    #[test]
    fn parses_id() {
        let cli = Cli::parse_from(["mlg", "id"]);
        assert!(matches!(cli.command, Command::Id));
    }

    #[test]
    fn parses_info_defaults_and_json() {
        let cli = Cli::parse_from(["mlg", "info"]);
        assert!(matches!(cli.command, Command::Info(InfoArgs { json: false })));

        let cli = Cli::parse_from(["mlg", "info", "--json"]);
        assert!(matches!(cli.command, Command::Info(InfoArgs { json: true })));
    }

    #[test]
    fn parses_lsp() {
        let cli = Cli::parse_from(["mlg", "lsp"]);
        assert!(matches!(cli.command, Command::Lsp));
    }

    #[test]
    fn parses_check_json_flags() {
        let cli = Cli::parse_from(["mlg", "check", "--json", "--diagnostic-schema"]);

        assert!(matches!(
            cli.command,
            Command::Check(CheckArgs {
                json: true,
                diagnostic_schema: true,
                watch: false,
                paths,
            }) if paths.is_empty()
        ));
    }

    #[test]
    fn parses_hidden_debug_command() {
        let cli = Cli::parse_from(["mlg", "debug"]);

        assert!(matches!(cli.command, Command::Debug));
    }

    #[test]
    fn parses_check_watch() {
        let cli = Cli::parse_from(["mlg", "check", "--watch"]);

        assert!(matches!(
            cli.command,
            Command::Check(CheckArgs { watch: true, .. })
        ));
    }

    #[test]
    fn check_watch_conflicts_with_json_output() {
        assert!(Cli::try_parse_from(["mlg", "check", "--watch", "--json"]).is_err());
        assert!(Cli::try_parse_from(["mlg", "check", "--watch", "--diagnostic-schema"]).is_err());
    }

    #[test]
    fn parses_export_defaults() {
        let cli = Cli::parse_from(["mlg", "export"]);

        assert!(matches!(
            cli.command,
            Command::Export(ExportArgs {
                base_path: None,
                cname: None,
                force: false
            })
        ));
    }

    #[test]
    fn parses_export_force() {
        let cli = Cli::parse_from(["mlg", "export", "--force"]);

        assert!(matches!(
            cli.command,
            Command::Export(ExportArgs {
                base_path: None,
                cname: None,
                force: true
            })
        ));
    }

    #[test]
    fn parses_export_github_pages_options() {
        let cli = Cli::parse_from([
            "mlg",
            "export",
            "--base-path",
            "/mathlore",
            "--cname",
            "math.example.org",
        ]);

        assert!(matches!(
            cli.command,
            Command::Export(ExportArgs { base_path: Some(base_path), cname: Some(cname), force: false })
                if base_path == "/mathlore" && cname == "math.example.org"
        ));
    }

    #[test]
    fn parses_clean_command() {
        let cli = Cli::parse_from(["mlg", "clean"]);

        assert!(matches!(cli.command, Command::Clean));
    }

    #[test]
    fn parses_hidden_whte_rbt_obj_command() {
        let cli = Cli::parse_from(["mlg", "whte_rbt.obj"]);

        assert!(matches!(cli.command, Command::WhteRbtObj));
    }

    #[test]
    fn parses_hidden_extract_command() {
        let cli = Cli::parse_from(["mlg", "extract", "11111111-1111-4111-8111-111111111111"]);

        assert!(matches!(
            cli.command,
            Command::Extract(ExtractArgs { id })
                if id == "11111111-1111-4111-8111-111111111111"
        ));
    }

    #[test]
    fn extract_requires_an_id() {
        let result = Cli::try_parse_from(["mlg", "extract"]);

        assert!(result.is_err(), "extract should require an id");
    }

    #[test]
    fn parses_hidden_report_command_with_several_ids() {
        let cli = Cli::parse_from(["mlg", "report", "first-id", "second-id"]);

        assert!(matches!(
            cli.command,
            Command::Report(ReportArgs { ids })
                if ids == vec!["first-id".to_string(), "second-id".to_string()]
        ));
    }

    #[test]
    fn report_requires_at_least_one_id() {
        let result = Cli::try_parse_from(["mlg", "report"]);

        assert!(result.is_err(), "report should require an id");
    }

    #[test]
    fn help_does_not_show_hidden_commands() {
        let mut command = Cli::command();
        let mut help = Vec::new();
        command.write_long_help(&mut help).unwrap();
        let help = String::from_utf8(help).unwrap();

        assert!(
            !help
                .lines()
                .any(|line| line.trim_start().starts_with("debug"))
        );
        assert!(!help.contains("whte_rbt.obj"));
        assert!(
            !help
                .lines()
                .any(|line| line.trim_start().starts_with("extract"))
        );
        assert!(
            !help
                .lines()
                .any(|line| line.trim_start().starts_with("report"))
        );
        assert!(
            help.lines()
                .any(|line| line.trim_start().starts_with("id "))
        );
        assert!(
            help.lines()
                .any(|line| line.trim_start().starts_with("info "))
        );
    }

    #[test]
    fn parses_global_event_filter_flags() {
        let cli = Cli::parse_from([
            "mlg",
            "--scope",
            "user,system",
            "--level",
            "warning,error",
            "--show-markers",
            "check",
        ]);

        assert_eq!(cli.scopes, vec![CliEventScope::User, CliEventScope::System]);
        assert_eq!(
            cli.levels,
            vec![CliEventLevel::Warning, CliEventLevel::Error]
        );
        assert!(cli.show_markers);
    }

    #[test]
    fn parses_release_with_a_summary() {
        let cli = Cli::parse_from(["mlg", "release", "--summary", "first cut"]);

        assert!(matches!(
            cli.command,
            Command::Release(ReleaseArgs { summary, dry_run: false, diff: false })
                if summary == "first cut"
        ));
    }

    #[test]
    fn parses_release_dry_run_and_diff_flags() {
        let cli = Cli::parse_from(["mlg", "release", "--summary", "x", "--dry-run", "--diff"]);

        assert!(matches!(
            cli.command,
            Command::Release(ReleaseArgs {
                dry_run: true,
                diff: true,
                ..
            })
        ));
    }

    #[test]
    fn release_requires_a_summary() {
        let result = Cli::try_parse_from(["mlg", "release"]);

        assert!(result.is_err(), "release should require --summary");
    }

    #[test]
    fn parses_view_with_a_custom_port() {
        let cli = Cli::parse_from(["mlg", "view", "--port", "4000"]);

        assert!(matches!(
            cli.command,
            Command::View(ViewArgs {
                port: 4000,
                watch: false,
                focus_file: None,
            })
        ));
    }

    #[test]
    fn parses_view_watch() {
        let cli = Cli::parse_from(["mlg", "view", "--watch"]);

        assert!(matches!(
            cli.command,
            Command::View(ViewArgs {
                port: 3000,
                watch: true,
                focus_file: None,
            })
        ));
    }

    #[test]
    fn parses_hidden_view_focus_file() {
        let cli = Cli::parse_from(["mlg", "view", "--watch", "--focus-file", "content/a.mlg"]);

        assert!(matches!(
            cli.command,
            Command::View(ViewArgs {
                port: 3000,
                watch: true,
                focus_file: Some(path),
            }) if path == PathBuf::from("content/a.mlg")
        ));

        let help = <Cli as clap::CommandFactory>::command()
            .find_subcommand_mut("view")
            .expect("view subcommand")
            .render_help()
            .to_string();
        assert!(
            !help.contains("focus-file"),
            "focus-file should remain hidden from help output"
        );
    }

    #[test]
    fn parses_justify_defaults_and_flags() {
        let cli = Cli::parse_from(["mlg", "justify"]);
        assert!(matches!(
            cli.command,
            Command::Justify(JustifyArgs {
                max_depth: 3,
                dry_run: false,
                diff: false,
                paths,
            }) if paths.is_empty()
        ));

        let cli = Cli::parse_from([
            "mlg",
            "justify",
            "--max-depth",
            "4",
            "--dry-run",
            "--diff",
            "content/a.mlg",
        ]);
        assert!(matches!(
            cli.command,
            Command::Justify(JustifyArgs {
                max_depth: 4,
                dry_run: true,
                diff: true,
                paths,
            }) if paths == vec![PathBuf::from("content/a.mlg")]
        ));
    }
}
