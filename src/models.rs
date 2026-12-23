use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
pub struct Me {
    pub id: String,
    pub email: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Org {
    pub code_name: String,
    pub display_name: String,
    #[serde(default)]
    pub role: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Project {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default = "default_true")]
    pub active: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct TaskAuthor {
    pub display_name: String,
    #[serde(default)]
    pub is_bot: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WorkflowRef {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Task {
    pub id: String,
    pub project_key: String,
    pub number: Option<u64>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub workflow: WorkflowRef,
    pub phase: String,
    pub status: i64,
    pub status_label: String,
    #[serde(default)]
    pub priority_label: String,
    #[serde(default)]
    pub progress: i64,
    #[serde(default)]
    pub category: Option<TaskCategory>,
    pub assignee: Option<TaskAuthor>,
    pub owner: Option<TaskAuthor>,
    pub reporter: Option<TaskAuthor>,
    #[serde(default)]
    pub labels: Vec<String>,
    /// Earliest date work may start (YYYY-MM-DD).
    #[serde(default)]
    pub start_available_date: Option<String>,
    #[serde(default)]
    pub due_date: Option<String>,
    pub tracked: bool,
    /// Whether a bot (AI agent) is allowed to start working on this task.
    #[serde(default)]
    pub bot_ready: bool,
    #[serde(default)]
    pub latest_event_at: Option<String>,
    #[serde(default)]
    pub event_count: i64,
    /// Total time logged (minutes). Absent on servers older than the time-tracking API.
    #[serde(default)]
    pub time_logged_minutes: u64,
    /// Tasks that must close before this one can start. Absent on servers
    /// older than the blocked-by API.
    #[serde(default)]
    pub blocked_by: Vec<DependencyRef>,
    /// Whether any blocker is still open (derived server-side; independent of bot_ready).
    #[serde(default)]
    pub is_blocked: bool,
    /// Parent task, if this task is a child. Absent on servers older than
    /// the parent / child API.
    #[serde(default)]
    pub parent: Option<TaskRelative>,
    pub created_at: String,
}

/// A parent or child task as embedded in a task payload (`parent` in the
/// list and detail, `children` in the detail only).
#[derive(Debug, Clone, Deserialize)]
pub struct TaskRelative {
    pub id: String,
    pub project_key: String,
    pub number: Option<u64>,
    pub title: String,
    #[serde(default)]
    pub status_label: String,
}

impl TaskRelative {
    pub fn display_ref(&self) -> String {
        match self.number {
            Some(number) => format!("{}-{}", self.project_key, number),
            None => self.id.clone(),
        }
    }
}

/// The other side of a blocked-by relation.
#[derive(Debug, Clone, Deserialize)]
pub struct DependencyRef {
    pub project_key: String,
    pub number: Option<u64>,
    pub title: String,
    #[serde(default)]
    pub closed: bool,
}

impl DependencyRef {
    pub fn display_ref(&self) -> String {
        match self.number {
            Some(number) => format!("{}-{}", self.project_key, number),
            None => self.project_key.clone(),
        }
    }
}

impl Task {
    /// Display ID: `KEY-<number>` when tracked, otherwise the UUID.
    pub fn display_ref(&self) -> String {
        match self.number {
            Some(number) => format!("{}-{}", self.project_key, number),
            None => self.id.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchResult {
    pub id: String,
    pub project_key: String,
    pub number: Option<u64>,
    pub title: String,
    #[serde(default)]
    pub status_label: String,
    /// Category of the task, if it has one. Search spans every project, so the
    /// name alone does not say which project's category this is: read it with
    /// the project key in the same row.
    #[serde(default)]
    pub category: Option<TaskCategory>,
}

impl SearchResult {
    /// Display ID: `KEY-<number>` when tracked, otherwise the UUID.
    pub fn display_ref(&self) -> String {
        match self.number {
            Some(number) => format!("{}-{}", self.project_key, number),
            None => self.id.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Stage {
    pub value: i64,
    pub label: String,
    #[serde(default)]
    pub is_initial: bool,
    #[serde(default)]
    pub is_terminal: bool,
    #[serde(default = "default_true")]
    pub active: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Workflow {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default = "default_true")]
    pub active: bool,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub stages: Vec<Stage>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TaskCategory {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub ordering: i64,
    #[serde(default = "default_true")]
    pub active: bool,
}

/// A task template of a project (`task-templates/`). `task create --template`
/// copies its values into the new task; the task does not keep a reference.
#[derive(Debug, Clone, Deserialize)]
pub struct TaskTemplate {
    pub name: String,
    #[serde(default)]
    pub title_prefix: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
}

/// One priority option of a project. Smaller values are higher priorities
/// (the server default is 10 = High / 20 = Medium / 30 = Low). The server also
/// sends an `id`, which is null for the defaults of a project that has no
/// options of its own; the CLI does not need it.
#[derive(Debug, Clone, Deserialize)]
pub struct PriorityOption {
    pub value: i64,
    pub label: String,
    #[serde(default = "default_true")]
    pub active: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TaskEvent {
    /// Message id. Needed to target a message with `reaction add/remove`.
    /// `#[serde(default)]` so an older server that omits it still parses.
    #[serde(default)]
    pub id: String,
    pub event_type: String,
    pub author: Option<TaskAuthor>,
    #[serde(default)]
    pub content: String,
    /// For events like field_change, content is empty and the change is in metadata.changes
    #[serde(default)]
    pub metadata: serde_json::Value,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// Emoji reactions on this message, folded per emoji.
    /// `#[serde(default)]` so an older server that omits it still parses.
    ///
    /// The server also returns `reactions_revision` for ordering concurrent
    /// snapshots; it is deliberately not deserialized here because the CLI
    /// prints one response and exits, so it has nothing to order against.
    #[serde(default)]
    pub reactions: Vec<TaskEventReaction>,
    pub created_at: String,
}

/// One emoji's worth of reactions on a message (folded across users).
#[derive(Debug, Clone, Deserialize)]
pub struct TaskEventReaction {
    /// Shortcode (`eyes`, `+1`). This is what `reaction add/remove` takes.
    pub emoji: String,
    /// Display character. Empty for a shortcode the server no longer knows.
    #[serde(default)]
    pub character: String,
    pub count: i64,
    /// Whether the calling user reacted with this emoji.
    #[serde(default)]
    pub reacted: bool,
}

/// An emoji available for reactions (`taskshoot task reaction emojis`).
#[derive(Debug, Clone, Deserialize)]
pub struct ReactionEmoji {
    pub emoji: String,
    #[serde(default)]
    pub character: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Attachment {
    /// `#[serde(default)]` so an older server that omits it still parses;
    /// such an attachment is listed but cannot be downloaded.
    #[serde(default)]
    pub id: String,
    pub filename: String,
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub file_size: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssignableUser {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub handle_name: Option<String>,
}

/// Entry of `/mention-candidates/` (organization members + mention groups).
#[derive(Debug, Clone, Deserialize)]
pub struct MentionCandidate {
    /// "user" or "group"
    #[serde(rename = "type")]
    pub candidate_type: String,
    pub id: String,
    /// Empty when the member has no handle name and none can be derived from
    /// the email (bots, typically).
    #[serde(default)]
    pub handle_name: String,
    pub display_name: String,
}

/// A user of the organization, as shown by `users` / `user`.
#[derive(Debug, Clone, Serialize)]
pub struct OrgUser {
    pub id: String,
    pub handle_name: Option<String>,
    pub display_name: String,
}

impl OrgUser {
    pub fn from_candidate(candidate: &MentionCandidate) -> Self {
        let handle_name = candidate.handle_name.trim();
        Self {
            id: candidate.id.clone(),
            handle_name: (!handle_name.is_empty()).then(|| handle_name.to_string()),
            display_name: candidate.display_name.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct NotificationTask {
    pub project_key: String,
    #[serde(default)]
    pub number: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Notification {
    pub id: String,
    pub notification_type: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub read: bool,
    pub created_at: String,
    #[serde(default)]
    pub task: Option<NotificationTask>,
}

impl Notification {
    /// Display ref of the related task (`KEY-N`; "-" when untracked or absent).
    pub fn task_ref(&self) -> String {
        match &self.task {
            Some(task) => match task.number {
                Some(number) => format!("{}-{}", task.project_key, number),
                None => task.project_key.clone(),
            },
            None => "-".to_string(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct NotificationList {
    pub items: Vec<Notification>,
    pub unread_count: i64,
}
