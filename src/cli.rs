use clap::{Parser, Subcommand};
use rhizome::completions::CompletionShell;
use rhizome::output::OutputArgs;

#[derive(Debug, Parser)]
#[command(
    name = "humus",
    version,
    about = "Global $HOME cross-repo memory and todo CLI"
)]
pub struct Cli {
    #[command(flatten)]
    pub output: OutputArgs,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Initialize the global humus store
    Init,
    /// Manage global todos
    Todo {
        #[command(subcommand)]
        action: TodoAction,
    },
    /// Manage host-local Markdown scratchpads
    Scratch {
        #[command(subcommand)]
        action: ScratchAction,
    },
    /// Promote a scratchpad into a distilled knowledge note
    Promote {
        /// Scratchpad name or path
        scratch: String,
        /// Evidence references (required unless --as-hypothesis)
        #[arg(long)]
        evidence: Vec<String>,
        /// Optional title override
        #[arg(long)]
        title: Option<String>,
        /// Promote as an unverified hypothesis
        #[arg(long)]
        as_hypothesis: bool,
        /// Reason for promoting as a hypothesis
        #[arg(long)]
        reason: Option<String>,
    },
    /// Lexical search over knowledge notes (excludes state/ and hypotheses by default)
    Search {
        query: String,
        #[arg(long)]
        include_hypotheses: bool,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Read a knowledge note by ID or path
    Get { id_or_path: String },
    /// Validate knowledge frontmatter, todos.jsonl, and check for sync conflicts
    Validate,
    /// Audit store for sync conflicts, missing evidence, unreadable notes, and hypotheses
    Audit,
    /// Verify store directories, config, .stignore, and lock directory
    Doctor,
    /// Show store status summary
    Status,
    /// Print machine-readable CLI capability schema
    Capabilities,
    /// Generate shell completions
    Completions { shell: CompletionShell },
}

#[derive(Debug, Subcommand)]
pub enum TodoAction {
    /// Add a new global todo
    Add {
        text: String,
        #[arg(long)]
        scope: Option<String>,
    },
    /// List global todos
    List {
        #[arg(long)]
        all: bool,
        #[arg(long)]
        scope: Option<String>,
    },
    /// Mark a todo as done
    Done { id: String },
    /// Reopen a todo
    Reopen { id: String },
    /// Drop a todo
    Drop { id: String },
}

#[derive(Debug, Subcommand)]
pub enum ScratchAction {
    /// Create a new host-local scratchpad
    New {
        /// Name or title for the scratchpad
        name: String,
    },
    /// List host-local scratchpads
    List,
    /// Show a host-local scratchpad
    Show { name: String },
}
