mod api;
mod commands;
mod config;
mod listen;
mod models;
mod output;
mod proxy;
mod stages;
mod taskref;

use std::path::PathBuf;

use anyhow::Result;
use clap::builder::RangedI64ValueParser;
use clap::{Parser, Subcommand};

/// Taskshoot task operations CLI.
///
/// Authentication (in order of precedence):
/// 1. Command line flags (--org)
/// 2. TASKSHOOT_CLI_API_KEY / TASKSHOOT_CLI_ORGANIZATION environment variables
/// 3. ~/.config/taskshoot/config.yml (see `taskshoot config init`), with the
///    YAML printed by its config_override_command merged over it
///
/// TASKSHOOT_CLI_API_ORIGIN, or api_origin in the config file, overrides the API
/// origin (default: https://taskshoot-api.cyberneura.com; use
/// http://127.0.0.1:8008 for local dev).
#[derive(Parser)]
#[command(name = "taskshoot", version, about = "Taskshoot task operations CLI")]
struct Cli {
    /// Output raw JSON (for AI agents / scripting)
    #[arg(long, global = true)]
    json: bool,
    /// Organization code name (overrides TASKSHOOT_CLI_ORGANIZATION)
    #[arg(long, global = true)]
    org: Option<String>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show the authenticated user (whoami)
    Me,
    /// List organizations the API key can access
    Orgs,
    /// List projects in the organization
    Projects,
    /// List users in the organization (id / handle name / display name)
    Users,
    /// Show one user: "me", a handle name, a display name, or a user id
    User { user: String },
    /// List workflows and their stages for a project
    Workflows {
        #[arg(long)]
        project: String,
    },
    /// List task categories for a project
    Categories {
        #[arg(long)]
        project: String,
    },
    /// List the priority options of a project (smaller value = higher priority)
    Priorities {
        #[arg(long)]
        project: String,
    },
    /// Create / update a task category (requires the manager role or higher)
    #[command(subcommand)]
    Category(CategoryCmd),
    /// List tasks in a project (or in several, merged). Without --project,
    /// every non-archived project of the organization is listed
    Tasks {
        /// Project key. Repeatable and comma-separated; multiple projects are
        /// OR'd into one list (e.g. --project GENERAL,SALES). Omit it to cover
        /// every non-archived project (see --include-archived-projects), in
        /// which case a project whose workflows do not define the status label
        /// is skipped with a warning instead of failing the command. --limit
        /// then applies per project
        #[arg(long, value_delimiter = ',')]
        project: Vec<String>,
        /// Filter by status label (e.g. 起案) or numeric value (server-side).
        /// Repeatable and comma-separated; multiple values are OR'd
        /// (e.g. --status 起案,対応中)
        #[arg(long, value_delimiter = ',')]
        status: Vec<String>,
        /// Exclude these statuses (label or numeric; repeatable and
        /// comma-separated). Cannot be combined with --status
        #[arg(long, value_delimiter = ',', conflicts_with = "status")]
        exclude_status: Vec<String>,
        /// Exclude tasks in these lifecycle phases (label or english value;
        /// repeatable and comma-separated). phase is independent of status --
        /// e.g. "無効" (invalid) keeps its status, so only this excludes it.
        /// Values: 進行中/in_progress 完了/done 無効/invalid 却下/rejected
        /// 中止/cancelled 検収/acceptance 着手前承認/pre_approval
        #[arg(long, value_delimiter = ',')]
        exclude_phase: Vec<String>,
        /// Filter by assignee: "me", handle name, display name, or user id
        /// (server-side)
        #[arg(long)]
        assignee: Option<String>,
        /// Filter to tasks mentioning the user ("me", handle name, display
        /// name, or user id) via @handle in description/comments, including
        /// mention groups the user belongs to (server-side)
        #[arg(long)]
        mentioned: Option<String>,
        /// Filter to tasks assigned to the user OR mentioning them (the union
        /// of --assignee and --mentioned). Bot work loops should use
        /// --assignee me instead: mentions are answered in real time by
        /// taskshoot-socket-agent. Sent as two requests per project and
        /// merged, so --limit applies to each half
        #[arg(long, conflicts_with_all = ["assignee", "mentioned"])]
        mentioned_or_assignee: Option<String>,
        /// Only untracked (casual) tasks
        #[arg(long)]
        untracked: bool,
        /// Only tracked tasks
        #[arg(long, conflicts_with = "untracked")]
        tracked: bool,
        /// Filter by Bot Ready flag (true/false); bot loops use --bot-ready true
        #[arg(long)]
        bot_ready: Option<bool>,
        /// Drop tasks that are blocked by a task that is not closed yet
        /// (server-side). Bot loops use it with --bot-ready true, so a task
        /// whose prerequisite is unfinished is not picked up
        #[arg(long)]
        exclude_blocked: bool,
        /// Filter by due date (server-side): overdue = due before today,
        /// today = due today or earlier, week = due within 7 days (overdue
        /// included), none = no due date. overdue / today / week leave out
        /// closed tasks. "Today" is the date in the API key user's timezone
        #[arg(long, value_parser = ["overdue", "today", "week", "none"])]
        due: Option<String>,
        /// Filter by category: name (case-insensitive) or id (server-side).
        /// Repeatable and comma-separated; multiple values are OR'd
        /// (e.g. --category bug,chore). A name is resolved per project, since
        /// that is the only scope it is unique in -- in a --project-less sweep
        /// a project defining none of the names is skipped with a warning
        #[arg(long, value_delimiter = ',')]
        category: Vec<String>,
        /// Filter by label (exact match; server-side). Repeatable, not
        /// comma-separated -- like `task create/update --label`, a label may
        /// contain a comma. Multiple values are OR'd and the result is AND'd
        /// with the other filters (e.g. --label frontend --label design)
        #[arg(long)]
        label: Vec<String>,
        /// Also sweep archived projects, which are skipped by default. Rejected
        /// together with --project, which always lists the project it names,
        /// archived or not
        #[arg(long, conflicts_with = "project")]
        include_archived_projects: bool,
        /// Max tasks returned per project and per request (1-500; default 200,
        /// or 500 when a status, phase, assignee, mentioned,
        /// mentioned-or-assignee, bot-ready, category or label filter is used)
        #[arg(long)]
        limit: Option<u32>,
        /// Print only how many tasks matched, instead of the list. Prints the
        /// bare number, or {"count": N} with --json. Useful to decide whether
        /// there is any work before handing the list to an AI agent. The count
        /// is what the same command would list, so it is capped by --limit
        /// (a truncated result still warns on stderr)
        #[arg(long)]
        count: bool,
    },
    /// Search tasks across the organization (hybrid bigram + vector search)
    Search {
        /// Search query (text, or a task ref like KEY-12)
        query: String,
        /// Max results (1-50)
        #[arg(long, default_value_t = 20)]
        limit: u32,
        /// Filter by category: name (case-insensitive) or id (server-side).
        /// Repeatable and comma-separated; multiple values are OR'd. Search
        /// spans every project and a category name is only unique within one,
        /// so a name matches that category in every project that defines it
        #[arg(long, value_delimiter = ',')]
        category: Vec<String>,
    },
    /// Operate on a single task (reference: KEY-N, or UUID with --project)
    // TaskCmd is by far the largest variant (Update/Create etc. have many fields),
    // so it is Boxed to keep Cmd's size difference small and avoid
    // clippy::large_enum_variant (clap has a blanket impl for Box<T: Subcommand>,
    // so it works as-is).
    #[command(subcommand)]
    Task(Box<TaskCmd>),
    /// List / mark-read your notifications (bot mention inbox; user-scoped)
    #[command(subcommand)]
    Notifications(NotificationsCmd),
    /// Stream notifications as JSON Lines over a WebSocket (bot mention inbox,
    /// without the polling delay). Reconnects on its own and replays what was
    /// missed while disconnected, but the catchup is capped server-side: keep
    /// polling as a backstop. Notifications go to stdout, connection logs to
    /// stderr
    Listen {
        /// Notification types to receive (repeatable and comma-separated;
        /// e.g. task_mentioned,task_assigned). Default: every type. An unknown
        /// type is rejected by the server rather than silently ignored
        #[arg(long, value_delimiter = ',')]
        types: Vec<String>,
        /// Replay from this notification id instead of the stored cursor
        #[arg(long)]
        since: Option<String>,
        /// State file holding the cursor and recently delivered ids
        /// (default: ~/.config/taskshoot/state/listen-<host>-<user id>.json)
        #[arg(long, conflicts_with = "no_state")]
        state: Option<PathBuf>,
        /// Do not read or write the state file. Nothing is replayed on the
        /// next start unless --since is passed
        #[arg(long)]
        no_state: bool,
        /// Exit after this many notifications (at least 1; default: run until
        /// killed)
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        max_events: Option<u64>,
    },
    /// Inspect or create the config file (~/.config/taskshoot/config.yml)
    #[command(subcommand)]
    Config(ConfigCmd),
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// Print the path of the config file that will be read
    Path,
    /// Create a template config file (readable only by you) if none exists
    Init,
    /// Print the merged configuration, running config_override_command.
    /// The API key is masked.
    Show,
}

#[derive(Subcommand)]
enum NotificationsCmd {
    /// List your notifications (newest first) with the unread count
    List {
        /// Max notifications returned (1-100)
        #[arg(long, default_value_t = 30)]
        limit: u32,
        /// Only unread notifications
        #[arg(long)]
        unread_only: bool,
        /// Notification types to list (repeatable and comma-separated; e.g.
        /// task_mentioned,task_assigned). Default: every type. An unknown type
        /// is rejected by the server rather than silently ignored
        #[arg(long, value_delimiter = ',')]
        types: Vec<String>,
        /// List notifications older than this notification id. Pass the last
        /// ID of a page to walk further back; a page holds at most 100, so a
        /// deeper backlog is only reachable this way
        #[arg(long)]
        before: Option<String>,
    },
    /// Mark notifications as read (by id, or --all). Prints the updated unread
    /// count. Requires a write API key.
    Read {
        /// Notification ids to mark read (repeatable positional)
        ids: Vec<String>,
        /// Mark all unread notifications as read
        #[arg(long)]
        all: bool,
    },
}

/// The server stores `ordering` in a PositiveIntegerField, i.e. a PostgreSQL `integer`
/// with a `>= 0` check, so anything above 2^31-1 fails in the database rather than
/// in the API layer.
///
/// The parser has to be built from `value_parser!(u32)` so that it yields the same
/// type as the field it fills: clap does not convert between a parser's output type
/// and the declared field type, it downcasts, and a mismatch panics at parse time.
/// The activity TTL the server accepts (`MIN_TTL_SECONDS`..=`MAX_TTL_SECONDS`).
/// The server clamps out-of-range values rather than rejecting them, so without
/// this the documented "1-300" would silently not hold (`--ttl 0` would become 1).
fn activity_ttl_value_parser() -> RangedI64ValueParser<u32> {
    clap::value_parser!(u32).range(1..=300)
}

fn ordering_value_parser() -> RangedI64ValueParser<u32> {
    clap::value_parser!(u32).range(0..=2_147_483_647)
}

#[derive(Subcommand)]
enum CategoryCmd {
    /// Create a task category in a project
    Create {
        #[arg(long)]
        project: String,
        #[arg(long)]
        name: String,
        /// Free-form color label used by the web UI (e.g. red)
        #[arg(long)]
        color: Option<String>,
        /// Sort order in the category list (smaller comes first)
        #[arg(long, value_parser = ordering_value_parser())]
        ordering: Option<u32>,
        /// Create it hidden from the task form (can be re-enabled with
        /// `category update --active true`)
        #[arg(long)]
        inactive: bool,
    },
    /// Update a task category (name, color, ordering or active state)
    Update {
        /// Existing category: name (case-insensitive) or id
        category: String,
        #[arg(long)]
        project: String,
        /// New name
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long, value_parser = ordering_value_parser())]
        ordering: Option<u32>,
        /// Show (true) or hide (false) the category in the task form.
        /// Hiding keeps it on the tasks that already use it.
        #[arg(long)]
        active: Option<bool>,
    },
}

/// Emoji reactions on a message. Message ids come from `taskshoot task events`.
#[derive(Subcommand)]
enum ReactionCmd {
    /// Add a reaction (idempotent: adding the same emoji twice is a no-op)
    Add {
        task: String,
        /// Message id (see `taskshoot task events`)
        event: String,
        /// Emoji shortcode, e.g. eyes (see `taskshoot task reaction emojis`).
        /// `allow_hyphen_values` because some shortcodes start with a hyphen
        /// (`-1`); without it clap reads them as an option and rejects the call.
        #[arg(allow_hyphen_values = true)]
        emoji: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// Remove your own reaction (idempotent)
    Remove {
        task: String,
        /// Message id (see `taskshoot task events`)
        event: String,
        /// Emoji shortcode, e.g. eyes (see the note on `add` about `-1`)
        #[arg(allow_hyphen_values = true)]
        emoji: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// List the emoji shortcodes the server accepts
    Emojis,
}

#[derive(Subcommand)]
enum TaskCmd {
    /// Show task details
    Show {
        task: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// Create a task (--title = tracked task / --content = untracked casual task)
    Create {
        #[arg(long)]
        project: String,
        #[arg(long)]
        title: Option<String>,
        /// Create an untracked casual task from this message instead
        /// (tracked-task options cannot be combined)
        #[arg(long, conflicts_with_all = ["title", "description", "status", "assignee", "owner", "priority", "start_available_date", "due_date", "labels", "category", "parent", "template"])]
        content: Option<String>,
        #[arg(long)]
        description: Option<String>,
        /// Status label or numeric value
        #[arg(long)]
        status: Option<String>,
        /// "me", handle name, display name, or user id
        #[arg(long)]
        assignee: Option<String>,
        #[arg(long)]
        owner: Option<String>,
        /// Priority: a label of the project (case-insensitive) or its number.
        /// Smaller numbers are higher priorities (defaults: 10 = High,
        /// 20 = Medium, 30 = Low). List them with `taskshoot priorities`
        #[arg(long)]
        priority: Option<String>,
        /// Earliest date work may start. YYYY-MM-DD. The task list shows it and
        /// deprioritizes the task until then
        #[arg(long)]
        start_available_date: Option<String>,
        /// YYYY-MM-DD
        #[arg(long)]
        due_date: Option<String>,
        /// Repeatable
        #[arg(long = "label")]
        labels: Vec<String>,
        /// Category name or id (see `taskshoot categories`)
        #[arg(long)]
        category: Option<String>,
        /// Parent task (KEY-<number>): creates this task as its child. The
        /// parent must be a tracked task of the same project that has no
        /// parent itself (one level only)
        #[arg(long)]
        parent: Option<String>,
        /// Start from a task template of the project (name, case-insensitive;
        /// managed in the project settings). The template's name prefix is
        /// added to --title unless it already starts with it, its labels are
        /// added to --label, and its details / category are used only when
        /// --description / --category are not given
        #[arg(long)]
        template: Option<String>,
    },
    /// Update task fields
    Update {
        task: String,
        #[arg(long)]
        project: Option<String>,
        /// Status label or numeric value
        #[arg(long)]
        status: Option<String>,
        /// "me", handle name, display name, or user id
        #[arg(long)]
        assignee: Option<String>,
        #[arg(long)]
        owner: Option<String>,
        /// 0-100
        #[arg(long)]
        progress: Option<i64>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        description: Option<String>,
        /// Priority: a label of the project (case-insensitive) or its number.
        /// Smaller numbers are higher priorities (defaults: 10 = High,
        /// 20 = Medium, 30 = Low). List them with `taskshoot priorities`
        #[arg(long)]
        priority: Option<String>,
        /// Earliest date work may start. YYYY-MM-DD. Empty string clears it
        #[arg(long)]
        start_available_date: Option<String>,
        /// YYYY-MM-DD
        #[arg(long)]
        due_date: Option<String>,
        /// Start datetime. ISO8601 (e.g. 2026-07-13T10:20:22+09:00 /
        /// `date -Iseconds`). Empty string clears it.
        #[arg(long)]
        started_at: Option<String>,
        /// Completion datetime. ISO8601 (e.g. 2026-07-13T10:20:22+09:00 /
        /// `date -Iseconds`). Empty string clears it.
        #[arg(long)]
        completed_at: Option<String>,
        /// Repeatable; replaces the whole label list
        #[arg(long = "label")]
        labels: Option<Vec<String>>,
        /// Whether a bot may start working on this task (true/false)
        #[arg(long)]
        bot_ready: Option<bool>,
        /// Category name or id (see `taskshoot categories`). Empty string
        /// clears it.
        #[arg(long)]
        category: Option<String>,
        /// Parent task (KEY-<number>) of the same project. Empty string
        /// removes the parent (the task becomes a top-level task again).
        #[arg(long)]
        parent: Option<String>,
    },
    /// Claim a task: assign to me and move to the in-progress stage (対応中)
    Claim {
        task: String,
        #[arg(long)]
        project: Option<String>,
        /// Override the target stage (label or numeric value)
        #[arg(long)]
        status: Option<String>,
        /// Fail (exit 1, HTTP 409) if the task is already assigned to someone
        /// else. Autonomous bot loops set this to avoid double-processing.
        #[arg(long)]
        if_unassigned: bool,
    },
    /// Complete a task: move to the terminal stage (may enter acceptance phase)
    Complete {
        task: String,
        #[arg(long)]
        project: Option<String>,
        /// Post this comment to the thread after completing
        #[arg(long)]
        comment: Option<String>,
    },
    /// Post a comment to the task thread
    Comment {
        task: String,
        message: String,
        #[arg(long)]
        project: Option<String>,
        /// Attach a file (repeatable)
        #[arg(long = "file")]
        files: Vec<PathBuf>,
    },
    /// Log time spent on a task (shows up in the thread and in the task's total)
    LogTime {
        task: String,
        /// Minutes spent (1-1440 per entry)
        #[arg(long)]
        minutes: u32,
        /// Day the work was done (YYYY-MM-DD). Defaults to today in your timezone.
        #[arg(long)]
        date: Option<String>,
        /// Note shown next to the entry
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        project: Option<String>,
    },
    /// Show the task thread (events)
    Events {
        task: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// List the files attached in the task thread, or download them
    ///
    /// --download saves them and prints each local path (one per line), so an
    /// agent can open an image with its own file reader. Without --out-dir the
    /// files go under a private per-user dir in the temp dir ($TMPDIR/taskshoot-attachments-<uid>/<KEY>-<N>/).
    Attachments {
        task: String,
        #[arg(long)]
        project: Option<String>,
        /// Download the attachments instead of only listing them
        #[arg(long)]
        download: bool,
        /// Only these attachments (repeatable; ids from the listing or `task events`)
        #[arg(long = "id")]
        ids: Vec<String>,
        /// Directory to save into (created if missing). Implies --download.
        /// Used as given: do not point it at a directory other users can write to
        #[arg(long)]
        out_dir: Option<PathBuf>,
    },
    /// Add or remove an emoji reaction on a message in the thread
    #[command(subcommand)]
    Reaction(ReactionCmd),
    /// Promote an untracked task to tracked (assigns a task number)
    Track {
        task: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// Mark a task as blocked by another task (it cannot start until the
    /// blocker is closed). The blocker may be in another project of the
    /// organization. Idempotent; cycles and self-references are rejected
    Block {
        task: String,
        /// The blocking task (KEY-<number>)
        #[arg(long)]
        by: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// Remove a blocked-by relation added with `task block`. Idempotent
    Unblock {
        task: String,
        /// The blocking task (KEY-<number>)
        #[arg(long)]
        by: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// Cancel a task
    Cancel {
        task: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long, default_value = "")]
        reason: String,
    },
    /// Resume a cancelled task
    Resume {
        task: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// Show or set the transient "typing / working" indicator on a task thread
    ///
    /// With no options it prints who is currently shown as active.
    /// --set puts your own indicator up (repeat it to keep it alive; it expires
    /// after --ttl seconds). --clear takes it down early. Posting a message
    /// clears it automatically, so bots usually only need --set and --clear.
    Activity {
        task: String,
        #[arg(long)]
        project: Option<String>,
        /// Put up an indicator. Without --text it shows the default "typing" state
        #[arg(long, conflicts_with = "clear")]
        set: bool,
        /// Take your own indicator down now (instead of waiting for the TTL)
        #[arg(long)]
        clear: bool,
        /// Text to show, e.g. "Searching the web…". Implies --set
        #[arg(long, conflicts_with = "clear")]
        text: Option<String>,
        /// Japanese text. Falls back to --text when omitted. Implies --set
        #[arg(long = "text-ja", conflicts_with = "clear")]
        text_ja: Option<String>,
        /// Seconds to keep the indicator up (1-300, default 10). Implies --set
        #[arg(long, conflicts_with = "clear", value_parser = activity_ttl_value_parser())]
        ttl: Option<u32>,
    },
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    config::warn_about_renamed_env();
    // The config subcommand must work before credentials resolve, since it is
    // what you reach for when they do not.
    if let Cmd::Config(config_cmd) = &cli.command {
        return match config_cmd {
            ConfigCmd::Path => config::print_config_path(),
            ConfigCmd::Init => config::init_config(),
            ConfigCmd::Show => config::show_config(cli.json),
        };
    }
    // me / orgs / notifications need no org (notifications are user-scoped)
    let need_org = !matches!(
        cli.command,
        Cmd::Me | Cmd::Orgs | Cmd::Notifications(_) | Cmd::Listen { .. }
    );
    let config = config::resolve(cli.org.clone(), need_org)?;
    let api = api::Api::new(&config)?;
    let json = cli.json;
    match cli.command {
        // Config was already handled before credential resolution
        Cmd::Config(_) => unreachable!("handled before config resolution"),
        Cmd::Me => commands::me(&api, json),
        Cmd::Orgs => commands::orgs(&api, json),
        Cmd::Projects => commands::projects(&api, json),
        Cmd::Users => commands::users(&api, json),
        Cmd::User { user } => commands::user(&api, &user, json),
        Cmd::Workflows { project } => commands::workflows(&api, &project, json),
        Cmd::Categories { project } => commands::categories(&api, &project, json),
        Cmd::Priorities { project } => commands::priorities(&api, &project, json),
        Cmd::Category(cmd) => match cmd {
            CategoryCmd::Create {
                project,
                name,
                color,
                ordering,
                inactive,
            } => commands::category_create(
                &api,
                &commands::CategoryCreateArgs {
                    project,
                    name,
                    color,
                    ordering,
                    inactive,
                },
                json,
            ),
            CategoryCmd::Update {
                category,
                project,
                name,
                color,
                ordering,
                active,
            } => commands::category_update(
                &api,
                &commands::CategoryUpdateArgs {
                    project,
                    category,
                    name,
                    color,
                    ordering,
                    active,
                },
                json,
            ),
        },
        Cmd::Tasks {
            project,
            status,
            exclude_status,
            exclude_phase,
            assignee,
            mentioned,
            mentioned_or_assignee,
            untracked,
            tracked,
            bot_ready,
            exclude_blocked,
            due,
            category,
            label,
            include_archived_projects,
            limit,
            count,
        } => commands::tasks(
            &api,
            &commands::ProjectScope {
                projects: project,
                include_archived: include_archived_projects,
            },
            &commands::TasksFilter {
                status,
                exclude_status,
                exclude_phase,
                assignee,
                mentioned,
                mentioned_or_assignee,
                untracked,
                tracked,
                bot_ready,
                exclude_blocked,
                due,
                category,
                label,
                limit,
            },
            // json and count are both output modes; a struct keeps them from
            // being swapped at the call site
            commands::TasksOutput { json, count },
        ),
        Cmd::Search {
            query,
            limit,
            category,
        } => commands::search(&api, &query, limit, &category, json),
        Cmd::Task(task_cmd) => match *task_cmd {
            TaskCmd::Show { task, project } => {
                commands::show(&api, &task, project.as_deref(), json)
            }
            TaskCmd::Create {
                project,
                title,
                content,
                description,
                status,
                assignee,
                owner,
                priority,
                start_available_date,
                due_date,
                labels,
                category,
                parent,
                template,
            } => commands::create(
                &api,
                &commands::CreateArgs {
                    project,
                    title,
                    content,
                    description,
                    status,
                    assignee,
                    owner,
                    priority,
                    start_available_date,
                    due_date,
                    labels,
                    category,
                    parent,
                    template,
                },
                json,
            ),
            TaskCmd::Update {
                task,
                project,
                status,
                assignee,
                owner,
                progress,
                title,
                description,
                priority,
                start_available_date,
                due_date,
                started_at,
                completed_at,
                labels,
                bot_ready,
                category,
                parent,
            } => commands::update(
                &api,
                &task,
                project.as_deref(),
                &commands::UpdateArgs {
                    status,
                    assignee,
                    owner,
                    progress,
                    title,
                    description,
                    priority,
                    start_available_date,
                    due_date,
                    started_at,
                    completed_at,
                    labels,
                    bot_ready,
                    category,
                    parent,
                },
                json,
            ),
            TaskCmd::Claim {
                task,
                project,
                status,
                if_unassigned,
            } => commands::claim(
                &api,
                &task,
                project.as_deref(),
                status.as_deref(),
                if_unassigned,
                json,
            ),
            TaskCmd::Complete {
                task,
                project,
                comment,
            } => commands::complete(&api, &task, project.as_deref(), comment.as_deref(), json),
            TaskCmd::Comment {
                task,
                message,
                project,
                files,
            } => commands::comment(&api, &task, project.as_deref(), &message, &files, json),
            TaskCmd::LogTime {
                task,
                minutes,
                date,
                note,
                project,
            } => commands::log_time(
                &api,
                &task,
                project.as_deref(),
                minutes,
                date.as_deref(),
                note.as_deref(),
                json,
            ),
            TaskCmd::Events { task, project } => {
                commands::events(&api, &task, project.as_deref(), json)
            }
            TaskCmd::Attachments {
                task,
                project,
                download,
                ids,
                out_dir,
            } => commands::attachments(
                &api,
                &task,
                project.as_deref(),
                download || out_dir.is_some(),
                &ids,
                out_dir.as_deref(),
                json,
            ),
            TaskCmd::Reaction(cmd) => match cmd {
                ReactionCmd::Add {
                    task,
                    event,
                    emoji,
                    project,
                } => commands::add_reaction(&api, &task, project.as_deref(), &event, &emoji, json),
                ReactionCmd::Remove {
                    task,
                    event,
                    emoji,
                    project,
                } => {
                    commands::remove_reaction(&api, &task, project.as_deref(), &event, &emoji, json)
                }
                ReactionCmd::Emojis => commands::reaction_emojis(&api, json),
            },
            TaskCmd::Track { task, project } => {
                commands::track(&api, &task, project.as_deref(), json)
            }
            TaskCmd::Block { task, by, project } => {
                commands::block(&api, &task, project.as_deref(), &by, json)
            }
            TaskCmd::Unblock { task, by, project } => {
                commands::unblock(&api, &task, project.as_deref(), &by, json)
            }
            TaskCmd::Cancel {
                task,
                project,
                reason,
            } => commands::cancel(&api, &task, project.as_deref(), &reason, json),
            TaskCmd::Resume { task, project } => {
                commands::resume(&api, &task, project.as_deref(), json)
            }
            TaskCmd::Activity {
                task,
                project,
                set,
                clear,
                text,
                text_ja,
                ttl,
            } => commands::activity(
                &api,
                commands::ActivityArgs {
                    task: &task,
                    project: project.as_deref(),
                    set,
                    clear,
                    text: text.as_deref(),
                    text_ja: text_ja.as_deref(),
                    ttl,
                },
                json,
            ),
        },
        Cmd::Listen {
            types,
            since,
            state,
            no_state,
            max_events,
        } => listen::listen(
            &api,
            &config,
            &listen::ListenArgs {
                types,
                since,
                state,
                no_state,
                max_events,
            },
        ),
        Cmd::Notifications(notifications_cmd) => match notifications_cmd {
            NotificationsCmd::List {
                limit,
                unread_only,
                types,
                before,
            } => commands::notifications_list(
                &api,
                limit,
                unread_only,
                &types,
                before.as_deref(),
                json,
            ),
            NotificationsCmd::Read { ids, all } => {
                commands::notifications_read(&api, &ids, all, json)
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn activity_of(args: &[&str]) -> TaskCmd {
        match Cli::try_parse_from(args).expect("should parse").command {
            Cmd::Task(task_cmd) => *task_cmd,
            _ => panic!("expected a task command"),
        }
    }

    #[test]
    fn task_priority_accepts_labels_and_numbers() {
        let priority_of = |value: &str| match activity_of(&[
            "taskshoot",
            "task",
            "update",
            "DEV-1",
            "--priority",
            value,
        ]) {
            TaskCmd::Update { priority, .. } => priority,
            _ => panic!("expected task update"),
        };
        assert_eq!(priority_of("high").as_deref(), Some("high"));
        assert_eq!(priority_of("10").as_deref(), Some("10"));
        let created = activity_of(&[
            "taskshoot",
            "task",
            "create",
            "--project",
            "DEV",
            "--title",
            "t",
            "--priority",
            "Low",
        ]);
        assert!(matches!(created, TaskCmd::Create { priority: Some(p), .. } if p == "Low"));
    }

    #[test]
    fn task_create_parses_template_and_rejects_it_with_content() {
        let cli = Cli::try_parse_from([
            "taskshoot",
            "task",
            "create",
            "--project",
            "DEV",
            "--title",
            "T",
            "--template",
            "Bug report",
        ])
        .unwrap();
        let Cmd::Task(task) = cli.command else {
            panic!("not a task command")
        };
        assert!(matches!(*task, TaskCmd::Create { template: Some(t), .. } if t == "Bug report"));
        assert!(Cli::try_parse_from([
            "taskshoot",
            "task",
            "create",
            "--project",
            "DEV",
            "--content",
            "hi",
            "--template",
            "x",
        ])
        .is_err());
    }

    #[test]
    fn priorities_requires_a_project() {
        assert!(Cli::try_parse_from(["taskshoot", "priorities"]).is_err());
        assert!(matches!(
            Cli::try_parse_from(["taskshoot", "priorities", "--project", "DEV"])
                .unwrap()
                .command,
            Cmd::Priorities { .. }
        ));
    }

    #[test]
    fn task_activity_parses_set_options() {
        let cmd = activity_of(&[
            "taskshoot",
            "task",
            "activity",
            "DEV-1",
            "--text",
            "Searching the web…",
            "--text-ja",
            "Webで検索しています…",
            "--ttl",
            "30",
        ]);
        match cmd {
            TaskCmd::Activity {
                task,
                set,
                clear,
                text,
                text_ja,
                ttl,
                ..
            } => {
                assert_eq!(task, "DEV-1");
                // --text alone implies --set, so the flag itself stays false here.
                assert!(!set);
                assert!(!clear);
                assert_eq!(text.as_deref(), Some("Searching the web…"));
                assert_eq!(text_ja.as_deref(), Some("Webで検索しています…"));
                assert_eq!(ttl, Some(30));
            }
            _ => panic!("expected task activity"),
        }
    }

    #[test]
    fn task_activity_defaults_to_reading() {
        match activity_of(&["taskshoot", "task", "activity", "DEV-1"]) {
            TaskCmd::Activity {
                set,
                clear,
                text,
                ttl,
                ..
            } => {
                assert!(!set);
                assert!(!clear);
                assert!(text.is_none());
                assert!(ttl.is_none());
            }
            _ => panic!("expected task activity"),
        }
    }

    #[test]
    fn task_activity_rejects_out_of_range_ttl() {
        // The server clamps instead of rejecting, so the CLI has to hold the
        // documented range itself.
        for value in ["0", "301"] {
            assert!(
                Cli::try_parse_from(["taskshoot", "task", "activity", "DEV-1", "--ttl", value])
                    .is_err(),
                "expected --ttl {value} to be rejected"
            );
        }
        for value in ["1", "300"] {
            assert!(
                Cli::try_parse_from(["taskshoot", "task", "activity", "DEV-1", "--ttl", value])
                    .is_ok(),
                "expected --ttl {value} to be accepted"
            );
        }
    }

    #[test]
    fn task_activity_rejects_clear_with_set_options() {
        // Clearing and setting in one call has no sensible meaning; clap must
        // reject it rather than letting one silently win.
        for extra in [
            vec!["--set"],
            vec!["--text", "x"],
            vec!["--text-ja", "x"],
            vec!["--ttl", "5"],
        ] {
            let mut args = vec!["taskshoot", "task", "activity", "DEV-1", "--clear"];
            args.extend(extra);
            assert!(
                Cli::try_parse_from(&args).is_err(),
                "expected --clear to conflict with {args:?}"
            );
        }
    }

    #[test]
    fn task_create_and_update_take_start_available_date() {
        match activity_of(&[
            "taskshoot",
            "task",
            "create",
            "--project",
            "DEV",
            "--title",
            "Bump fast-uri",
            "--start-available-date",
            "2026-09-06",
        ]) {
            TaskCmd::Create {
                start_available_date,
                ..
            } => assert_eq!(start_available_date.as_deref(), Some("2026-09-06")),
            _ => panic!("expected task create"),
        }
        match activity_of(&[
            "taskshoot",
            "task",
            "update",
            "DEV-1",
            "--start-available-date",
            "2026-09-06",
        ]) {
            TaskCmd::Update {
                start_available_date,
                ..
            } => assert_eq!(start_available_date.as_deref(), Some("2026-09-06")),
            _ => panic!("expected task update"),
        }
        // An empty string clears the field server-side, so it has to survive parsing.
        match activity_of(&[
            "taskshoot",
            "task",
            "update",
            "DEV-1",
            "--start-available-date",
            "",
        ]) {
            TaskCmd::Update {
                start_available_date,
                ..
            } => assert_eq!(start_available_date.as_deref(), Some("")),
            _ => panic!("expected task update"),
        }
    }

    #[test]
    fn task_create_content_conflicts_with_start_available_date() {
        // --content creates an untracked casual task, which has no fields to set.
        assert!(Cli::try_parse_from([
            "taskshoot",
            "task",
            "create",
            "--project",
            "DEV",
            "--content",
            "a note",
            "--start-available-date",
            "2026-09-06",
        ])
        .is_err());
    }

    fn ordering_of(args: &[&str]) -> Option<u32> {
        // Extracting the value is the point: a value_parser whose output type does not
        // match the field type only panics here, not at definition time.
        match Cli::try_parse_from(args).expect("should parse").command {
            Cmd::Category(CategoryCmd::Create { ordering, .. })
            | Cmd::Category(CategoryCmd::Update { ordering, .. }) => ordering,
            _ => panic!("expected a category command"),
        }
    }

    #[test]
    fn category_ordering_parses_in_range_values() {
        assert_eq!(
            ordering_of(&[
                "taskshoot",
                "category",
                "create",
                "--project",
                "DEV",
                "--name",
                "Bug",
                "--ordering",
                "5",
            ]),
            Some(5)
        );
        assert_eq!(
            ordering_of(&[
                "taskshoot",
                "category",
                "update",
                "Bug",
                "--project",
                "DEV",
                "--ordering",
                "2147483647",
            ]),
            Some(2_147_483_647)
        );
    }

    #[test]
    fn category_ordering_rejects_out_of_range_values() {
        for value in ["-1", "2147483648"] {
            assert!(
                Cli::try_parse_from([
                    "taskshoot",
                    "category",
                    "create",
                    "--project",
                    "DEV",
                    "--name",
                    "Bug",
                    &format!("--ordering={value}"),
                ])
                .is_err(),
                "--ordering={value} should be rejected"
            );
        }
    }

    fn tasks_categories_of(args: &[&str]) -> Vec<String> {
        match Cli::try_parse_from(args).expect("should parse").command {
            Cmd::Tasks { category, .. } => category,
            _ => panic!("expected the tasks command"),
        }
    }

    #[test]
    fn tasks_category_accepts_comma_separated_and_repeated_values() {
        assert!(tasks_categories_of(&["taskshoot", "tasks"]).is_empty());
        assert_eq!(
            tasks_categories_of(&["taskshoot", "tasks", "--category", "bug,chore"]),
            ["bug", "chore"]
        );
        assert_eq!(
            tasks_categories_of(&[
                "taskshoot",
                "tasks",
                "--category",
                "bug",
                "--category",
                "chore,docs",
            ]),
            ["bug", "chore", "docs"]
        );
    }

    #[test]
    fn tasks_category_combines_with_the_other_filters() {
        // --category is an additional axis, not an alternative to any of them
        let args = [
            "taskshoot",
            "tasks",
            "--project",
            "DEV",
            "--status",
            "draft",
            "--category",
            "bug",
            "--bot-ready",
            "true",
        ];
        match Cli::try_parse_from(args).expect("should parse").command {
            Cmd::Tasks {
                status,
                category,
                bot_ready,
                ..
            } => {
                assert_eq!(status, ["draft"]);
                assert_eq!(category, ["bug"]);
                assert_eq!(bot_ready, Some(true));
            }
            _ => panic!("expected the tasks command"),
        }
    }

    #[test]
    fn tasks_due_flag_accepts_only_the_known_values() {
        for value in ["overdue", "today", "week", "none"] {
            match Cli::try_parse_from(["taskshoot", "tasks", "--due", value])
                .expect("should parse")
                .command
            {
                Cmd::Tasks { due, .. } => assert_eq!(due.as_deref(), Some(value)),
                _ => panic!("expected the tasks command"),
            }
        }
        assert!(Cli::try_parse_from(["taskshoot", "tasks", "--due", "tomorrow"]).is_err());
        match Cli::try_parse_from(["taskshoot", "tasks"])
            .expect("should parse")
            .command
        {
            Cmd::Tasks { due, .. } => assert_eq!(due, None),
            _ => panic!("expected the tasks command"),
        }
    }

    #[test]
    fn tasks_exclude_blocked_flag_parses() {
        let args = [
            "taskshoot",
            "tasks",
            "--bot-ready",
            "true",
            "--exclude-blocked",
        ];
        match Cli::try_parse_from(args).expect("should parse").command {
            Cmd::Tasks {
                exclude_blocked, ..
            } => assert!(exclude_blocked),
            _ => panic!("expected the tasks command"),
        }
    }

    #[test]
    fn task_create_parent_parses_and_conflicts_with_content() {
        let cli = Cli::try_parse_from([
            "taskshoot",
            "task",
            "create",
            "--project",
            "DEV",
            "--title",
            "child",
            "--parent",
            "DEV-12",
        ])
        .expect("should parse");
        match cli.command {
            Cmd::Task(cmd) => match *cmd {
                TaskCmd::Create { parent, .. } => assert_eq!(parent.as_deref(), Some("DEV-12")),
                _ => panic!("expected task create"),
            },
            _ => panic!("expected the task command"),
        }
        // An untracked casual task cannot have a parent
        assert!(Cli::try_parse_from([
            "taskshoot",
            "task",
            "create",
            "--project",
            "DEV",
            "--content",
            "hello",
            "--parent",
            "DEV-12",
        ])
        .is_err());
    }

    #[test]
    fn task_update_parent_accepts_a_reference_and_an_empty_string() {
        let parent_of =
            |args: &[&str]| match Cli::try_parse_from(args).expect("should parse").command {
                Cmd::Task(cmd) => match *cmd {
                    TaskCmd::Update { parent, .. } => parent,
                    _ => panic!("expected task update"),
                },
                _ => panic!("expected the task command"),
            };
        assert_eq!(
            parent_of(&["taskshoot", "task", "update", "DEV-3", "--parent", "DEV-12"]).as_deref(),
            Some("DEV-12")
        );
        // Empty string = remove the parent (distinct from "not given")
        assert_eq!(
            parent_of(&["taskshoot", "task", "update", "DEV-3", "--parent", ""]).as_deref(),
            Some("")
        );
        assert_eq!(
            parent_of(&["taskshoot", "task", "update", "DEV-3", "--title", "x"]),
            None
        );
    }

    #[test]
    fn task_block_requires_by() {
        assert!(Cli::try_parse_from(["taskshoot", "task", "block", "DEV-2"]).is_err());
        let cli = Cli::try_parse_from(["taskshoot", "task", "block", "DEV-2", "--by", "OPS-1"])
            .expect("should parse");
        match cli.command {
            Cmd::Task(cmd) => match *cmd {
                TaskCmd::Block { task, by, .. } => {
                    assert_eq!(task, "DEV-2");
                    assert_eq!(by, "OPS-1");
                }
                _ => panic!("expected task block"),
            },
            _ => panic!("expected the task command"),
        }
    }

    #[test]
    fn search_category_accepts_comma_separated_and_repeated_values() {
        let args = [
            "taskshoot",
            "search",
            "deploy",
            "--category",
            "bug,chore",
            "--category",
            "docs",
        ];
        match Cli::try_parse_from(args).expect("should parse").command {
            Cmd::Search {
                query, category, ..
            } => {
                assert_eq!(query, "deploy");
                assert_eq!(category, ["bug", "chore", "docs"]);
            }
            _ => panic!("expected the search command"),
        }
    }

    fn tasks_projects_of(args: &[&str]) -> Vec<String> {
        match Cli::try_parse_from(args).expect("should parse").command {
            Cmd::Tasks { project, .. } => project,
            _ => panic!("expected the tasks command"),
        }
    }

    #[test]
    fn tasks_project_accepts_comma_separated_and_repeated_keys() {
        assert_eq!(
            tasks_projects_of(&["taskshoot", "tasks", "--project", "DEV"]),
            ["DEV"]
        );
        assert_eq!(
            tasks_projects_of(&["taskshoot", "tasks", "--project", "DEV,SALES"]),
            ["DEV", "SALES"]
        );
        assert_eq!(
            tasks_projects_of(&[
                "taskshoot",
                "tasks",
                "--project",
                "DEV",
                "--project",
                "SALES,QA",
            ]),
            ["DEV", "SALES", "QA"]
        );
    }

    #[test]
    fn tasks_without_a_project_parses_to_an_empty_list() {
        // no key means "every project"; commands::tasks fills the list in
        assert!(tasks_projects_of(&["taskshoot", "tasks"]).is_empty());
        // and the other filters still apply, as this is the bot loop's form
        assert!(tasks_projects_of(&[
            "taskshoot",
            "tasks",
            "--bot-ready",
            "true",
            "--status",
            "起案"
        ])
        .is_empty());
    }

    #[test]
    fn tasks_mentioned_or_assignee_replaces_the_two_filters_it_unions() {
        // it means "--assignee OR --mentioned", so combining it with either of
        // them would be an AND of a filter with its own union
        for other in ["--assignee", "--mentioned"] {
            assert!(
                Cli::try_parse_from([
                    "taskshoot",
                    "tasks",
                    "--project",
                    "DEV",
                    "--mentioned-or-assignee",
                    "me",
                    other,
                    "me",
                ])
                .is_err(),
                "{other} should conflict with --mentioned-or-assignee"
            );
        }
        assert!(Cli::try_parse_from([
            "taskshoot",
            "tasks",
            "--project",
            "DEV",
            "--mentioned-or-assignee",
            "me",
        ])
        .is_ok());
    }

    fn reaction_emoji_of(args: &[&str]) -> String {
        match Cli::try_parse_from(args).expect("should parse").command {
            Cmd::Task(boxed) => match *boxed {
                TaskCmd::Reaction(ReactionCmd::Add { emoji, .. })
                | TaskCmd::Reaction(ReactionCmd::Remove { emoji, .. }) => emoji,
                _ => panic!("expected a reaction command"),
            },
            _ => panic!("expected a task command"),
        }
    }

    #[test]
    fn reaction_accepts_hyphen_prefixed_shortcodes() {
        // `-1` is a real shortcode the server hands out. Without
        // allow_hyphen_values clap reads it as an option and rejects the call
        // before it ever reaches the API.
        assert_eq!(
            reaction_emoji_of(&["taskshoot", "task", "reaction", "add", "DEV-1", "ev", "-1"]),
            "-1"
        );
        assert_eq!(
            reaction_emoji_of(&[
                "taskshoot",
                "task",
                "reaction",
                "remove",
                "DEV-1",
                "ev",
                "-1",
            ]),
            "-1"
        );
        assert_eq!(
            reaction_emoji_of(&[
                "taskshoot",
                "task",
                "reaction",
                "add",
                "DEV-1",
                "ev",
                "eyes"
            ]),
            "eyes"
        );
    }

    #[test]
    fn attachments_takes_repeated_ids_and_out_dir() {
        match Cli::try_parse_from([
            "taskshoot",
            "task",
            "attachments",
            "DEV-1",
            "--id",
            "a",
            "--id",
            "b",
            "--out-dir",
            "/tmp/x",
        ])
        .expect("should parse")
        .command
        {
            Cmd::Task(boxed) => match *boxed {
                TaskCmd::Attachments {
                    ids,
                    out_dir,
                    download,
                    ..
                } => {
                    assert_eq!(ids, vec!["a", "b"]);
                    assert_eq!(out_dir, Some(PathBuf::from("/tmp/x")));
                    assert!(!download);
                }
                _ => panic!("expected the attachments command"),
            },
            _ => panic!("expected a task command"),
        }
    }

    #[test]
    fn reaction_still_takes_project_option() {
        // allow_hyphen_values is scoped to the positional, so --project keeps working.
        match Cli::try_parse_from([
            "taskshoot",
            "task",
            "reaction",
            "add",
            "DEV-1",
            "ev",
            "-1",
            "--project",
            "DEV",
        ])
        .expect("should parse")
        .command
        {
            Cmd::Task(boxed) => match *boxed {
                TaskCmd::Reaction(ReactionCmd::Add { project, emoji, .. }) => {
                    assert_eq!(project.as_deref(), Some("DEV"));
                    assert_eq!(emoji, "-1");
                }
                _ => panic!("expected a reaction add command"),
            },
            _ => panic!("expected a task command"),
        }
    }

    fn tasks_include_archived_of(args: &[&str]) -> bool {
        match Cli::try_parse_from(args).expect("should parse").command {
            Cmd::Tasks {
                include_archived_projects,
                ..
            } => include_archived_projects,
            _ => panic!("expected the tasks command"),
        }
    }

    #[test]
    fn tasks_include_archived_projects_only_applies_to_a_sweep() {
        assert!(!tasks_include_archived_of(&["taskshoot", "tasks"]));
        assert!(tasks_include_archived_of(&[
            "taskshoot",
            "tasks",
            "--include-archived-projects",
        ]));
        // an explicit --project always lists that project, archived or not, so
        // the flag would have nothing to widen -- reject it instead of ignoring it
        assert!(Cli::try_parse_from([
            "taskshoot",
            "tasks",
            "--project",
            "OLD",
            "--include-archived-projects",
        ])
        .is_err());
    }

    fn tasks_count_flag_of(args: &[&str]) -> bool {
        match Cli::try_parse_from(args).expect("should parse").command {
            Cmd::Tasks { count, .. } => count,
            _ => panic!("expected the tasks command"),
        }
    }

    #[test]
    fn tasks_count_defaults_to_off_and_combines_with_the_filters() {
        assert!(!tasks_count_flag_of(&["taskshoot", "tasks"]));
        // the form an agent uses to decide whether there is any work at all
        assert!(tasks_count_flag_of(&[
            "taskshoot",
            "tasks",
            "--bot-ready",
            "true",
            "--status",
            "起案",
            "--mentioned-or-assignee",
            "me",
            "--count",
        ]));
        // --count reports on the same list, so it is not exclusive with --json
        // (that pair is what makes the output machine readable)
        assert!(tasks_count_flag_of(&[
            "taskshoot",
            "tasks",
            "--count",
            "--json"
        ]));
    }

    #[test]
    fn listen_rejects_a_limit_that_can_never_be_reached() {
        // 0 would not mean "stop immediately": the limit is only checked after a
        // message arrives, so it would stop on whatever came first
        assert!(Cli::try_parse_from(["taskshoot", "listen", "--max-events", "0"]).is_err());
        assert!(Cli::try_parse_from(["taskshoot", "listen", "--max-events", "1"]).is_ok());
    }

    #[test]
    fn listen_state_and_no_state_are_mutually_exclusive() {
        // --state names a file to keep; --no-state says to keep none
        assert!(Cli::try_parse_from([
            "taskshoot",
            "listen",
            "--state",
            "cursor.json",
            "--no-state",
        ])
        .is_err());
    }

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
