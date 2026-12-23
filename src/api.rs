use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::blocking::{multipart, Client, RequestBuilder};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::config::Config;

const PATH_ENCODE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

fn enc(segment: &str) -> String {
    utf8_percent_encode(segment, PATH_ENCODE).to_string()
}

/// Server-side filters for the tasks list (None values are omitted from the query).
pub struct TasksQuery {
    pub tracked: Option<bool>,
    pub limit: u32,
    /// Multiple values are OR'd. Empty means no status filter.
    pub status: Vec<i64>,
    /// Statuses to exclude. Empty means no exclusion.
    pub exclude_status: Vec<i64>,
    /// Phases to exclude (english value). Empty means no exclusion.
    pub exclude_phase: Vec<String>,
    pub assignee_id: Option<String>,
    pub mentioned_user_id: Option<String>,
    pub bot_ready: Option<bool>,
    /// Category ids to match. Multiple values are OR'd. Empty means no
    /// category filter. Ids rather than names, because a category name is
    /// only unique within a project.
    pub category_ids: Vec<String>,
    /// Drop tasks that have an open blocker (blocked by).
    pub exclude_blocked: bool,
    /// Labels to match (exact). Multiple values are OR'd. Empty means no
    /// label filter.
    pub labels: Vec<String>,
    /// Due-date filter (`overdue` / `today` / `week` / `none`), sent as
    /// `filter_due`. `None` means no due filter.
    pub due: Option<String>,
}

pub struct Api {
    http: Client,
    origin: String,
    org: Option<String>,
    key: String,
}

impl Api {
    pub fn new(config: &Config) -> Result<Self> {
        let http = Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .context("failed to build HTTP client")?;
        Ok(Self {
            http,
            origin: config.api_origin.clone(),
            org: config.organization.clone(),
            key: config.api_key.clone(),
        })
    }

    pub fn organization(&self) -> Option<&str> {
        self.org.as_deref()
    }

    /// Required for org-scoped endpoints. me / orgs work without an org.
    fn org(&self) -> Result<&str> {
        self.org
            .as_deref()
            .context("TASKSHOOT_CLI_ORGANIZATION is not set (or pass --org)")
    }

    fn request(&self, method: reqwest::Method, path: &str) -> RequestBuilder {
        self.http
            .request(method, format!("{}{}", self.origin, path))
            .bearer_auth(&self.key)
    }

    fn send(&self, builder: RequestBuilder) -> Result<Value> {
        let response = builder.send().context("request failed")?;
        let status = response.status();
        let text = response.text().unwrap_or_default();
        if !status.is_success() {
            bail!("API error {}: {}", status.as_u16(), extract_detail(&text));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text)
            .with_context(|| format!("invalid JSON response: {}", truncate(&text, 200)))
    }

    fn get(&self, path: &str) -> Result<Value> {
        self.send(self.request(reqwest::Method::GET, path))
    }

    fn post(&self, path: &str, body: &Value) -> Result<Value> {
        self.send(self.request(reqwest::Method::POST, path).json(body))
    }

    fn patch(&self, path: &str, body: &Value) -> Result<Value> {
        self.send(self.request(reqwest::Method::PATCH, path).json(body))
    }

    fn put(&self, path: &str, body: &Value) -> Result<Value> {
        self.send(self.request(reqwest::Method::PUT, path).json(body))
    }

    fn delete(&self, path: &str) -> Result<Value> {
        self.send(self.request(reqwest::Method::DELETE, path))
    }

    fn org_path(&self, rest: &str) -> Result<String> {
        Ok(format!("/api/org/{}/{}", enc(self.org()?), rest))
    }

    fn project_path(&self, project_key: &str, rest: &str) -> Result<String> {
        self.org_path(&format!("projects/{}/{}", enc(project_key), rest))
    }

    fn task_path(&self, project_key: &str, task_ref: &str, rest: &str) -> Result<String> {
        self.project_path(project_key, &format!("tasks/{}{}", enc(task_ref), rest))
    }

    // --- endpoints -----------------------------------------------------

    pub fn me(&self) -> Result<Value> {
        self.get("/api/user/me")
    }

    pub fn orgs(&self) -> Result<Value> {
        self.get("/api/org/")
    }

    pub fn projects(&self) -> Result<Value> {
        self.get(&self.org_path("projects/")?)
    }

    pub fn tasks(&self, project: &str, query: &TasksQuery) -> Result<Value> {
        let mut path = self.project_path(project, &format!("tasks/?limit={}", query.limit))?;
        if let Some(tracked) = query.tracked {
            path.push_str(&format!("&tracked={tracked}"));
        }
        // Multiple values are sent as repeated query parameters (?status=10&status=40)
        for status in &query.status {
            path.push_str(&format!("&status={status}"));
        }
        for status in &query.exclude_status {
            path.push_str(&format!("&exclude_status={status}"));
        }
        for phase in &query.exclude_phase {
            path.push_str(&format!("&exclude_phase={}", enc(phase)));
        }
        if let Some(assignee_id) = query.assignee_id.as_deref() {
            path.push_str(&format!("&assignee_id={}", enc(assignee_id)));
        }
        if let Some(mentioned_user_id) = query.mentioned_user_id.as_deref() {
            path.push_str(&format!("&mentioned_user_id={}", enc(mentioned_user_id)));
        }
        if let Some(bot_ready) = query.bot_ready {
            path.push_str(&format!("&bot_ready={bot_ready}"));
        }
        for category_id in &query.category_ids {
            path.push_str(&format!("&category_id={}", enc(category_id)));
        }
        for label in &query.labels {
            path.push_str(&format!("&label={}", enc(label)));
        }
        if query.exclude_blocked {
            path.push_str("&exclude_blocked=true");
        }
        if let Some(due) = query.due.as_deref() {
            path.push_str(&format!("&filter_due={}", enc(due)));
        }
        self.get(&path)
    }

    pub fn search_tasks(&self, q: &str, limit: u32, category_ids: &[String]) -> Result<Value> {
        let mut path = self.org_path(&format!("task-search/?q={}&limit={limit}", enc(q)))?;
        for category_id in category_ids {
            path.push_str(&format!("&category_id={}", enc(category_id)));
        }
        self.get(&path)
    }

    pub fn task_detail(&self, project: &str, task_ref: &str) -> Result<Value> {
        self.get(&self.task_path(project, task_ref, "/detail")?)
    }

    pub fn create_task_full(&self, project: &str, body: &Value) -> Result<Value> {
        self.post(&self.project_path(project, "tasks/full")?, body)
    }

    pub fn create_task_casual(&self, project: &str, content: &str) -> Result<Value> {
        self.post(
            &self.project_path(project, "tasks/")?,
            &json!({ "content": content }),
        )
    }

    pub fn patch_task(&self, project: &str, task_ref: &str, body: &Value) -> Result<Value> {
        self.patch(&self.task_path(project, task_ref, "")?, body)
    }

    /// Claim a task for yourself. With if_unassigned=true, a task already
    /// assigned to another user returns 409 (send bails with "API error 409: ...").
    pub fn claim_task(
        &self,
        project: &str,
        task_ref: &str,
        status: i64,
        if_unassigned: bool,
    ) -> Result<Value> {
        self.post(
            &self.task_path(project, task_ref, "/claim")?,
            &json!({ "status": status, "if_unassigned": if_unassigned }),
        )
    }

    pub fn events(&self, project: &str, task_ref: &str) -> Result<Value> {
        self.get(&self.task_path(project, task_ref, "/events/")?)
    }

    /// 「入力しています…」等の一時的な表示を出す / 延命する (冪等)。
    /// body は両方省略可: text を省くと既定の入力中表示、ttl は既定 10 秒。
    pub fn set_activity(&self, project: &str, task_ref: &str, body: &Value) -> Result<Value> {
        self.put(&self.task_path(project, task_ref, "/activity/")?, body)
    }

    /// 自分の一時的な表示を消す。TTL 切れを待たずに消したい時に使う。
    pub fn clear_activity(&self, project: &str, task_ref: &str) -> Result<Value> {
        self.delete(&self.task_path(project, task_ref, "/activity/")?)
    }

    /// そのタスクで現在有効な一時的な表示の一覧。
    pub fn activities(&self, project: &str, task_ref: &str) -> Result<Value> {
        self.get(&self.task_path(project, task_ref, "/activity/")?)
    }

    pub fn post_comment(&self, project: &str, task_ref: &str, content: &str) -> Result<Value> {
        self.post(
            &self.task_path(project, task_ref, "/events/")?,
            &json!({ "content": content }),
        )
    }

    pub fn log_time(&self, project: &str, task_ref: &str, body: &Value) -> Result<Value> {
        self.post(&self.task_path(project, task_ref, "/time-entries/")?, body)
    }

    /// Emoji shortcodes that can be used for reactions (server-defined).
    pub fn reaction_emojis(&self) -> Result<Value> {
        self.get(&self.org_path("reaction-emojis/")?)
    }

    /// Add a reaction to a message. Idempotent: adding the same emoji twice is
    /// a no-op server-side.
    pub fn add_reaction(
        &self,
        project: &str,
        task_ref: &str,
        event_id: &str,
        emoji: &str,
    ) -> Result<Value> {
        self.post(
            &self.task_path(
                project,
                task_ref,
                &format!("/events/{}/reactions/", enc(event_id)),
            )?,
            &json!({ "emoji": emoji }),
        )
    }

    /// Remove your own reaction from a message. Idempotent.
    pub fn remove_reaction(
        &self,
        project: &str,
        task_ref: &str,
        event_id: &str,
        emoji: &str,
    ) -> Result<Value> {
        self.delete(&self.task_path(
            project,
            task_ref,
            &format!("/events/{}/reactions/{}", enc(event_id), enc(emoji)),
        )?)
    }

    pub fn post_comment_with_files(
        &self,
        project: &str,
        task_ref: &str,
        content: &str,
        files: &[PathBuf],
    ) -> Result<Value> {
        let mut form = multipart::Form::new().text("content", content.to_string());
        for file in files {
            form = form
                .file("files", file)
                .with_context(|| format!("cannot read file {}", file.display()))?;
        }
        let path = self.task_path(project, task_ref, "/events/upload")?;
        self.send(self.request(reqwest::Method::POST, &path).multipart(form))
    }

    /// Stream an attachment into `dest`. The endpoint answers with a 302 to a
    /// short-lived signed URL; reqwest follows it and drops the Authorization
    /// header when the redirect leaves the API origin, so the API key is not
    /// sent to the storage host.
    ///
    /// The path is built from the id rather than taken from the `url` field of
    /// the event payload, so a payload can never point the bearer token at a
    /// host of its choosing.
    pub fn download_attachment(
        &self,
        project: &str,
        task_ref: &str,
        attachment_id: &str,
        dest: &mut dyn std::io::Write,
    ) -> Result<u64> {
        let path = self.task_path(
            project,
            task_ref,
            &format!("/attachments/{}/", enc(attachment_id)),
        )?;
        let mut response = self
            .request(reqwest::Method::GET, &path)
            .timeout(Duration::from_secs(300))
            .send()
            .context("request failed")?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().unwrap_or_default();
            bail!("API error {}: {}", status.as_u16(), extract_detail(&text));
        }
        response
            .copy_to(dest)
            .context("failed to read the attachment body")
    }

    pub fn track(&self, project: &str, task_ref: &str) -> Result<Value> {
        self.post(&self.task_path(project, task_ref, "/track")?, &json!({}))
    }

    pub fn cancel(&self, project: &str, task_ref: &str, reason: &str) -> Result<Value> {
        self.post(
            &self.task_path(project, task_ref, "/cancel")?,
            &json!({ "reason": reason }),
        )
    }

    /// Mark the task as blocked by `blocker` (`KEY-N`, any project of the
    /// organization). Idempotent. Self-reference, cycles and untracked tasks are 400.
    pub fn add_blocker(&self, project: &str, task_ref: &str, blocker: &str) -> Result<Value> {
        self.post(
            &self.task_path(project, task_ref, "/blocked-by/")?,
            &json!({ "blocker": blocker }),
        )
    }

    /// Remove a blocked-by relation. Idempotent.
    pub fn remove_blocker(&self, project: &str, task_ref: &str, blocker: &str) -> Result<Value> {
        self.delete(&self.task_path(project, task_ref, &format!("/blocked-by/{}", enc(blocker)))?)
    }

    pub fn resume(&self, project: &str, task_ref: &str) -> Result<Value> {
        self.post(&self.task_path(project, task_ref, "/resume")?, &json!({}))
    }

    pub fn project_workflows(&self, project: &str) -> Result<Value> {
        self.get(&self.project_path(project, "workflows/")?)
    }

    /// Priority options of a project (the server returns the defaults when the
    /// project has none of its own).
    pub fn priority_options(&self, project: &str) -> Result<Value> {
        self.get(&self.project_path(project, "priority-options/")?)
    }

    /// Task templates of a project (readable by every member).
    pub fn task_templates(&self, project: &str) -> Result<Value> {
        self.get(&self.project_path(project, "task-templates/")?)
    }

    pub fn task_categories(&self, project: &str) -> Result<Value> {
        self.get(&self.project_path(project, "task-categories/")?)
    }

    /// Create a task category. Requires the manager role or higher.
    /// Every project's task categories in one request. Resolving a category
    /// name organization-wide otherwise costs a request per project.
    pub fn organization_task_categories(&self) -> Result<Value> {
        self.get(&self.org_path("task-categories/")?)
    }

    pub fn create_task_category(&self, project: &str, body: &Value) -> Result<Value> {
        self.post(&self.project_path(project, "task-categories/")?, body)
    }

    /// Update a task category. Requires the manager role or higher.
    pub fn patch_task_category(
        &self,
        project: &str,
        category_id: &str,
        body: &Value,
    ) -> Result<Value> {
        self.patch(
            &self.project_path(project, &format!("task-categories/{}", enc(category_id)))?,
            body,
        )
    }

    pub fn assignable_users(&self, project: &str) -> Result<Value> {
        self.get(&self.project_path(project, "assignable-users/")?)
    }

    /// Mention autocomplete candidates (organization members + mention groups).
    /// The organization member list (`members/`) is admin-only, so this is the
    /// user list every role can read.
    pub fn mention_candidates(&self) -> Result<Value> {
        self.get(&self.org_path("mention-candidates/")?)
    }

    /// List notifications addressed to you (user-scoped, org-independent).
    ///
    /// `types` filters by notification type (empty = every type); the server
    /// rejects an unknown spelling rather than returning nothing. `before` is a
    /// notification id: pass the last id of a page to get the one behind it.
    /// The server caps a page at 100, so a backlog deeper than that is only
    /// reachable with the cursor.
    pub fn notifications(
        &self,
        limit: u32,
        unread_only: bool,
        types: &[String],
        before: Option<&str>,
    ) -> Result<Value> {
        self.get(&notifications_path(limit, unread_only, types, before))
    }

    /// Mark notifications as read (by ids, or all=true). Returns the updated unread count.
    /// mark-read is a write, so it requires a write-scoped API key.
    pub fn mark_notifications_read(&self, ids: &[String], all: bool) -> Result<Value> {
        self.post(
            "/api/user/notifications/mark-read",
            &json!({ "ids": ids, "all": all }),
        )
    }
}

pub fn from_value<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).context("unexpected API response shape")
}

fn truncate(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

/// Extract the gist from both `{"detail": "..."}` error bodies (400/403/404)
/// and the pydantic-style `{"detail": [...]}` form (422).
fn extract_detail(body: &str) -> String {
    match serde_json::from_str::<Value>(body) {
        Ok(value) => match value.get("detail") {
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
            None => truncate(body.trim(), 300),
        },
        Err(_) => truncate(body.trim(), 300),
    }
}

/// Build the query for the notifications list.
///
/// Split out from the request so the parameter shape can be tested without a
/// server: `types` is sent as one comma-separated value (the same spelling the
/// WebSocket takes) rather than repeated parameters, and both user-supplied
/// values are percent-encoded.
fn notifications_path(
    limit: u32,
    unread_only: bool,
    types: &[String],
    before: Option<&str>,
) -> String {
    let mut path = format!("/api/user/notifications?limit={limit}");
    if unread_only {
        path.push_str("&unread_only=true");
    }
    let joined = types.join(",");
    if !joined.is_empty() {
        path.push_str(&format!("&types={}", enc(&joined)));
    }
    if let Some(before) = before {
        path.push_str(&format!("&before={}", enc(before)));
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_path_defaults_to_no_filter() {
        assert_eq!(
            notifications_path(30, false, &[], None),
            "/api/user/notifications?limit=30"
        );
    }

    #[test]
    fn notifications_path_joins_types_with_commas() {
        let types = vec!["task_mentioned".to_string(), "task_assigned".to_string()];
        assert_eq!(
            notifications_path(30, false, &types, None),
            "/api/user/notifications?limit=30&types=task_mentioned%2Ctask_assigned"
        );
    }

    #[test]
    fn notifications_path_carries_the_cursor_and_unread_only() {
        assert_eq!(
            notifications_path(100, true, &[], Some("019ff4-cursor")),
            "/api/user/notifications?limit=100&unread_only=true&before=019ff4-cursor"
        );
    }

    #[test]
    fn notifications_path_encodes_user_supplied_values() {
        // A bad cursor belongs to the server to reject; it must not be able to
        // graft extra query parameters on the way there.
        let types = vec!["a&limit=1".to_string()];
        let path = notifications_path(30, false, &types, Some("b&unread_only=true"));
        assert_eq!(
            path,
            "/api/user/notifications?limit=30&types=a%26limit%3D1&before=b%26unread_only%3Dtrue"
        );
    }
}
