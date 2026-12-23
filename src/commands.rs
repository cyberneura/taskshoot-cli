use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::{bail, Context, Error, Result};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::api::{from_value, Api, TasksQuery};
use crate::models::{
    AssignableUser, DependencyRef, Me, MentionCandidate, NotificationList, Org, OrgUser,
    PriorityOption, Project, ReactionEmoji, SearchResult, Task, TaskCategory, TaskEvent,
    TaskRelative, TaskTemplate, Workflow,
};
use crate::output::{print_table, truncate_width};
use crate::stages;
use crate::taskref::{parse_task_ref, TaskRef};

fn print_json(value: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

/// From a task argument (KEY-N or UUID), derive the project key and the API task_ref.
/// A slug embeds the key, so it takes precedence over --project. A UUID requires --project.
fn resolve_target(task_arg: &str, project: Option<&str>) -> Result<(String, String)> {
    let task_ref = parse_task_ref(task_arg)?;
    match &task_ref {
        TaskRef::Slug { project_key, .. } => {
            if let Some(project) = project {
                if project != project_key {
                    bail!("--project {project} conflicts with the project key in '{task_arg}'");
                }
            }
            Ok((project_key.clone(), task_ref.api_ref()))
        }
        TaskRef::Uuid(_) => {
            let project =
                project.context("--project is required when referencing a task by UUID")?;
            Ok((project.to_string(), task_ref.api_ref()))
        }
    }
}

/// Resolve an assignee/owner spec: "me" → yourself, UUID → as-is, otherwise
/// match handle_name / display_name of assignable-users (case-insensitive).
fn resolve_user_id(api: &Api, project: &str, spec: &str) -> Result<String> {
    lookup_user_id(api, project, spec)?
        .with_context(|| format!("no user matched '{spec}' in project {project}"))
}

/// The lookup behind `resolve_user_id`. A spec matching nobody in this project
/// is `Ok(None)` rather than an error, so a multi-project listing can try the
/// next project; an ambiguous spec is still an error (looking elsewhere cannot
/// fix it).
fn lookup_user_id(api: &Api, project: &str, spec: &str) -> Result<Option<String>> {
    if spec == "me" {
        let me: Me = from_value(api.me()?)?;
        return Ok(Some(me.id));
    }
    if Uuid::parse_str(spec).is_ok() {
        return Ok(Some(spec.to_string()));
    }
    let users: Vec<AssignableUser> = from_value(api.assignable_users(project)?)?;
    let needle = spec.to_lowercase();
    let matches: Vec<&AssignableUser> = users
        .iter()
        .filter(|u| {
            u.display_name.to_lowercase() == needle
                || u.handle_name
                    .as_deref()
                    .is_some_and(|h| h.to_lowercase() == needle)
        })
        .collect();
    match matches.len() {
        1 => Ok(Some(matches[0].id.clone())),
        0 => Ok(None),
        _ => bail!(
            "ambiguous user '{spec}': {}",
            matches
                .iter()
                .map(|u| u.display_name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn task_workflow_stages(
    api: &Api,
    project: &str,
    task_workflow_id: &Option<String>,
) -> Result<Vec<crate::models::Stage>> {
    let workflows: Vec<Workflow> = from_value(api.project_workflows(project)?)?;
    Ok(stages::stages_for_workflow(&workflows, task_workflow_id)?.to_vec())
}

fn format_change_value(value: &Value) -> String {
    match value {
        Value::Null => "-".to_string(),
        Value::String(s) if s.is_empty() => "-".to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn author_name(author: &Option<crate::models::TaskAuthor>) -> String {
    author
        .as_ref()
        .map(|a| {
            if a.is_bot {
                format!("{} [bot]", a.display_name)
            } else {
                a.display_name.clone()
            }
        })
        .unwrap_or_else(|| "-".to_string())
}

fn print_task_line(value: &Value, verb: &str) -> Result<()> {
    let task: Task = from_value(value.clone())?;
    println!(
        "{} {}: {} / status: {} ({}) / phase: {} / assignee: {} / category: {}{}",
        verb,
        task.display_ref(),
        task.title,
        task.status_label,
        task.status,
        task.phase,
        author_name(&task.assignee),
        task.category.as_ref().map_or("-", |c| c.name.as_str()),
        // Only shown for a child task, so the line stays as it was otherwise
        task.parent
            .as_ref()
            .map(|p| format!(" / parent: {}", p.display_ref()))
            .unwrap_or_default(),
    );
    Ok(())
}

// --- commands ----------------------------------------------------------

pub fn me(api: &Api, json: bool) -> Result<()> {
    let value = api.me()?;
    if json {
        return print_json(&value);
    }
    let me: Me = from_value(value)?;
    println!("{} <{}>", me.display_name, me.email);
    println!("id:           {}", me.id);
    println!("organization: {}", api.organization().unwrap_or("-"));
    Ok(())
}

pub fn orgs(api: &Api, json: bool) -> Result<()> {
    let value = api.orgs()?;
    if json {
        return print_json(&value);
    }
    let items: Vec<Org> = from_value(value)?;
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|o| {
            vec![
                o.code_name.clone(),
                o.display_name.clone(),
                o.role.clone().unwrap_or_default(),
            ]
        })
        .collect();
    print_table(&["CODE", "NAME", "ROLE"], &rows);
    Ok(())
}

pub fn projects(api: &Api, json: bool) -> Result<()> {
    let value = api.projects()?;
    if json {
        return print_json(&value);
    }
    let items: Vec<Project> = from_value(value)?;
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|p| {
            vec![
                p.key.clone(),
                p.name.clone(),
                if p.is_default {
                    "default".to_string()
                } else {
                    String::new()
                },
                if p.active {
                    "active".to_string()
                } else {
                    "inactive".to_string()
                },
            ]
        })
        .collect();
    print_table(&["KEY", "NAME", "DEFAULT", "STATE"], &rows);
    Ok(())
}

/// Organization users, taken from the mention candidates: the member list
/// (`members/`) is admin-only, while this endpoint is readable by every role
/// and fills in the same handle names that mentions use.
fn fetch_org_users(api: &Api) -> Result<Vec<OrgUser>> {
    let candidates: Vec<MentionCandidate> = from_value(api.mention_candidates()?)?;
    Ok(candidates
        .iter()
        .filter(|c| c.candidate_type == "user")
        .map(OrgUser::from_candidate)
        .collect())
}

/// Users matching a spec: user id (exact), or handle name / display name
/// (case-insensitive). Returns every match so the caller can report ambiguity
/// instead of picking one arbitrarily.
fn match_org_users<'a>(users: &'a [OrgUser], spec: &str) -> Vec<&'a OrgUser> {
    let spec = spec.trim();
    let needle = spec.to_lowercase();
    users
        .iter()
        .filter(|u| {
            u.id == spec
                || u.display_name.to_lowercase() == needle
                || u.handle_name
                    .as_deref()
                    .is_some_and(|h| h.to_lowercase() == needle)
        })
        .collect()
}

const USER_COLUMNS: [&str; 3] = ["ID", "HANDLE", "NAME"];

fn user_row(user: &OrgUser) -> Vec<String> {
    vec![
        user.id.clone(),
        user.handle_name.clone().unwrap_or_else(|| "-".to_string()),
        user.display_name.clone(),
    ]
}

pub fn users(api: &Api, json: bool) -> Result<()> {
    let users = fetch_org_users(api)?;
    if json {
        return print_json(&serde_json::to_value(&users)?);
    }
    let rows: Vec<Vec<String>> = users.iter().map(user_row).collect();
    print_table(&USER_COLUMNS, &rows);
    Ok(())
}

pub fn user(api: &Api, spec: &str, json: bool) -> Result<()> {
    // "me" cannot be matched against the list: bots have no handle name, and a
    // display name is not necessarily unique. Resolve it to an id first.
    // The trim keeps it consistent with match_org_users, which also trims.
    let spec = if spec.trim() == "me" {
        let me: Me = from_value(api.me()?)?;
        me.id
    } else {
        spec.to_string()
    };
    let users = fetch_org_users(api)?;
    let matches = match_org_users(&users, &spec);
    let user = match matches.len() {
        1 => matches[0],
        0 => bail!("no user matched '{spec}' in this organization"),
        _ => bail!(
            "ambiguous user '{spec}': {}",
            matches
                .iter()
                .map(|u| u.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    if json {
        return print_json(&serde_json::to_value(user)?);
    }
    print_table(&USER_COLUMNS, &[user_row(user)]);
    Ok(())
}

pub fn workflows(api: &Api, project: &str, json: bool) -> Result<()> {
    let value = api.project_workflows(project)?;
    if json {
        return print_json(&value);
    }
    let flows: Vec<Workflow> = from_value(value)?;
    for flow in &flows {
        let mut marks: Vec<&str> = Vec::new();
        if flow.is_default {
            marks.push("project default");
        }
        if !flow.active {
            marks.push("inactive");
        }
        let suffix = if marks.is_empty() {
            String::new()
        } else {
            format!(" ({})", marks.join(", "))
        };
        println!("{}{}", flow.name, suffix);
        for stage in &flow.stages {
            if !stage.active {
                continue;
            }
            let mut flags: Vec<&str> = Vec::new();
            if stage.is_initial {
                flags.push("initial");
            }
            if stage.is_terminal {
                flags.push("terminal");
            }
            let flag_str = if flags.is_empty() {
                String::new()
            } else {
                format!("  [{}]", flags.join(","))
            };
            println!("  {:>5}  {}{}", stage.value, stage.label, flag_str);
        }
        println!();
    }
    Ok(())
}

pub fn categories(api: &Api, project: &str, json: bool) -> Result<()> {
    let value = api.task_categories(project)?;
    if json {
        return print_json(&value);
    }
    let mut items: Vec<TaskCategory> = from_value(value)?;
    items.sort_by_key(|c| c.ordering);
    let rows: Vec<Vec<String>> = items.iter().map(category_row).collect();
    print_table(&CATEGORY_COLUMNS, &rows);
    Ok(())
}

pub fn priorities(api: &Api, project: &str, json: bool) -> Result<()> {
    let value = api.priority_options(project)?;
    if json {
        return print_json(&value);
    }
    let mut items: Vec<PriorityOption> = from_value(value)?;
    items.sort_by_key(|o| o.value);
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|o| {
            vec![
                o.value.to_string(),
                o.label.clone(),
                if o.active { "active" } else { "inactive" }.to_string(),
            ]
        })
        .collect();
    print_table(&["VALUE", "LABEL", "STATE"], &rows);
    Ok(())
}

/// Resolve a `--priority` spec into the value sent to the server: a number is
/// passed through as-is, anything else is looked up as a priority label of the
/// project (case-insensitive).
fn resolve_priority(api: &Api, project: &str, spec: &str) -> Result<i64> {
    if let Ok(value) = spec.trim().parse::<i64>() {
        return Ok(value);
    }
    let options: Vec<PriorityOption> = from_value(api.priority_options(project)?)?;
    match_priority(spec, &options)
}

/// Match a priority label against the options. Active options win over
/// inactive ones with the same label, so a label that was retired and
/// re-created still resolves.
fn match_priority(spec: &str, options: &[PriorityOption]) -> Result<i64> {
    let needle = spec.trim().to_lowercase();
    if needle.is_empty() {
        bail!("--priority is empty; specify a label or a number");
    }
    let matching = |active: bool| -> Vec<&PriorityOption> {
        options
            .iter()
            .filter(|o| o.active == active && o.label.trim().to_lowercase() == needle)
            .collect()
    };
    let mut matches = matching(true);
    if matches.is_empty() {
        matches = matching(false);
    }
    match matches.as_slice() {
        [only] => Ok(only.value),
        [] => {
            // Inactive options are listed too (marked), since they still resolve.
            let mut sorted: Vec<&PriorityOption> = options.iter().collect();
            sorted.sort_by_key(|o| (!o.active, o.value));
            bail!(
                "unknown priority '{}' in this project; available (smaller is higher): {}",
                spec.trim(),
                sorted
                    .iter()
                    .map(|o| if o.active {
                        format!("{} ({})", o.label, o.value)
                    } else {
                        format!("{} ({}, inactive)", o.label, o.value)
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        _ => bail!(
            "priority label '{}' is ambiguous; specify the number instead",
            spec.trim()
        ),
    }
}

const CATEGORY_COLUMNS: [&str; 5] = ["ID", "NAME", "COLOR", "ORDERING", "STATE"];

fn category_row(category: &TaskCategory) -> Vec<String> {
    vec![
        category.id.clone(),
        category.name.clone(),
        category.color.clone(),
        category.ordering.to_string(),
        if category.active {
            "active"
        } else {
            "inactive"
        }
        .to_string(),
    ]
}

/// Print one category (used after create / update).
fn print_category(value: &Value, json: bool) -> Result<()> {
    if json {
        return print_json(value);
    }
    let category: TaskCategory = from_value(value.clone())?;
    print_table(&CATEGORY_COLUMNS, &[category_row(&category)]);
    Ok(())
}

pub struct CategoryCreateArgs {
    pub project: String,
    pub name: String,
    pub color: Option<String>,
    pub ordering: Option<u32>,
    pub inactive: bool,
}

pub fn category_create(api: &Api, args: &CategoryCreateArgs, json: bool) -> Result<()> {
    let name = args.name.trim();
    if name.is_empty() {
        bail!("--name is empty");
    }
    let mut body = Map::new();
    body.insert("name".to_string(), json!(name));
    if let Some(color) = &args.color {
        body.insert("color".to_string(), json!(color));
    }
    if let Some(ordering) = args.ordering {
        body.insert("ordering".to_string(), json!(ordering));
    }
    if args.inactive {
        body.insert("active".to_string(), json!(false));
    }
    let value = api.create_task_category(&args.project, &Value::Object(body))?;
    print_category(&value, json)
}

pub struct CategoryUpdateArgs {
    pub project: String,
    /// Existing category: name (case-insensitive) or id.
    pub category: String,
    pub name: Option<String>,
    pub color: Option<String>,
    pub ordering: Option<u32>,
    pub active: Option<bool>,
}

pub fn category_update(api: &Api, args: &CategoryUpdateArgs, json: bool) -> Result<()> {
    // Build (and validate) the body before resolving the category, so that a call with
    // no field options fails locally instead of spending a category lookup first.
    let mut body = Map::new();
    if let Some(name) = &args.name {
        let name = name.trim();
        if name.is_empty() {
            bail!("--name is empty");
        }
        body.insert("name".to_string(), json!(name));
    }
    if let Some(color) = &args.color {
        body.insert("color".to_string(), json!(color));
    }
    if let Some(ordering) = args.ordering {
        body.insert("ordering".to_string(), json!(ordering));
    }
    if let Some(active) = args.active {
        body.insert("active".to_string(), json!(active));
    }
    if body.is_empty() {
        bail!("nothing to update: pass --name, --color, --ordering or --active");
    }
    let category_id = resolve_category_id(api, &args.project, &args.category)?
        .context("category is empty; specify a category name or id")?;
    let value = api.patch_task_category(&args.project, &category_id, &Value::Object(body))?;
    print_category(&value, json)
}

/// Resolve a category spec: UUID → as-is, otherwise match a category name in the
/// project (case-insensitive). An empty string means None (clear it).
fn resolve_category_id(api: &Api, project: &str, spec: &str) -> Result<Option<String>> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Ok(None);
    }
    if Uuid::parse_str(spec).is_ok() {
        return Ok(Some(spec.to_string()));
    }
    let categories: Vec<TaskCategory> = from_value(api.task_categories(project)?)?;
    let needle = spec.to_lowercase();
    let matches: Vec<&TaskCategory> = categories
        .iter()
        .filter(|c| c.name.to_lowercase() == needle)
        .collect();
    match matches.len() {
        1 => Ok(Some(matches[0].id.clone())),
        0 => bail!(
            "unknown category '{spec}' in this project; available: {}",
            categories
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => bail!("category name '{spec}' is ambiguous; specify a category id"),
    }
}

/// Resolve the `--category` specs of one project into category ids.
///
/// A category name is only unique within a project (the API takes ids for
/// exactly that reason), so this runs per project, the same way a status label
/// does. `strictness` decides what an unknown name means: named with
/// `--project` it is an error, in a sweep it simply matches nothing *here*
/// while the other names still apply.
fn resolve_list_categories(
    api: &Api,
    project: &str,
    specs: &[String],
    strictness: LabelStrictness,
) -> Result<Vec<String>> {
    if specs.is_empty() {
        return Ok(Vec::new());
    }
    let mut ids: Vec<String> = Vec::new();
    // Fetched on the first name that needs it, so a filter given entirely as
    // ids costs no extra request -- which matters in a sweep, where this runs
    // once per project.
    let mut categories: Option<Vec<TaskCategory>> = None;
    for spec in specs {
        let spec = spec.trim();
        if spec.is_empty() {
            bail!("empty category value (check for a stray comma)");
        }
        // A UUID is taken as given: it may well belong to another project of
        // the sweep, in which case it simply matches nothing here.
        if Uuid::parse_str(spec).is_ok() {
            if !ids.iter().any(|id| id == spec) {
                ids.push(spec.to_string());
            }
            continue;
        }
        let categories = match &categories {
            Some(categories) => categories,
            None => categories.insert(from_value(api.task_categories(project)?)?),
        };
        let needle = spec.to_lowercase();
        let matches: Vec<&TaskCategory> = categories
            .iter()
            .filter(|c| c.name.to_lowercase() == needle)
            .collect();
        match matches.len() {
            1 => {
                let id = matches[0].id.clone();
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            // An ambiguous name is undecidable here whatever the strictness:
            // the project genuinely has two categories by that name.
            0 if strictness == LabelStrictness::Strict => {
                return Err(Error::new(UnanswerableProject::NoCategoryResolved(
                    format!(
                        "unknown category '{spec}' in this project; available: {}",
                        categories
                            .iter()
                            .map(|c| c.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )));
            }
            0 => {}
            _ => bail!("category name '{spec}' is ambiguous; specify a category id"),
        }
    }
    Ok(ids)
}

/// How `tasks` reports its result. Both fields are output modes rather than
/// filters, so they are grouped here instead of in `TasksFilter`.
#[derive(Clone, Copy)]
pub struct TasksOutput {
    pub json: bool,
    /// Print only the number of matching tasks
    pub count: bool,
}

/// Which projects a listing covers. Not a task filter: it decides which
/// projects are asked, not which of their tasks match.
pub struct ProjectScope {
    /// The `--project` values; empty means "sweep the organization".
    pub projects: Vec<String>,
    /// Whether an organization sweep also covers archived projects. Only
    /// meaningful when `projects` is empty (clap rejects the combination).
    pub include_archived: bool,
}

pub struct TasksFilter {
    pub status: Vec<String>,
    /// Category names or ids. Multiple values are OR'd; empty means no
    /// category filter.
    pub category: Vec<String>,
    /// Labels (exact match). Multiple values are OR'd; empty means no label
    /// filter.
    pub label: Vec<String>,
    pub exclude_status: Vec<String>,
    pub exclude_phase: Vec<String>,
    pub assignee: Option<String>,
    pub mentioned: Option<String>,
    pub mentioned_or_assignee: Option<String>,
    pub untracked: bool,
    pub tracked: bool,
    pub bot_ready: Option<bool>,
    /// Drop tasks with an open blocker (blocked by)
    pub exclude_blocked: bool,
    /// Due-date filter: overdue / today / week / none
    pub due: Option<String>,
    pub limit: Option<u32>,
}

/// A phase (TaskPhase) is accepted as either a label or an english value and is
/// normalized to the english value used by the API. Unlike status it is a fixed
/// enum, so it is resolved locally without hitting the workflow API (keep this in
/// sync with TaskPhase in the backend `task/models.py`).
fn resolve_phase(input: &str) -> Result<&'static str> {
    match input.trim() {
        "pre_approval" | "着手前承認" => Ok("pre_approval"),
        "in_progress" | "進行中" => Ok("in_progress"),
        "acceptance" | "検収" => Ok("acceptance"),
        "done" | "完了" => Ok("done"),
        "rejected" | "却下" => Ok("rejected"),
        "cancelled" | "中止" => Ok("cancelled"),
        "invalid" | "無効" => Ok("invalid"),
        "" => bail!("empty phase value (check for a stray comma)"),
        other => bail!(
            "unknown phase '{other}' (expected one of: 着手前承認/進行中/検収/完了/\
             却下/中止/無効, or their english values pre_approval/in_progress/\
             acceptance/done/rejected/cancelled/invalid)"
        ),
    }
}

/// Trim and dedupe `--label` values (the server trims them the same way). An
/// empty value is rejected rather than dropped: `--label ''` would otherwise
/// silently widen the listing to every task.
fn normalize_labels(inputs: &[String]) -> Result<Vec<String>> {
    let mut labels: Vec<String> = Vec::new();
    for input in inputs {
        let label = input.trim();
        if label.is_empty() {
            bail!("empty label value (check for a stray comma)");
        }
        if !labels.iter().any(|l| l == label) {
            labels.push(label.to_string());
        }
    }
    Ok(labels)
}

/// Whether the task JSON carries at least one of `labels`. Stored labels are
/// compared as is, the same as the server, so the result does not depend on
/// whether the server applied the filter.
fn task_has_any_label(task: &Value, labels: &[String]) -> bool {
    task["labels"].as_array().is_some_and(|values| {
        values
            .iter()
            .filter_map(Value::as_str)
            .any(|value| labels.iter().any(|l| l == value))
    })
}

/// Resolve multiple phase specs into a list of english values (deduped).
fn resolve_phases(inputs: &[String]) -> Result<Vec<String>> {
    let mut values: Vec<String> = Vec::new();
    for input in inputs {
        let value = resolve_phase(input)?.to_string();
        if !values.contains(&value) {
            values.push(value);
        }
    }
    Ok(values)
}

/// "This project cannot answer this query": the filter names a status its
/// workflows do not define, or define ambiguously. It is a property of the
/// project, so retrying or waiting cannot change it.
///
/// It is a distinct error type so that a sweep over every project (`--project`
/// omitted) can recognize it by `downcast_ref` and leave that project out, while
/// an outage or a broken response still fails the command rather than being
/// downgraded to a short list that looks complete. Each variant carries its own
/// message so the printed error reads exactly as it did before.
#[derive(Debug)]
enum UnanswerableProject {
    /// None of the project's workflows define this status label. In a sweep it
    /// is per-label rather than fatal: `--status` values are OR'd, so a label
    /// this project does not define simply matches nothing here.
    UnknownStatus(String),
    /// The label maps to different values in different workflows of the project,
    /// so it cannot be turned into one server-side filter. Unlike an unknown
    /// label this is never treated as "matches nothing" -- the request is
    /// genuinely undecidable here.
    AmbiguousStatus(String),
    /// A `--status` filter was given but not one of its labels exists in this
    /// project, so the filter selects nothing at all here.
    NoStatusResolved(String),
    /// A `--category` filter was given but the project defines none of the
    /// names, so the filter selects nothing at all here. Like a status label,
    /// a category name is per project.
    NoCategoryResolved(String),
}

impl std::fmt::Display for UnanswerableProject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownStatus(message)
            | Self::AmbiguousStatus(message)
            | Self::NoStatusResolved(message)
            | Self::NoCategoryResolved(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for UnanswerableProject {}

/// Resolve a status label for list filtering. Looks across all of the project's
/// workflows, and errors if the same label maps to different values across flows
/// (prompting a numeric value instead).
///
/// Both failures are `UnanswerableProject`: the label belongs to the project's
/// workflows, so another project may well resolve it.
fn resolve_list_status_label(workflows: &[Workflow], input: &str) -> Result<i64> {
    let mut matches: Vec<(i64, String)> = Vec::new();
    for flow in workflows {
        if let Some(stage) = flow.stages.iter().find(|s| s.active && s.label == input) {
            if !matches.iter().any(|(value, _)| *value == stage.value) {
                matches.push((stage.value, flow.name.clone()));
            }
        }
    }
    match matches.len() {
        1 => Ok(matches[0].0),
        0 => Err(Error::new(UnanswerableProject::UnknownStatus(format!(
            "unknown status '{input}' in this project's workflows"
        )))),
        _ => Err(Error::new(UnanswerableProject::AmbiguousStatus(format!(
            "status label '{input}' maps to different values across workflows ({}); \
             specify a numeric value",
            matches
                .iter()
                .map(|(value, flow)| format!("{value} in {flow}"))
                .collect::<Vec<_>>()
                .join(", ")
        )))),
    }
}

/// The result of resolving a status filter.
///
/// The server can only filter status by numeric value, so if another workflow
/// uses the same value with a different label, filtering by label still sweeps in
/// tasks of that other label. On the include side these can be dropped by
/// client-side re-filtering via `labels` / `numeric_values`, but on the exclude
/// side the server has already dropped them so they cannot be recovered (we only
/// warn via `collisions`).
#[derive(Default)]
struct ResolvedStatuses {
    /// Status values to send to the server (deduplicated)
    values: Vec<i64>,
    /// The portion specified by label (for re-filtering)
    labels: Vec<String>,
    /// The portion specified directly by number (kept in re-filtering even if the label differs)
    numeric_values: Vec<i64>,
    /// Explanation of when a label-specified value also collides with other labels
    collisions: Vec<String>,
}

impl ResolvedStatuses {
    fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// Enumerate places where another workflow assigns a different label to the same value.
fn status_value_collisions(workflows: &[Workflow], label: &str, value: i64) -> Vec<String> {
    let mut out = Vec::new();
    for flow in workflows {
        for stage in &flow.stages {
            if stage.active && stage.value == value && stage.label != label {
                out.push(format!(
                    "{label} (={value}) also matches '{}' in {}",
                    stage.label, flow.name
                ));
            }
        }
    }
    out
}

/// What an unresolvable status label means for the project being listed.
#[derive(Clone, Copy, PartialEq)]
enum LabelStrictness {
    /// The user named this project with `--project`, so a label its workflows do
    /// not define is an error: a project asked about by name must not silently
    /// match nothing.
    Strict,
    /// The project came from a `--project`-less sweep. `--status` values are
    /// OR'd, and workflows differ across an organization, so a label this project
    /// does not define contributes no matches *here* while the other labels still
    /// apply -- `--status draft,起案` must not cost a project all of its `draft`
    /// tasks. The project is only dropped when nothing at all resolves (see
    /// `NoStatusResolved`). An *ambiguous* label is still an error either way.
    Lenient,
}

/// Resolve statuses for list filtering (supports multiple values). Only when at
/// least one label is present is the workflow fetched once, and all labels are
/// resolved with it (does not hit the API once per value). Duplicates are folded.
fn resolve_list_statuses(
    api: &Api,
    project: &str,
    inputs: &[String],
    strictness: LabelStrictness,
) -> Result<ResolvedStatuses> {
    if inputs.is_empty() {
        return Ok(ResolvedStatuses::default());
    }
    let inputs: Vec<&str> = inputs.iter().map(|s| s.trim()).collect();
    if inputs.iter().any(|s| s.is_empty()) {
        bail!("empty status value (check for a stray comma)");
    }
    let needs_labels = inputs.iter().any(|s| s.parse::<i64>().is_err());
    let workflows: Vec<Workflow> = if needs_labels {
        from_value(api.project_workflows(project)?)?
    } else {
        Vec::new()
    };
    resolve_status_inputs(&workflows, &inputs, strictness)
}

/// The per-value half of `resolve_list_statuses`, against workflows already
/// fetched. Values are OR'd, so an unknown label under `Lenient` drops out and
/// the rest still resolve; the caller decides what an empty result means for the
/// filter it is building (see `project_tasks`).
fn resolve_status_inputs(
    workflows: &[Workflow],
    inputs: &[&str],
    strictness: LabelStrictness,
) -> Result<ResolvedStatuses> {
    let mut resolved = ResolvedStatuses::default();
    for input in inputs {
        let value = match input.parse::<i64>() {
            Ok(value) => {
                resolved.numeric_values.push(value);
                value
            }
            Err(_) => match resolve_list_status_label(workflows, input) {
                Ok(value) => {
                    resolved.labels.push(input.to_string());
                    resolved
                        .collisions
                        .extend(status_value_collisions(workflows, input, value));
                    value
                }
                // In a sweep an unknown label just matches nothing here; the
                // other OR'd values still decide what this project returns
                Err(error)
                    if strictness == LabelStrictness::Lenient
                        && matches!(
                            error.downcast_ref(),
                            Some(UnanswerableProject::UnknownStatus(_))
                        ) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            },
        };
        if !resolved.values.contains(&value) {
            resolved.values.push(value);
        }
    }
    Ok(resolved)
}

/// The projects one listing covers, and how they were chosen.
struct ProjectSelection {
    keys: Vec<String>,
    /// True when `--project` was omitted and the whole organization was swept.
    /// A project nobody named is dropped from the sweep when it cannot answer the
    /// query (see `UnanswerableProject`); with an explicit `--project` the same
    /// failure is an error, because a project the user asked about must not
    /// silently match nothing.
    implicit: bool,
}

/// Decide which projects to list: the ones given, or the whole organization when
/// `--project` is omitted.
fn resolve_project_keys(
    api: &Api,
    projects: &[String],
    include_archived: bool,
) -> Result<ProjectSelection> {
    if !projects.is_empty() {
        return Ok(ProjectSelection {
            keys: normalize_project_keys(projects)?,
            implicit: false,
        });
    }
    let all: Vec<Project> = from_value(api.projects()?)?;
    let had_any = !all.is_empty();
    let keys = all_project_keys(all, include_archived);
    if keys.is_empty() {
        if had_any && !include_archived {
            bail!(
                "every project of the organization is archived; \
                 pass --include-archived-projects to sweep them"
            );
        }
        bail!("the organization has no project");
    }
    Ok(ProjectSelection {
        keys,
        implicit: true,
    })
}

/// Every project of the organization, in the order the API returned them (which
/// is the tiebreaker of the merged listing).
///
/// Inactive (archived) projects are left out unless `include_archived`: a sweep
/// looks for work in progress, and an archived project holds none while still
/// costing a request (two with --mentioned-or-assignee) and padding the result.
/// An explicit `--project` never reaches here, so an archived project stays
/// listable by name.
fn all_project_keys(projects: Vec<Project>, include_archived: bool) -> Vec<String> {
    projects
        .into_iter()
        .filter(|p| include_archived || p.active)
        .map(|p| p.key)
        .collect()
}

/// Whether a project's failure should drop it from the listing instead of failing
/// the command: only for a project the user did not name, and only when the
/// project itself cannot answer the query. A transport error, a server error or an
/// unexpected response shape is never skipped -- turning an outage into a short
/// list that exits 0 would misreport it as an answer.
fn is_skippable_project_error(error: &Error, implicit: bool) -> bool {
    implicit && error.downcast_ref::<UnanswerableProject>().is_some()
}

/// Normalize the `--project` values: trim, reject blanks, and fold duplicates
/// while keeping the order given (the order decides which project resolves the
/// user filter, and is the tiebreaker of the merged output).
///
/// Only called with at least one value: an omitted `--project` means "every
/// project" and is handled by `resolve_project_keys` before this point.
fn normalize_project_keys(projects: &[String]) -> Result<Vec<String>> {
    let mut keys: Vec<String> = Vec::new();
    for project in projects {
        let key = project.trim();
        if key.is_empty() {
            bail!("empty project key (check for a stray comma)");
        }
        if !keys.iter().any(|k| k == key) {
            keys.push(key.to_string());
        }
    }
    if keys.is_empty() {
        bail!("no project key given");
    }
    Ok(keys)
}

/// Resolve a user spec once for a multi-project listing.
///
/// `assignable-users` is project-scoped while a user id is organization-wide, so
/// "not a member of the first project" is no reason to fail when the same person
/// is a member of another project being listed: try the projects in order and
/// take the first hit.
///
/// Statuses are *not* resolved this way (see `project_tasks`): a status label
/// belongs to the project's workflows, so it has to be resolved per project.
fn resolve_user_id_for_projects(api: &Api, projects: &[String], spec: &str) -> Result<String> {
    for project in projects {
        if let Some(id) = lookup_user_id(api, project, spec)? {
            return Ok(id);
        }
    }
    match projects {
        [project] => bail!("no user matched '{spec}' in project {project}"),
        _ => bail!(
            "no user matched '{spec}' in projects {}",
            projects.join(", ")
        ),
    }
}

/// Days between 1970-01-01 and the given civil date (Howard Hinnant's
/// `days_from_civil`), so that a timestamp can be reduced to an instant without
/// pulling in a date/time crate.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400; // [0, 399]
    let shifted_month = (month + 9) % 12; // March = 0
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1; // [0, 365]
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year; // [0, 146096]
    era * 146097 + day_of_era - 719468
}

/// Split "12:34:56.789+09:00" into its time part and the offset in minutes.
/// A missing offset is taken as UTC (the API always sends one).
fn split_utc_offset(rest: &str) -> Option<(&str, i64)> {
    if let Some(time) = rest.strip_suffix(['Z', 'z']) {
        return Some((time, 0));
    }
    // The time itself holds no sign, so the last one starts the offset
    let Some(sign_at) = rest.rfind(['+', '-']) else {
        return Some((rest, 0));
    };
    let (time, offset) = rest.split_at(sign_at);
    let sign = if offset.starts_with('-') { -1 } else { 1 };
    // "+09:00" / "+0900" / "+09"
    let digits: Vec<u32> = offset[1..]
        .chars()
        .filter(|c| *c != ':')
        .map(|c| c.to_digit(10))
        .collect::<Option<_>>()?;
    let number = |digits: &[u32]| digits.iter().fold(0i64, |n, d| n * 10 + i64::from(*d));
    let (hours, minutes) = match digits.len() {
        2 => (number(&digits), 0),
        4 => (number(&digits[..2]), number(&digits[2..])),
        _ => return None,
    };
    Some((time, sign * (hours * 60 + minutes)))
}

/// Parse an API timestamp into (seconds since the epoch, microseconds).
///
/// The values are ISO 8601 (`2026-08-05T09:47:08.921505+00:00`), but the exact
/// text varies -- the offset may be written `Z`, and a whole second is sent
/// without the `.000000` -- so comparing the strings would disagree with the
/// chronological order. Parsing is done here rather than with a date crate
/// because ordering a listing is the only thing the CLI needs it for.
fn parse_timestamp(raw: &str) -> Option<(i64, u32)> {
    let (date, rest) = raw.trim().split_once('T')?;
    let mut date_parts = date.split('-');
    let year: i64 = date_parts.next()?.parse().ok()?;
    let month: i64 = date_parts.next()?.parse().ok()?;
    let day: i64 = date_parts.next()?.parse().ok()?;
    if date_parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (time, offset_minutes) = split_utc_offset(rest)?;
    let mut time_parts = time.split(':');
    let hour: i64 = time_parts.next()?.parse().ok()?;
    let minute: i64 = time_parts.next()?.parse().ok()?;
    let seconds_field = time_parts.next()?;
    if time_parts.next().is_some() {
        return None;
    }
    let (second, fraction) = seconds_field.split_once('.').unwrap_or((seconds_field, ""));
    let second: i64 = second.parse().ok()?;
    // ".9" is 900000 microseconds, so pad on the right (and drop nanoseconds)
    let microseconds = fraction
        .chars()
        .map(|c| c.to_digit(10))
        .chain(std::iter::repeat(Some(0)))
        .take(6)
        .try_fold(0u32, |n, digit| Some(n * 10 + digit?))?;
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second
        - offset_minutes * 60;
    Some((seconds, microseconds))
}

/// Sort key of a listed task: the server orders by `-latest_event_at,
/// -created_at`, so merging several projects on the same key keeps each
/// project's own order intact. A timestamp that cannot be parsed sorts last
/// (there is no sensible instant to place it at).
fn task_sort_key(task: &Value) -> ((i64, u32), (i64, u32)) {
    const OLDEST: (i64, u32) = (i64::MIN, 0);
    let timestamp = |field: &str| {
        task[field]
            .as_str()
            .and_then(parse_timestamp)
            .unwrap_or(OLDEST)
    };
    let created_at = timestamp("created_at");
    let latest_event_at = match task["latest_event_at"].as_str().and_then(parse_timestamp) {
        Some(latest_event_at) => latest_event_at,
        None => created_at,
    };
    (latest_event_at, created_at)
}

/// Order a merged listing the way the server orders a single project's.
fn sort_tasks_newest_first(tasks: &mut [Value]) {
    tasks.sort_by_key(|task| std::cmp::Reverse(task_sort_key(task)));
}

/// Drop tasks already present in the list, keeping the first occurrence. Only
/// needed where the same task can come back from more than one request (a task
/// assigned to a user can also mention them), so the ids are compared as they
/// arrive rather than by re-parsing into a Task.
fn dedupe_tasks_by_id(tasks: &mut Vec<Value>) {
    let mut seen: HashSet<String> = HashSet::new();
    tasks.retain(|task| match task["id"].as_str() {
        // A task with no id cannot be recognized as a duplicate, so keep it
        // rather than silently dropping everything after the first.
        None => true,
        Some(id) => seen.insert(id.to_string()),
    });
}

/// The user filters of one request: the API has no OR between them, so
/// "assignee OR mentioned" is issued as two requests and merged client-side.
#[derive(Clone, Copy)]
struct UserFilters<'a> {
    assignee_id: Option<&'a str>,
    mentioned_user_id: Option<&'a str>,
}

/// The part of a task listing that is resolved once for every project.
struct ProjectTasksQuery<'a> {
    tracked: Option<bool>,
    exclude_phase: &'a [String],
    /// Normalized --label values (see `normalize_labels`).
    labels: &'a [String],
    /// Requests to run per project, OR'd together. Normally one; two when
    /// --mentioned-or-assignee is given.
    user_filters: &'a [UserFilters<'a>],
    /// How to treat a status label this project's workflows do not define.
    strictness: LabelStrictness,
}

/// List one project's tasks. `multi` only decides whether warnings name the
/// project (they would be ambiguous otherwise).
fn project_tasks(
    api: &Api,
    project: &str,
    filter: &TasksFilter,
    shared: &ProjectTasksQuery,
    multi: bool,
) -> Result<Vec<Value>> {
    // A status label is defined by the project's workflows, so it is resolved
    // per project -- the same label can have a different value elsewhere, and for
    // a project the user named an unknown label is an error rather than a project
    // that silently matches nothing (see LabelStrictness).
    // (--status and --exclude-status are mutually exclusive in clap, so the
    //  workflow is fetched at most once)
    let status = resolve_list_statuses(api, project, &filter.status, shared.strictness)?;
    // An include filter that resolved to nothing selects nothing, so listing the
    // project would answer a different question than the one asked. Only reachable
    // when lenient: a strict resolution has already failed on the first label.
    if !filter.status.is_empty() && status.values.is_empty() {
        return Err(Error::new(UnanswerableProject::NoStatusResolved(format!(
            "none of the requested statuses ({}) exist in this project's workflows",
            filter.status.join(", ")
        ))));
    }
    // An *exclude* filter that resolved to nothing needs no such guard: having
    // nothing to exclude here is a real answer, not a different question.
    let exclude_status =
        resolve_list_statuses(api, project, &filter.exclude_status, shared.strictness)?;
    // Same shape as the status filter: an include filter that resolves to
    // nothing here selects nothing, which is a different question from the one
    // asked, so the project is dropped rather than listed empty.
    let category_ids = resolve_list_categories(api, project, &filter.category, shared.strictness)?;
    if !filter.category.is_empty() && category_ids.is_empty() {
        return Err(Error::new(UnanswerableProject::NoCategoryResolved(
            format!(
                "none of the requested categories ({}) exist in this project",
                filter.category.join(", ")
            ),
        )));
    }
    let has_user_filter = shared
        .user_filters
        .iter()
        .any(|f| f.assignee_id.is_some() || f.mentioned_user_id.is_some());
    let has_filter = !status.is_empty()
        || !exclude_status.is_empty()
        || !shared.exclude_phase.is_empty()
        || has_user_filter
        || !category_ids.is_empty()
        || !shared.labels.is_empty()
        || filter.bot_ready.is_some()
        || filter.due.is_some();
    // exclude drops by numeric value on the server, so tasks with a different
    // label sharing that value are swept in too. The client cannot restore them
    // (already absent from the response), so we only warn.
    if !exclude_status.collisions.is_empty() {
        eprintln!(
            "warning: --exclude-status also removed tasks whose label differs but \
             shares the status value: {}",
            exclude_status.collisions.join("; ")
        );
    }
    // The limit is per project: the server applies it before returning, and
    // trimming the merged list afterwards would drop tasks without saying so.
    let limit = filter
        .limit
        .unwrap_or(if has_filter { 500 } else { 200 })
        .clamp(1, 500);
    // Keep raw API fields for --json, so handle it as Value
    let mut items: Vec<Value> = Vec::new();
    let mut truncated = false;
    for user_filter in shared.user_filters {
        let value = api.tasks(
            project,
            &TasksQuery {
                tracked: shared.tracked,
                limit,
                status: status.values.clone(),
                exclude_status: exclude_status.values.clone(),
                exclude_phase: shared.exclude_phase.to_vec(),
                assignee_id: user_filter.assignee_id.map(str::to_string),
                mentioned_user_id: user_filter.mentioned_user_id.map(str::to_string),
                bot_ready: filter.bot_ready,
                category_ids: category_ids.clone(),
                exclude_blocked: filter.exclude_blocked,
                labels: shared.labels.to_vec(),
                due: filter.due.clone(),
            },
        )?;
        let mut page: Vec<Value> = from_value(value)?;
        // If exactly `limit` items came back, older matching tasks may have been cut off
        truncated |= page.len() as u32 >= limit;
        items.append(&mut page);
    }
    // The two halves of an OR overlap (a task can both be assigned to the user
    // and mention them), and each half is only sorted within itself.
    if shared.user_filters.len() > 1 {
        dedupe_tasks_by_id(&mut items);
        sort_tasks_newest_first(&mut items);
    }
    if truncated {
        let scope = if multi {
            format!(" of {project}")
        } else {
            String::new()
        };
        eprintln!(
            "warning: result may be truncated to the newest {limit} tasks{scope}; \
             raise --limit (max 500) if you need more"
        );
    }
    // The label filter is applied again here: a server that predates the
    // `label` parameter ignores it and returns every task, and a bot loop that
    // narrows its work with --label must not pick up the rest. (Against such a
    // server the --limit window is taken before this filter.)
    if !shared.labels.is_empty() {
        items.retain(|t| task_has_any_label(t, shared.labels));
    }
    // When status labels are given, re-filter by exact label match: the server can only
    // filter by number, so if another workflow uses the same value with a
    // different label, those tasks get mixed in. The portion specified directly by
    // number is kept regardless of label (supports mixing labels and numbers).
    if !status.labels.is_empty() {
        items.retain(|t| {
            t["status_label"]
                .as_str()
                .is_some_and(|label| status.labels.iter().any(|l| l == label))
                || t["status"]
                    .as_i64()
                    .is_some_and(|value| status.numeric_values.contains(&value))
        });
    }
    Ok(items)
}

pub fn tasks(
    api: &Api,
    scope: &ProjectScope,
    filter: &TasksFilter,
    output: TasksOutput,
) -> Result<()> {
    let selection = resolve_project_keys(api, &scope.projects, scope.include_archived)?;
    let projects = selection.keys;
    let tracked = if filter.untracked {
        Some(false)
    } else if filter.tracked {
        Some(true)
    } else {
        None
    };
    let exclude_phase = resolve_phases(&filter.exclude_phase)?;
    let labels = normalize_labels(&filter.label)?;
    // A user id is organization-wide, so it is resolved once and reused for
    // every project (a status label is not: see the per-project loop below)
    let assignee_id = match &filter.assignee {
        Some(assignee) => Some(resolve_user_id_for_projects(api, &projects, assignee)?),
        None => None,
    };
    let mentioned_user_id = match &filter.mentioned {
        Some(mentioned) => Some(resolve_user_id_for_projects(api, &projects, mentioned)?),
        None => None,
    };
    // --mentioned-or-assignee is the union of the two filters above. The API
    // applies its filters with AND only, so it is sent as two requests whose
    // results are merged per project (see project_tasks).
    let mentioned_or_assignee_id = match &filter.mentioned_or_assignee {
        Some(user) => Some(resolve_user_id_for_projects(api, &projects, user)?),
        None => None,
    };
    let user_filters = match mentioned_or_assignee_id.as_deref() {
        Some(user_id) => vec![
            UserFilters {
                assignee_id: Some(user_id),
                mentioned_user_id: None,
            },
            UserFilters {
                assignee_id: None,
                mentioned_user_id: Some(user_id),
            },
        ],
        None => vec![UserFilters {
            assignee_id: assignee_id.as_deref(),
            mentioned_user_id: mentioned_user_id.as_deref(),
        }],
    };
    // The PROJECT column exists because an untracked task's ref is a bare UUID
    // and `task show <uuid>` needs the key. A sweep with no --project needs it
    // even if the organization happens to have one project: unlike an explicit
    // single-project listing, the user never typed that key.
    let multi = projects.len() > 1 || selection.implicit;
    let mut items: Vec<Value> = Vec::new();
    let mut skipped = 0usize;
    for project in &projects {
        let listed = project_tasks(
            api,
            project,
            filter,
            &ProjectTasksQuery {
                tracked,
                exclude_phase: &exclude_phase,
                labels: &labels,
                user_filters: &user_filters,
                strictness: if selection.implicit {
                    LabelStrictness::Lenient
                } else {
                    LabelStrictness::Strict
                },
            },
            multi,
        )
        .with_context(|| format!("project {project}"));
        match listed {
            Ok(mut project_items) => items.append(&mut project_items),
            Err(error) if is_skippable_project_error(&error, selection.implicit) => {
                skipped += 1;
                // {:#} to include the context chain, so the warning names the
                // project it dropped: "project X: unknown status ..."
                eprintln!("warning: skipped {error:#}");
            }
            Err(error) => return Err(error),
        }
    }
    // Every project failing is not "no tasks matched" -- it is a filter no
    // project can answer. Printing an empty list would read as an answer, so fail
    // instead: the warnings above carry the reasons.
    if skipped > 0 && skipped == projects.len() {
        bail!("none of the {skipped} projects could be listed (see the warnings above)");
    }
    // Each project comes back sorted, so the merged list is re-sorted on the
    // server's own key to read as one list (a single project keeps its order,
    // which is why this asks how many projects there are rather than reusing
    // `multi` -- that one is about labelling the output, not merging it)
    if projects.len() > 1 {
        sort_tasks_newest_first(&mut items);
    }

    // Only the size of the same list the command would otherwise print. It is
    // placed after the skipped-projects bail above on purpose: a caller that
    // branches on "0" must not read a failed query as "no work to do".
    if output.count {
        let count = items.len();
        if output.json {
            return print_json(&json!({ "count": count }));
        }
        println!("{count}");
        return Ok(());
    }

    if output.json {
        return print_json(&Value::Array(items));
    }
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|item| {
            let task: Task = from_value(item.clone())?;
            Ok(task_row(&task, multi))
        })
        .collect::<Result<_>>()?;
    let headers: &[&str] = if multi {
        &[
            "REF", "PROJECT", "STATUS", "PROG", "ASSIGNEE", "TITLE", "UPDATED",
        ]
    } else {
        &["REF", "STATUS", "PROG", "ASSIGNEE", "TITLE", "UPDATED"]
    };
    print_table(headers, &rows);
    Ok(())
}

/// One table row for `tasks`. With several projects merged into one list, a
/// PROJECT column is added: an untracked task has no number, so its ref is a
/// bare UUID, and `task show <uuid>` needs the project key that the ref alone
/// no longer implies.
fn task_row(task: &Task, multi: bool) -> Vec<String> {
    let updated = task
        .latest_event_at
        .as_deref()
        .unwrap_or(&task.created_at)
        .chars()
        .take(10)
        .collect::<String>();
    let mut row = vec![task.display_ref()];
    if multi {
        row.push(task.project_key.clone());
    }
    row.extend([
        task.status_label.clone(),
        format!("{}%", task.progress),
        author_name(&task.assignee),
        if task.is_blocked {
            truncate_width(&format!("[blocked] {}", task.title), 48)
        } else {
            truncate_width(&task.title, 48)
        },
        updated,
    ]);
    row
}

pub fn search(api: &Api, query: &str, limit: u32, categories: &[String], json: bool) -> Result<()> {
    let category_ids = resolve_search_categories(api, categories)?;
    let value = api.search_tasks(query, limit.clamp(1, 50), &category_ids)?;
    if json {
        return print_json(&value);
    }
    let items: Vec<SearchResult> = from_value(value)?;
    if items.is_empty() {
        println!("no tasks matched");
        return Ok(());
    }
    let rows: Vec<Vec<String>> = items.iter().map(search_row).collect();
    print_table(&["REF", "STATUS", "CATEGORY", "TITLE"], &rows);
    Ok(())
}

/// One table row for `search`. The category is shown because search spans every
/// project, where it is the quickest way to tell apart tasks with similar
/// titles. A task without one prints `-`, as in the `task show` summary line.
///
/// The name is printed in full. It is an identifier here, not prose: `search
/// --category` matches on the exact name, so a truncated cell would neither be
/// reusable nor tell apart two categories that share a long prefix. The title
/// is truncated because nothing is looked up by it (Codex review).
fn search_row(item: &SearchResult) -> Vec<String> {
    vec![
        item.display_ref(),
        item.status_label.clone(),
        item.category
            .as_ref()
            .map_or("-", |c| c.name.as_str())
            .to_string(),
        truncate_width(&item.title, 64),
    ]
}

/// Resolve the `--category` specs of an organization-wide search into ids.
///
/// Search spans every project, and a category name is only unique within one,
/// so a name is resolved to *every* category with that name across the
/// organization and the ids are OR'd. Asking for "bug" therefore means "the
/// bug category of whichever project the task is in", which is the question
/// worth asking here. A name no project defines is an error: it would
/// otherwise silently match nothing.
fn resolve_search_categories(api: &Api, specs: &[String]) -> Result<Vec<String>> {
    if specs.is_empty() {
        return Ok(Vec::new());
    }
    let mut ids: Vec<String> = Vec::new();
    let mut catalog: Option<Vec<TaskCategory>> = None;
    for spec in specs {
        let spec = spec.trim();
        if spec.is_empty() {
            bail!("empty category value (check for a stray comma)");
        }
        if Uuid::parse_str(spec).is_ok() {
            if !ids.iter().any(|id| id == spec) {
                ids.push(spec.to_string());
            }
            continue;
        }
        // One request for the whole organization, and only once a name
        // actually needs resolving.
        let catalog = match &catalog {
            Some(catalog) => catalog,
            None => catalog.insert(from_value(api.organization_task_categories()?)?),
        };
        let needle = spec.to_lowercase();
        let matched: Vec<&String> = catalog
            .iter()
            .filter(|category| category.name.to_lowercase() == needle)
            .map(|category| &category.id)
            .collect();
        if matched.is_empty() {
            bail!(
                "unknown category '{spec}' in this organization; available: {}",
                category_names(catalog).join(", ")
            );
        }
        for id in matched {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
    }
    Ok(ids)
}

/// The distinct category names of a catalog, for an error message.
fn category_names(catalog: &[TaskCategory]) -> Vec<&str> {
    let mut names: Vec<&str> = Vec::new();
    for category in catalog {
        if !names.contains(&category.name.as_str()) {
            names.push(&category.name);
        }
    }
    names
}

pub fn show(api: &Api, task_arg: &str, project: Option<&str>, json: bool) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let value = api.task_detail(&project, &task_ref)?;
    if json {
        return print_json(&value);
    }
    let task: Task = from_value(value.clone())?;
    println!("{}  {}", task.display_ref(), task.title);
    println!(
        "project:  {} / workflow: {}",
        task.project_key, task.workflow.name
    );
    println!(
        "phase:    {} / status: {} ({}) / progress: {}%",
        task.phase, task.status_label, task.status, task.progress
    );
    println!("priority: {}", task.priority_label);
    if let Some(category) = &task.category {
        println!("category: {}", category.name);
    }
    println!("assignee: {}", author_name(&task.assignee));
    println!("owner:    {}", author_name(&task.owner));
    println!("reporter: {}", author_name(&task.reporter));
    if !task.labels.is_empty() {
        println!("labels:   {}", task.labels.join(", "));
    }
    // Earliest date work may start. "start on" rather than "start", so it is not
    // read as started_at (the actual start timestamp).
    if let Some(start_available) = &task.start_available_date {
        println!("start on: {}", start_available);
    }
    if let Some(due) = &task.due_date {
        println!("due:      {}", due);
    }
    println!(
        "tracked:  {} / bot_ready: {} / events: {} / id: {}",
        task.tracked, task.bot_ready, task.event_count, task.id
    );
    if task.time_logged_minutes > 0 {
        println!("logged:   {}", format_minutes(task.time_logged_minutes));
    }
    if !task.blocked_by.is_empty() {
        println!(
            "blocked:  {}",
            if task.is_blocked {
                "yes"
            } else {
                "no (every blocker is closed)"
            }
        );
        for blocker in &task.blocked_by {
            println!("  blocked by {}", dependency_line(blocker));
        }
    }
    let blocking: Vec<DependencyRef> = match value.get("blocking") {
        Some(v) if !v.is_null() => from_value(v.clone())?,
        _ => Vec::new(),
    };
    for blocked in &blocking {
        println!("  blocking   {}", dependency_line(blocked));
    }
    for line in family_lines(&task, &value)? {
        println!("{line}");
    }
    if !task.description.is_empty() {
        println!("\n{}", task.description);
    }
    if let Some(fields) = value.get("custom_fields").and_then(|v| v.as_array()) {
        let filled: Vec<&Value> = fields.iter().filter(|f| !f["value"].is_null()).collect();
        if !filled.is_empty() {
            println!("\ncustom fields:");
            for field in filled {
                println!(
                    "  {}: {}",
                    field["name"].as_str().unwrap_or("?"),
                    field["value"]
                );
            }
        }
    }
    Ok(())
}

pub struct CreateArgs {
    pub project: String,
    pub title: Option<String>,
    pub content: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub assignee: Option<String>,
    pub owner: Option<String>,
    /// Priority label (case-insensitive) or number.
    pub priority: Option<String>,
    pub start_available_date: Option<String>,
    pub due_date: Option<String>,
    pub labels: Vec<String>,
    pub category: Option<String>,
    /// Parent task as `KEY-<number>`.
    pub parent: Option<String>,
    /// Task template name (see [`apply_template`]).
    pub template: Option<String>,
}

/// Find a task template by name, ignoring surrounding spaces and case (the same
/// matching as the web app's `?new&template=<name>`). The server keeps names
/// unique ignoring case, but more than one match is still reported rather than
/// silently picking the first.
fn find_template<'a>(templates: &'a [TaskTemplate], name: &str) -> Result<&'a TaskTemplate> {
    let needle = name.trim().to_lowercase();
    let matches: Vec<&TaskTemplate> = if needle.is_empty() {
        Vec::new()
    } else {
        templates
            .iter()
            .filter(|t| t.name.trim().to_lowercase() == needle)
            .collect()
    };
    match matches.as_slice() {
        [one] => Ok(one),
        [] => bail!(
            "unknown template '{}' in this project; available: {}",
            name.trim(),
            templates
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => bail!(
            "template name '{}' is ambiguous in this project",
            name.trim()
        ),
    }
}

/// The server's `Task.title` max_length.
const TITLE_MAX_CHARS: usize = 500;

/// Prepend `prefix` unless `title` already starts with it (also when only the
/// prefix's trailing spaces are missing, e.g. "[Bug]Login"). Returns `None`
/// when the prefixed title would exceed the server's limit (the server would
/// cut it off silently), so the caller keeps the title as given.
fn with_title_prefix(title: &str, prefix: &str) -> Option<String> {
    let trimmed = prefix.trim_end();
    if prefix.is_empty()
        || title.starts_with(prefix)
        || (!trimmed.is_empty() && title.starts_with(trimmed))
    {
        return Some(title.to_string());
    }
    if prefix.chars().count() + title.chars().count() > TITLE_MAX_CHARS {
        return None;
    }
    Some(format!("{prefix}{title}"))
}

/// The values of a new task after applying a template. Same rules as the web
/// app (`frontend/src/lib/utils/taskTemplate.ts` in cyberneura/taskshoot): the
/// name prefix and labels are added, the details and category are used only when
/// not given explicitly (explicit flags win).
struct TemplatedFields {
    title: String,
    description: Option<String>,
    labels: Vec<String>,
    /// The template's category id, used only when --category was not given.
    category_id: Option<String>,
}

fn apply_template(
    template: &TaskTemplate,
    title: &str,
    description: Option<&String>,
    labels: &[String],
    category_given: bool,
) -> TemplatedFields {
    let mut merged = labels.to_vec();
    for label in &template.labels {
        if !merged.contains(label) {
            merged.push(label.clone());
        }
    }
    let prefixed = with_title_prefix(title, &template.title_prefix);
    if prefixed.is_none() {
        eprintln!(
            "warning: the template's name prefix was not added: the title would exceed {TITLE_MAX_CHARS} characters"
        );
    }
    TemplatedFields {
        title: prefixed.unwrap_or_else(|| title.to_string()),
        description: description
            .cloned()
            .or_else(|| (!template.description.is_empty()).then(|| template.description.clone())),
        labels: merged,
        category_id: if category_given {
            None
        } else {
            template.category_id.clone().filter(|id| !id.is_empty())
        },
    }
}

pub fn create(api: &Api, args: &CreateArgs, json: bool) -> Result<()> {
    if let Some(content) = &args.content {
        if args.title.is_some() {
            bail!("--content (untracked casual task) and --title (tracked task) are mutually exclusive");
        }
        let value = api.create_task_casual(&args.project, content)?;
        if json {
            return print_json(&value);
        }
        return print_task_line(&value, "created (untracked)");
    }
    let title = args
        .title
        .as_ref()
        .context("--title is required (or use --content for an untracked casual task)")?;

    let templated = match &args.template {
        Some(name) => {
            let templates: Vec<TaskTemplate> = from_value(api.task_templates(&args.project)?)?;
            let template = find_template(&templates, name)?;
            Some(apply_template(
                template,
                title,
                args.description.as_ref(),
                &args.labels,
                args.category.is_some(),
            ))
        }
        None => None,
    };
    let title = templated
        .as_ref()
        .map_or(title.as_str(), |t| t.title.as_str());
    let description = match &templated {
        Some(t) => t.description.as_ref(),
        None => args.description.as_ref(),
    };
    let labels = templated.as_ref().map_or(&args.labels, |t| &t.labels);

    let mut body = Map::new();
    body.insert("title".to_string(), json!(title));
    if let Some(description) = description {
        body.insert("description".to_string(), json!(description));
    }
    if let Some(assignee) = &args.assignee {
        body.insert(
            "assignee_id".to_string(),
            json!(resolve_user_id(api, &args.project, assignee)?),
        );
    }
    if let Some(owner) = &args.owner {
        body.insert(
            "owner_id".to_string(),
            json!(resolve_user_id(api, &args.project, owner)?),
        );
    }
    if let Some(priority) = &args.priority {
        body.insert(
            "priority".to_string(),
            json!(resolve_priority(api, &args.project, priority)?),
        );
    }
    if let Some(start_available_date) = &args.start_available_date {
        body.insert(
            "start_available_date".to_string(),
            json!(start_available_date),
        );
    }
    if let Some(due_date) = &args.due_date {
        body.insert("due_date".to_string(), json!(due_date));
    }
    if !labels.is_empty() {
        body.insert("labels".to_string(), json!(labels));
    }
    if let Some(category) = &args.category {
        if let Some(category_id) = resolve_category_id(api, &args.project, category)? {
            body.insert("category_id".to_string(), json!(category_id));
        }
    } else if let Some(category_id) = templated.as_ref().and_then(|t| t.category_id.as_ref()) {
        // Same as the web app: a template's category that has since been
        // deactivated (or deleted) is left out rather than set on a new task.
        let categories: Vec<TaskCategory> = from_value(api.task_categories(&args.project)?)?;
        if categories.iter().any(|c| c.active && &c.id == category_id) {
            body.insert("category_id".to_string(), json!(category_id));
        } else {
            eprintln!("warning: the template's category is no longer active; created without it");
        }
    }
    if let Some(parent) = &args.parent {
        // Unlike `task update`, an empty value has no meaning here, and
        // `--parent "$UNSET"` would otherwise create a top-level task while
        // the caller believes it made a child.
        let parent_id = resolve_parent_id(api, &args.project, parent)?
            .context("--parent is empty; specify the parent as KEY-<number>")?;
        body.insert("parent_id".to_string(), json!(parent_id));
    }
    let mut value = api.create_task_full(&args.project, &Value::Object(body))?;
    // The create API's init_lifecycle resets status to the initial stage, so a
    // --status value is applied via a PATCH after creation.
    // Even if the PATCH fails, creation itself succeeded, so we do not error out
    // and only warn (erroring would create a duplicate task on retry).
    if let Some(status) = &args.status {
        let task: Task = from_value(value.clone())?;
        let follow_up = task_workflow_stages(api, &args.project, &task.workflow.id)
            .and_then(|stages| stages::resolve_status(status, &stages))
            .and_then(|status_value| {
                api.patch_task(&args.project, &task.id, &json!({ "status": status_value }))
            });
        match follow_up {
            Ok(patched) => value = patched,
            Err(error) => eprintln!(
                "warning: task {} was created but --status could not be applied: {error:#}",
                task.display_ref()
            ),
        }
    }
    if json {
        return print_json(&value);
    }
    print_task_line(&value, "created")
}

pub struct UpdateArgs {
    pub status: Option<String>,
    pub assignee: Option<String>,
    pub owner: Option<String>,
    pub progress: Option<i64>,
    pub title: Option<String>,
    pub description: Option<String>,
    /// Priority label (case-insensitive) or number.
    pub priority: Option<String>,
    pub start_available_date: Option<String>,
    pub due_date: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub labels: Option<Vec<String>>,
    pub bot_ready: Option<bool>,
    pub category: Option<String>,
    /// Parent task as `KEY-<number>`; an empty string removes the parent.
    pub parent: Option<String>,
}

pub fn update(
    api: &Api,
    task_arg: &str,
    project: Option<&str>,
    args: &UpdateArgs,
    json: bool,
) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let mut body = Map::new();
    if let Some(status) = &args.status {
        let status_value = if let Ok(v) = status.trim().parse::<i64>() {
            v
        } else {
            // Resolve the label against the stage set of the task's workflow
            let task: Task = from_value(api.task_detail(&project, &task_ref)?)?;
            let stages = task_workflow_stages(api, &project, &task.workflow.id)?;
            stages::resolve_status(status, &stages)?
        };
        body.insert("status".to_string(), json!(status_value));
    }
    if let Some(assignee) = &args.assignee {
        body.insert(
            "assignee_id".to_string(),
            json!(resolve_user_id(api, &project, assignee)?),
        );
    }
    if let Some(owner) = &args.owner {
        body.insert(
            "owner_id".to_string(),
            json!(resolve_user_id(api, &project, owner)?),
        );
    }
    if let Some(progress) = args.progress {
        body.insert("progress".to_string(), json!(progress));
    }
    if let Some(title) = &args.title {
        body.insert("title".to_string(), json!(title));
    }
    if let Some(description) = &args.description {
        body.insert("description".to_string(), json!(description));
    }
    if let Some(priority) = &args.priority {
        body.insert(
            "priority".to_string(),
            json!(resolve_priority(api, &project, priority)?),
        );
    }
    // YYYY-MM-DD. An empty string is interpreted as None (clear) by the server's _parse_date.
    if let Some(start_available_date) = &args.start_available_date {
        body.insert(
            "start_available_date".to_string(),
            json!(start_available_date),
        );
    }
    if let Some(due_date) = &args.due_date {
        body.insert("due_date".to_string(), json!(due_date));
    }
    // ISO8601 datetime. An empty string is interpreted as None (clear) by the server's _parse_datetime.
    if let Some(started_at) = &args.started_at {
        body.insert("started_at".to_string(), json!(started_at));
    }
    if let Some(completed_at) = &args.completed_at {
        body.insert("completed_at".to_string(), json!(completed_at));
    }
    if let Some(labels) = &args.labels {
        body.insert("labels".to_string(), json!(labels));
    }
    if let Some(bot_ready) = args.bot_ready {
        body.insert("bot_ready".to_string(), json!(bot_ready));
    }
    // An empty string is sent as null (clears the category).
    if let Some(category) = &args.category {
        body.insert(
            "category_id".to_string(),
            json!(resolve_category_id(api, &project, category)?),
        );
    }
    // An empty string is sent as null (removes the parent).
    if let Some(parent) = &args.parent {
        body.insert(
            "parent_id".to_string(),
            json!(resolve_parent_id(api, &project, parent)?),
        );
    }
    if body.is_empty() {
        bail!("nothing to update; pass at least one field option (see --help)");
    }
    let value = api.patch_task(&project, &task_ref, &Value::Object(body))?;
    if json {
        return print_json(&value);
    }
    print_task_line(&value, "updated")
}

pub fn claim(
    api: &Api,
    task_arg: &str,
    project: Option<&str>,
    status_override: Option<&str>,
    if_unassigned: bool,
    json: bool,
) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let task: Task = from_value(api.task_detail(&project, &task_ref)?)?;
    let stages = task_workflow_stages(api, &project, &task.workflow.id)?;
    let status = stages::claim_stage(&stages, status_override)?;
    // Via the atomic claim endpoint. With if_unassigned, if the task is already
    // assigned to another user the server returns 409 (avoids autonomous-agent races).
    let value = api.claim_task(&project, &task_ref, status, if_unassigned)?;
    if json {
        return print_json(&value);
    }
    print_task_line(&value, "claimed")
}

pub fn complete(
    api: &Api,
    task_arg: &str,
    project: Option<&str>,
    comment: Option<&str>,
    json: bool,
) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let task: Task = from_value(api.task_detail(&project, &task_ref)?)?;
    let stages = task_workflow_stages(api, &project, &task.workflow.id)?;
    let terminal = stages::terminal_stage(&stages)?;
    // PATCH the status first, then comment on success (prevents leaving only a
    // completion comment when the PATCH fails). A failed comment post is only
    // warned (completion itself succeeded; erroring out would double the
    // completion operation on retry).
    let value = api.patch_task(&project, &task_ref, &json!({ "status": terminal.value }))?;
    if let Some(comment) = comment {
        if let Err(error) = api.post_comment(&project, &task_ref, comment) {
            eprintln!("warning: task was completed but posting the comment failed: {error:#}");
        }
    }
    if json {
        return print_json(&value);
    }
    // Changing to the terminal stage moves phase=acceptance (検収) if an acceptance flow exists
    print_task_line(&value, "completed")
}

pub fn comment(
    api: &Api,
    task_arg: &str,
    project: Option<&str>,
    message: &str,
    files: &[PathBuf],
    json: bool,
) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    if message.trim().is_empty() && files.is_empty() {
        bail!("comment message is empty (and no --file given)");
    }
    let value = if files.is_empty() {
        api.post_comment(&project, &task_ref, message)?
    } else {
        api.post_comment_with_files(&project, &task_ref, message, files)?
    };
    if json {
        return print_json(&value);
    }
    println!("commented on {task_arg}");
    Ok(())
}

/// "1h 30m" / "1h" / "45m". The total is shown in the same form as the web UI.
fn format_minutes(total: u64) -> String {
    let (hours, minutes) = (total / 60, total % 60);
    match (hours, minutes) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

fn log_time_body(minutes: u32, date: Option<&str>, note: Option<&str>) -> Value {
    let mut body = json!({ "minutes": minutes });
    if let Some(date) = date {
        body["date"] = json!(date);
    }
    if let Some(note) = note {
        body["note"] = json!(note);
    }
    body
}

pub fn log_time(
    api: &Api,
    task_arg: &str,
    project: Option<&str>,
    minutes: u32,
    date: Option<&str>,
    note: Option<&str>,
    json: bool,
) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let value = api.log_time(&project, &task_ref, &log_time_body(minutes, date, note))?;
    if json {
        return print_json(&value);
    }
    println!(
        "logged {} on {task_arg} ({})",
        format_minutes(u64::from(minutes)),
        value["date"].as_str().unwrap_or("?"),
    );
    Ok(())
}

pub fn events(api: &Api, task_arg: &str, project: Option<&str>, json: bool) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let value = api.events(&project, &task_ref)?;
    if json {
        return print_json(&value);
    }
    let items: Vec<TaskEvent> = from_value(value)?;
    for event in &items {
        let time: String = event.created_at.chars().take(19).collect();
        // The id is printed because `task reaction add/remove` takes it.
        println!(
            "[{}] {} ({}) {}",
            time.replace('T', " "),
            author_name(&event.author),
            event.event_type,
            event.id
        );
        for line in event.content.lines() {
            println!("  {line}");
        }
        // time_log events keep the amount in metadata; content is only the note.
        if event.event_type == "time_log" {
            println!(
                "  logged {} on {}",
                format_minutes(event.metadata["minutes"].as_u64().unwrap_or(0)),
                event.metadata["date"].as_str().unwrap_or("?"),
            );
        }
        // For events like field_change, content is empty and the diff is in metadata.changes
        if let Some(changes) = event.metadata.get("changes").and_then(|c| c.as_array()) {
            for change in changes {
                println!(
                    "  {}: {} → {}",
                    change["field"].as_str().unwrap_or("?"),
                    format_change_value(&change["from"]),
                    format_change_value(&change["to"]),
                );
            }
        }
        for attachment in &event.attachments {
            // The id is printed because `task attachments --id` takes it.
            println!(
                "  attachment: {} ({} bytes) {}",
                attachment.filename, attachment.file_size, attachment.id
            );
        }
        if !event.reactions.is_empty() {
            let chips: Vec<String> = event
                .reactions
                .iter()
                .map(|r| {
                    // A shortcode the server no longer knows comes back with an
                    // empty character; show the raw shortcode instead of nothing.
                    let face = if r.character.is_empty() {
                        format!(":{}:", r.emoji)
                    } else {
                        r.character.clone()
                    };
                    let mine = if r.reacted { "*" } else { "" };
                    format!("{face} {}{mine} (:{}:)", r.count, r.emoji)
                })
                .collect();
            println!("  reactions: {}", chips.join("  "));
        }
        println!();
    }
    Ok(())
}

/// One attachment together with the message it was posted in.
struct ThreadAttachment {
    event_id: String,
    created_at: String,
    author: String,
    attachment: crate::models::Attachment,
}

fn thread_attachments(events: Vec<TaskEvent>) -> Vec<ThreadAttachment> {
    events
        .into_iter()
        .flat_map(|event| {
            let author = author_name(&event.author);
            let event_id = event.id;
            let created_at = event.created_at;
            event
                .attachments
                .into_iter()
                .map(move |attachment| ThreadAttachment {
                    event_id: event_id.clone(),
                    created_at: created_at.clone(),
                    author: author.clone(),
                    attachment,
                })
        })
        .collect()
}

/// A file name that is safe to join onto the output directory: the server
/// hands back whatever name the uploader's browser sent, which may carry path
/// separators or `..`.
fn safe_file_name(attachment_id: &str, filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned = sanitize_path_component(base);
    let cleaned = cleaned.trim().trim_start_matches('.');
    // The id prefix keeps two uploads named `image.png` apart. Most file
    // systems cap a name at 255 bytes, and a UUID plus a long Japanese name
    // can pass that, so the name is cut on a char boundary, keeping the
    // extension (readers pick the decoder from it).
    const MAX_NAME_BYTES: usize = 200;
    let name = if cleaned.is_empty() { "file" } else { cleaned };
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 && name.len() - dot <= 16 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    let budget = MAX_NAME_BYTES.saturating_sub(ext.len());
    let mut cut = stem.len().min(budget);
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{attachment_id}-{}{ext}", &stem[..cut])
}

fn sanitize_path_component(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// The temp dir rather than the cwd: agents run in sandboxes where the temp
/// dir is the place they are sure to be allowed to write. On Linux that is the
/// world-writable `/tmp`, where another user could pre-create the directory
/// and plant symlinks or swap in files the agent then reads. So the root is
/// per-user, created 0700, and refused unless it is a real directory owned by
/// us that nobody else can enter.
fn private_attachment_root(temp_dir: &std::path::Path) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        // SAFETY: geteuid has no preconditions and cannot fail.
        let uid = unsafe { libc::geteuid() };
        let root = temp_dir.join(format!("taskshoot-attachments-{uid}"));
        match std::fs::DirBuilder::new().mode(0o700).create(&root) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => {
                return Err(err).with_context(|| format!("cannot create {}", root.display()))
            }
        }
        let meta = std::fs::symlink_metadata(&root)
            .with_context(|| format!("cannot stat {}", root.display()))?;
        if !meta.file_type().is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
            bail!(
                "{} is not a private directory owned by you (uid {uid}, mode 0700); \
                 remove it or pass --out-dir",
                root.display()
            );
        }
        Ok(root)
    }
    #[cfg(not(unix))]
    {
        // Windows' temp dir is under the user profile, not shared.
        Ok(temp_dir.join("taskshoot-attachments"))
    }
}

fn create_private_dir_all(dir: &std::path::Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .with_context(|| format!("cannot create {}", dir.display()))
}

/// O_EXCL, so an existing file or symlink at the path is never written through.
fn create_new_private_file(path: &std::path::Path) -> Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .with_context(|| format!("cannot create {}", path.display()))
}

pub fn attachments(
    api: &Api,
    task_arg: &str,
    project: Option<&str>,
    download: bool,
    ids: &[String],
    out_dir: Option<&std::path::Path>,
    json: bool,
) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let events: Vec<TaskEvent> = from_value(api.events(&project, &task_ref)?)?;
    let mut items = thread_attachments(events);
    if !ids.is_empty() {
        for id in ids {
            if !items.iter().any(|item| &item.attachment.id == id) {
                bail!("attachment {id} is not in the thread of {task_arg}");
            }
        }
        items.retain(|item| ids.contains(&item.attachment.id));
    }

    let mut saved: Vec<Option<PathBuf>> = vec![None; items.len()];
    if download && !items.is_empty() {
        let dir = match out_dir {
            Some(dir) => PathBuf::from(dir),
            None => private_attachment_root(&std::env::temp_dir())?
                .join(sanitize_path_component(&format!("{project}-{task_ref}"))),
        };
        create_private_dir_all(&dir)?;
        for (item, slot) in items.iter().zip(saved.iter_mut()) {
            let id = &item.attachment.id;
            if Uuid::parse_str(id).is_err() {
                bail!(
                    "attachment {} has no usable id (the server is too old to download from)",
                    item.attachment.filename
                );
            }
            let path = dir.join(safe_file_name(id, &item.attachment.filename));
            // Written beside the target and renamed, so an interrupted
            // download never leaves a truncated file under the real name.
            // The pid keeps two agents fetching the same attachment at once
            // (the agent loop and the mention responder run as one user) from
            // deleting or publishing each other's half-written file.
            let mut partial = path.clone().into_os_string();
            partial.push(format!(".{}.part", std::process::id()));
            let partial = PathBuf::from(partial);
            // Only a crashed earlier process with this same pid can have left
            // this name; removing a symlink removes the link, not its target.
            let _ = std::fs::remove_file(&partial);
            let mut file = create_new_private_file(&partial)?;
            let result = api.download_attachment(&project, &task_ref, id, &mut file);
            drop(file);
            if let Err(err) = result {
                let _ = std::fs::remove_file(&partial);
                return Err(err.context(format!("failed to download {}", item.attachment.filename)));
            }
            std::fs::rename(&partial, &path)
                .with_context(|| format!("cannot move into {}", path.display()))?;
            *slot = Some(path);
        }
    }

    if json {
        let rows: Vec<Value> = items
            .iter()
            .zip(&saved)
            .map(|(item, path)| {
                let mut row = json!({
                    "id": item.attachment.id,
                    "filename": item.attachment.filename,
                    "content_type": item.attachment.content_type,
                    "file_size": item.attachment.file_size,
                    "event_id": item.event_id,
                    "created_at": item.created_at,
                    "author": item.author,
                });
                if let Some(path) = path {
                    row["path"] = json!(path.display().to_string());
                }
                row
            })
            .collect();
        return print_json(&Value::Array(rows));
    }
    if items.is_empty() {
        println!("No attachments.");
        return Ok(());
    }
    if download {
        for path in saved.iter().flatten() {
            println!("{}", path.display());
        }
        return Ok(());
    }
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|item| {
            let time: String = item.created_at.chars().take(19).collect();
            vec![
                item.attachment.id.clone(),
                truncate_width(&item.attachment.filename, 40),
                item.attachment.content_type.clone(),
                item.attachment.file_size.to_string(),
                time.replace('T', " "),
                item.author.clone(),
            ]
        })
        .collect();
    print_table(
        &["ID", "FILENAME", "TYPE", "BYTES", "POSTED", "AUTHOR"],
        &rows,
    );
    Ok(())
}

pub fn add_reaction(
    api: &Api,
    task_arg: &str,
    project: Option<&str>,
    event_id: &str,
    emoji: &str,
    json: bool,
) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let value = api.add_reaction(&project, &task_ref, event_id, emoji)?;
    if json {
        return print_json(&value);
    }
    println!("reacted :{emoji}: on {event_id}");
    Ok(())
}

pub fn remove_reaction(
    api: &Api,
    task_arg: &str,
    project: Option<&str>,
    event_id: &str,
    emoji: &str,
    json: bool,
) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let value = api.remove_reaction(&project, &task_ref, event_id, emoji)?;
    if json {
        return print_json(&value);
    }
    println!("removed :{emoji}: from {event_id}");
    Ok(())
}

pub fn reaction_emojis(api: &Api, json: bool) -> Result<()> {
    let value = api.reaction_emojis()?;
    if json {
        return print_json(&value);
    }
    let items: Vec<ReactionEmoji> = from_value(value)?;
    for item in &items {
        println!("{}\t:{}:", item.character, item.emoji);
    }
    Ok(())
}

pub fn track(api: &Api, task_arg: &str, project: Option<&str>, json: bool) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let value = api.track(&project, &task_ref)?;
    if json {
        return print_json(&value);
    }
    print_task_line(&value, "tracked")
}

pub fn cancel(
    api: &Api,
    task_arg: &str,
    project: Option<&str>,
    reason: &str,
    json: bool,
) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let value = api.cancel(&project, &task_ref, reason)?;
    if json {
        return print_json(&value);
    }
    print_task_line(&value, "cancelled")
}

fn dependency_line(dep: &DependencyRef) -> String {
    format!(
        "{} [{}] {}",
        dep.display_ref(),
        if dep.closed { "closed" } else { "open" },
        dep.title
    )
}

/// The `parent` / `child` lines of `task show`, in the shape of the
/// `blocked by` lines. `children` is only in the detail payload, so it is read
/// from the raw value rather than being a `Task` field.
fn family_lines(task: &Task, detail: &Value) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    if let Some(parent) = &task.parent {
        lines.push(format!("  parent     {}", relative_line(parent)));
    }
    let children: Vec<TaskRelative> = match detail.get("children") {
        Some(v) if !v.is_null() => from_value(v.clone())?,
        _ => Vec::new(),
    };
    for child in &children {
        lines.push(format!("  child      {}", relative_line(child)));
    }
    Ok(lines)
}

fn relative_line(task: &TaskRelative) -> String {
    format!(
        "{} [{}] {}",
        task.display_ref(),
        task.status_label,
        task.title
    )
}

/// Validate a `--parent` value against the project of the task being created
/// or updated, without touching the API. `Ok(None)` = the empty string
/// (`task update`: remove the parent), `Ok(Some(number))` = the parent's
/// task number.
///
/// The server only accepts a tracked task of the same project, so both are
/// rejected here: an untracked task has no `KEY-N`, and a reference into
/// another project would otherwise come back as the less specific "parent
/// task not found in this project".
fn parent_number(project: &str, spec: &str) -> Result<Option<u64>> {
    // Only the exact empty string means "no parent". A blank value is most
    // likely a mistake, and falls through to the invalid-reference error
    // instead of silently removing the parent.
    if spec.is_empty() {
        return Ok(None);
    }
    match parse_task_ref(spec)? {
        TaskRef::Slug {
            project_key,
            number,
        } => {
            if project_key != project {
                bail!(
                    "--parent {project_key}-{number} is in another project: the parent must be a task of {project}"
                );
            }
            Ok(Some(number))
        }
        TaskRef::Uuid(_) => {
            bail!("--parent must be a KEY-<number> reference: only a tracked task can be a parent")
        }
    }
}

/// Resolve a `--parent` value into the parent's task id (the API takes
/// `parent_id`, a UUID). `Ok(None)` = empty. The remaining rules (one level
/// only, not its own parent) are checked by the server, whose message is
/// printed as is.
fn resolve_parent_id(api: &Api, project: &str, spec: &str) -> Result<Option<String>> {
    let Some(number) = parent_number(project, spec)? else {
        return Ok(None);
    };
    let value = api
        .task_detail(project, &number.to_string())
        .with_context(|| format!("could not look up the parent task {project}-{number}"))?;
    let parent: Task = from_value(value)?;
    Ok(Some(parent.id))
}

/// `block` / `unblock`: the blocker is always sent as `KEY-N`, since the
/// server resolves it across the organization and an untracked task (UUID)
/// cannot be part of a relation.
fn blocker_slug(blocker: &str) -> Result<String> {
    match parse_task_ref(blocker)? {
        TaskRef::Slug {
            project_key,
            number,
        } => Ok(format!("{project_key}-{number}")),
        TaskRef::Uuid(_) => {
            bail!(
                "--by must be a KEY-<number> reference: untracked tasks cannot block or be blocked"
            )
        }
    }
}

pub fn block(
    api: &Api,
    task_arg: &str,
    project: Option<&str>,
    blocker: &str,
    json: bool,
) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let value = api.add_blocker(&project, &task_ref, &blocker_slug(blocker)?)?;
    if json {
        return print_json(&value);
    }
    print_blocked_state(&value, "blocked")
}

pub fn unblock(
    api: &Api,
    task_arg: &str,
    project: Option<&str>,
    blocker: &str,
    json: bool,
) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let value = api.remove_blocker(&project, &task_ref, &blocker_slug(blocker)?)?;
    if json {
        return print_json(&value);
    }
    print_blocked_state(&value, "unblocked")
}

fn print_blocked_state(value: &Value, verb: &str) -> Result<()> {
    let task: Task = from_value(value.clone())?;
    let blockers: Vec<String> = task
        .blocked_by
        .iter()
        .map(|b| {
            format!(
                "{}{}",
                b.display_ref(),
                if b.closed { " (closed)" } else { "" }
            )
        })
        .collect();
    println!(
        "{verb} {}: is_blocked: {} / blocked by: {}",
        task.display_ref(),
        task.is_blocked,
        if blockers.is_empty() {
            "-".to_string()
        } else {
            blockers.join(", ")
        }
    );
    Ok(())
}

pub fn resume(api: &Api, task_arg: &str, project: Option<&str>, json: bool) -> Result<()> {
    let (project, task_ref) = resolve_target(task_arg, project)?;
    let value = api.resume(&project, &task_ref)?;
    if json {
        return print_json(&value);
    }
    print_task_line(&value, "resumed")
}

/// Arguments for [`activity`]. Grouped into a struct because the handler takes
/// more than the ~5 positional parameters the other commands use.
pub struct ActivityArgs<'a> {
    pub task: &'a str,
    pub project: Option<&'a str>,
    pub set: bool,
    pub clear: bool,
    pub text: Option<&'a str>,
    pub text_ja: Option<&'a str>,
    pub ttl: Option<u32>,
}

/// Build the PUT body for the activity endpoint.
///
/// Both fields are optional server-side: omitting `text` means "the default
/// typing indicator" (the wording is chosen by each client in its own
/// language), and omitting `ttl_seconds` uses the server default.
/// `--text` / `--text-ja` fill in for each other so a single flag is enough.
fn activity_body(args: &ActivityArgs<'_>) -> Value {
    let mut body = serde_json::Map::new();
    if args.text.is_some() || args.text_ja.is_some() {
        let en = args.text.or(args.text_ja);
        let ja = args.text_ja.or(args.text);
        let mut text = serde_json::Map::new();
        if let Some(en) = en {
            text.insert("en".into(), Value::String(en.to_string()));
        }
        if let Some(ja) = ja {
            text.insert("ja".into(), Value::String(ja.to_string()));
        }
        body.insert("text".into(), Value::Object(text));
    }
    if let Some(ttl) = args.ttl {
        body.insert("ttl_seconds".into(), Value::Number(ttl.into()));
    }
    Value::Object(body)
}

pub fn activity(api: &Api, args: ActivityArgs<'_>, json: bool) -> Result<()> {
    let (project, task_ref) = resolve_target(args.task, args.project)?;

    if args.clear {
        api.clear_activity(&project, &task_ref)?;
        if json {
            return print_json(&json!({ "cleared": true }));
        }
        println!("activity cleared");
        return Ok(());
    }

    // Any of the content options implies --set, so `--text "..."` alone works.
    if args.set || args.text.is_some() || args.text_ja.is_some() || args.ttl.is_some() {
        let value = api.set_activity(&project, &task_ref, &activity_body(&args))?;
        if json {
            return print_json(&value);
        }
        println!("activity set (expires at {})", activity_expiry(&value)?);
        return Ok(());
    }

    let value = api.activities(&project, &task_ref)?;
    if json {
        return print_json(&value);
    }
    print_activities(&value)
}

/// `expires_at` is required in the response schema, so a missing one means the
/// API changed shape. Surface that instead of printing a plausible-looking
/// success line.
fn activity_expiry(value: &Value) -> Result<&str> {
    value
        .get("expires_at")
        .and_then(Value::as_str)
        .context("unexpected API response: activity has no expires_at")
}

/// Human-readable listing. Text is shown as-is; an entry without text is the
/// default typing indicator, so we spell that out rather than printing nothing.
fn print_activities(value: &Value) -> Result<()> {
    // Treating a malformed response as "empty" would report an API change as a
    // normal, quiet result.
    let activities = value
        .get("activities")
        .and_then(Value::as_array)
        .context("unexpected API response: no activities array")?;
    if activities.is_empty() {
        println!("no activity");
        return Ok(());
    }
    for activity in activities {
        let who = activity
            .get("user")
            .and_then(|user| {
                user.get("handle_name")
                    .and_then(Value::as_str)
                    .filter(|handle| !handle.is_empty())
                    .or_else(|| user.get("display_name").and_then(Value::as_str))
            })
            .unwrap_or("(unknown)");
        let text = activity
            .get("text")
            .and_then(|text| {
                text.get("en")
                    .and_then(Value::as_str)
                    .or_else(|| text.get("ja").and_then(Value::as_str))
            })
            .unwrap_or("typing…");
        println!("{who}: {text} (until {})", activity_expiry(activity)?);
    }
    Ok(())
}

pub fn notifications_list(
    api: &Api,
    limit: u32,
    unread_only: bool,
    types: &[String],
    before: Option<&str>,
    json: bool,
) -> Result<()> {
    let value = api.notifications(limit.clamp(1, 100), unread_only, types, before)?;
    if json {
        return print_json(&value);
    }
    let list: NotificationList = from_value(value)?;
    println!("unread: {}", list.unread_count);
    if list.items.is_empty() {
        println!("no notifications");
        return Ok(());
    }
    let rows: Vec<Vec<String>> = list
        .items
        .iter()
        .map(|n| {
            let when: String = n.created_at.chars().take(10).collect();
            vec![
                n.id.clone(),
                if n.read {
                    String::new()
                } else {
                    "*".to_string()
                },
                n.notification_type.clone(),
                n.task_ref(),
                truncate_width(&n.body, 60),
                when,
            ]
        })
        .collect();
    print_table(&["ID", "NEW", "TYPE", "TASK", "BODY", "WHEN"], &rows);
    Ok(())
}

pub fn notifications_read(api: &Api, ids: &[String], all: bool, json: bool) -> Result<()> {
    if !all && ids.is_empty() {
        bail!("pass notification ids to mark read, or --all");
    }
    let value = api.mark_notifications_read(ids, all)?;
    if json {
        return print_json(&value);
    }
    let unread = value
        .get("unread_count")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    println!("marked as read; unread now: {unread}");
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn parent_number_takes_a_reference_in_the_same_project() {
        assert_eq!(parent_number("DEV", "DEV-12").unwrap(), Some(12));
        assert_eq!(parent_number("MY-PROJ", "MY-PROJ-3").unwrap(), Some(3));
    }

    #[test]
    fn parent_number_treats_only_the_empty_string_as_no_parent() {
        assert_eq!(parent_number("DEV", "").unwrap(), None);
        // A blank value is a mistake, not a request to remove the parent
        assert!(parent_number("DEV", "  ").is_err());
    }

    #[test]
    fn parent_number_rejects_another_project_and_untracked_tasks() {
        let other = parent_number("DEV", "OPS-3").unwrap_err().to_string();
        assert!(other.contains("OPS-3") && other.contains("DEV"), "{other}");
        let uuid = parent_number("DEV", "019f4f88-f1a2-7f3e-919a-42468383f95a")
            .unwrap_err()
            .to_string();
        assert!(uuid.contains("KEY-<number>"), "{uuid}");
        assert!(parent_number("DEV", "twelve").is_err());
    }

    #[test]
    fn task_payload_parent_is_optional_and_family_lines_are_formatted() {
        let mut payload = json!({
            "id": "019f4f88-f1a2-7f3e-919a-42468383f95a",
            "project_key": "DEV",
            "number": 13,
            "title": "child",
            "workflow": { "id": null, "name": "Default" },
            "phase": "in_progress",
            "status": 10,
            "status_label": "Draft",
            "assignee": null,
            "owner": null,
            "reporter": null,
            "tracked": true,
            "created_at": "2026-11-30T00:00:00+00:00",
        });
        // A server older than the parent / child API sends no `parent` key
        let task: Task = from_value(payload.clone()).unwrap();
        assert!(task.parent.is_none());
        assert!(family_lines(&task, &payload).unwrap().is_empty());

        payload["parent"] = json!({
            "id": "019f4f88-f1a2-7f3e-919a-424683830000",
            "project_key": "DEV",
            "number": 12,
            "title": "parent",
            "phase": "in_progress",
            "status": 40,
            "status_label": "In progress",
            "latest_event_at": null,
        });
        let task: Task = from_value(payload.clone()).unwrap();
        assert_eq!(
            family_lines(&task, &payload).unwrap(),
            ["  parent     DEV-12 [In progress] parent"]
        );

        // The detail of a parent lists its children (a parent has no parent)
        payload["parent"] = Value::Null;
        payload["children"] = json!([
            { "id": "a", "project_key": "DEV", "number": 14, "title": "one", "status_label": "Draft" },
            { "id": "b", "project_key": "DEV", "number": 15, "title": "two", "status_label": "Done" },
        ]);
        let task: Task = from_value(payload.clone()).unwrap();
        assert_eq!(
            family_lines(&task, &payload).unwrap(),
            [
                "  child      DEV-14 [Draft] one",
                "  child      DEV-15 [Done] two"
            ]
        );
    }

    #[test]
    fn normalize_labels_trims_and_dedupes() {
        let inputs = vec![
            " frontend ".to_string(),
            "design".to_string(),
            "frontend".to_string(),
        ];
        assert_eq!(
            normalize_labels(&inputs).unwrap(),
            vec!["frontend", "design"]
        );
        assert!(normalize_labels(&[]).unwrap().is_empty());
    }

    #[test]
    fn normalize_labels_rejects_an_empty_value() {
        // A stray comma must not silently turn the filter off
        let inputs = vec!["frontend".to_string(), " ".to_string()];
        assert!(normalize_labels(&inputs).is_err());
    }

    #[test]
    fn task_has_any_label_is_an_exact_or_match() {
        let labels = vec!["frontend".to_string(), "design".to_string()];
        assert!(task_has_any_label(
            &json!({"labels": ["backend", "design"]}),
            &labels
        ));
        assert!(!task_has_any_label(&json!({"labels": ["front"]}), &labels));
        assert!(!task_has_any_label(&json!({"labels": []}), &labels));
        // Stored values are not trimmed (same as the server)
        assert!(!task_has_any_label(
            &json!({"labels": [" design "]}),
            &labels
        ));
        // An older server or a payload without the field matches nothing
        assert!(!task_has_any_label(&json!({}), &labels));
    }

    #[test]
    fn format_minutes_matches_the_web_ui() {
        assert_eq!(format_minutes(0), "0m");
        assert_eq!(format_minutes(45), "45m");
        assert_eq!(format_minutes(60), "1h");
        assert_eq!(format_minutes(90), "1h 30m");
    }

    #[test]
    fn log_time_body_only_sends_what_was_given() {
        assert_eq!(
            log_time_body(90, None, None),
            serde_json::json!({ "minutes": 90 })
        );
        assert_eq!(
            log_time_body(5, Some("2026-11-01"), Some("note")),
            serde_json::json!({ "minutes": 5, "date": "2026-11-01", "note": "note" })
        );
    }

    fn priority(value: i64, label: &str, active: bool) -> PriorityOption {
        PriorityOption {
            value,
            label: label.to_string(),
            active,
        }
    }

    fn default_priorities() -> Vec<PriorityOption> {
        vec![
            priority(10, "High", true),
            priority(20, "Medium", true),
            priority(30, "Low", true),
        ]
    }

    #[test]
    fn match_priority_resolves_labels_case_insensitively() {
        let options = default_priorities();
        assert_eq!(match_priority("High", &options).unwrap(), 10);
        assert_eq!(match_priority("high", &options).unwrap(), 10);
        assert_eq!(match_priority(" LOW ", &options).unwrap(), 30);
    }

    #[test]
    fn match_priority_lists_choices_for_unknown_labels() {
        let mut options = default_priorities();
        options.push(priority(5, "Retired", false));
        let err = match_priority("urgent", &options).unwrap_err().to_string();
        assert!(err.contains("unknown priority 'urgent'"), "{err}");
        assert!(err.contains("High (10), Medium (20), Low (30)"), "{err}");
        assert!(err.ends_with("Low (30), Retired (5, inactive)"), "{err}");
    }

    #[test]
    fn match_priority_prefers_active_options() {
        let options = vec![priority(10, "High", false), priority(15, "High", true)];
        assert_eq!(match_priority("high", &options).unwrap(), 15);
        // An inactive label still resolves when no active option has it.
        let options = vec![priority(10, "High", false), priority(20, "Medium", true)];
        assert_eq!(match_priority("high", &options).unwrap(), 10);
    }

    #[test]
    fn match_priority_rejects_ambiguous_and_empty_labels() {
        let options = vec![priority(10, "High", true), priority(11, "high", true)];
        assert!(match_priority("High", &options)
            .unwrap_err()
            .to_string()
            .contains("ambiguous"));
        assert!(match_priority("  ", &default_priorities()).is_err());
    }
    use super::*;

    fn template(
        prefix: &str,
        description: &str,
        category: Option<&str>,
        labels: &[&str],
    ) -> TaskTemplate {
        TaskTemplate {
            name: "Bug report".to_string(),
            title_prefix: prefix.to_string(),
            description: description.to_string(),
            category_id: category.map(str::to_string),
            labels: labels.iter().map(|l| l.to_string()).collect(),
        }
    }

    #[test]
    fn find_template_ignores_case_and_spaces() {
        let templates = vec![template("", "", None, &[])];
        assert!(find_template(&templates, "  bug REPORT ").is_ok());
        assert!(find_template(&templates, "Feature")
            .unwrap_err()
            .to_string()
            .contains("available: Bug report"));
        assert!(find_template(&templates, "  ").is_err());
        let mut twice = templates.clone();
        twice.push(template("", "", None, &[]));
        twice[1].name = "bug report".to_string();
        assert!(find_template(&twice, "Bug Report")
            .unwrap_err()
            .to_string()
            .contains("ambiguous"));
    }

    #[test]
    fn with_title_prefix_adds_the_prefix_once() {
        let p = |t: &str, x: &str| with_title_prefix(t, x).unwrap();
        assert_eq!(p("Login fails", "[Bug] "), "[Bug] Login fails");
        assert_eq!(p("[Bug] Login fails", "[Bug] "), "[Bug] Login fails");
        assert_eq!(p("[Bug]Login", "[Bug] "), "[Bug]Login");
        assert_eq!(p("x", ""), "x");
    }

    #[test]
    fn with_title_prefix_refuses_to_exceed_the_limit() {
        let long = "x".repeat(TITLE_MAX_CHARS - 3);
        assert_eq!(with_title_prefix(&long, "[Bug] "), None);
        let fits = "x".repeat(TITLE_MAX_CHARS - 6);
        assert_eq!(
            with_title_prefix(&fits, "[Bug] ").map(|t| t.chars().count()),
            Some(TITLE_MAX_CHARS)
        );
    }

    #[test]
    fn apply_template_fills_what_was_not_given() {
        let t = template("[Bug] ", "## Steps", Some("cat-1"), &["bug", "triage"]);
        let out = apply_template(
            &t,
            "Login fails",
            None,
            &["mine".to_string(), "bug".to_string()],
            false,
        );
        assert_eq!(out.title, "[Bug] Login fails");
        assert_eq!(out.description.as_deref(), Some("## Steps"));
        assert_eq!(out.labels, vec!["mine", "bug", "triage"]);
        assert_eq!(out.category_id.as_deref(), Some("cat-1"));
    }

    #[test]
    fn apply_template_lets_explicit_flags_win() {
        let t = template("", "## Steps", Some("cat-1"), &[]);
        let given = "explicit".to_string();
        let out = apply_template(&t, "T", Some(&given), &[], true);
        assert_eq!(out.description.as_deref(), Some("explicit"));
        assert_eq!(out.category_id, None);
    }

    #[test]
    fn apply_template_leaves_empty_template_fields_out() {
        let t = template("", "", Some(""), &[]);
        let out = apply_template(&t, "T", None, &[], false);
        assert_eq!(out.description, None);
        assert_eq!(out.category_id, None);
    }

    #[cfg(unix)]
    fn scratch_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("taskshoot-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    fn root_name() -> String {
        format!("taskshoot-attachments-{}", unsafe { libc::geteuid() })
    }

    #[cfg(unix)]
    #[test]
    fn private_root_is_created_owner_only() {
        use std::os::unix::fs::MetadataExt;
        // Arrange
        let base = scratch_dir("fresh");
        // Act
        let root = private_attachment_root(&base).unwrap();
        // Assert
        assert_eq!(std::fs::metadata(&root).unwrap().mode() & 0o777, 0o700);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn private_root_refuses_a_shared_directory() {
        use std::os::unix::fs::PermissionsExt;
        // Arrange: someone left it world-writable (or pre-created it so)
        let base = scratch_dir("shared");
        let planted = base.join(root_name());
        std::fs::create_dir(&planted).unwrap();
        std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o777)).unwrap();
        // Act
        let result = private_attachment_root(&base);
        // Assert
        assert!(result.is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn private_root_refuses_a_symlink() {
        // Arrange: a 0700 dir elsewhere, reached through a planted link
        let base = scratch_dir("link");
        let elsewhere = base.join("elsewhere");
        create_private_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, base.join(root_name())).unwrap();
        // Act
        let result = private_attachment_root(&base);
        // Assert
        assert!(result.is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn new_private_file_does_not_write_through_a_symlink() {
        // Arrange
        let base = scratch_dir("part");
        let victim = base.join("victim");
        std::fs::write(&victim, "keep").unwrap();
        let part = base.join("x.part");
        std::os::unix::fs::symlink(&victim, &part).unwrap();
        // Act
        let result = create_new_private_file(&part);
        // Assert
        assert!(result.is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn safe_file_name_strips_path_parts() {
        // Arrange
        let id = "01a1d8cd-8cd8-7018-a905-6c6f016dd93f";
        // Act / Assert
        assert_eq!(safe_file_name(id, "image.png"), format!("{id}-image.png"));
        assert_eq!(
            safe_file_name(id, "../../etc/passwd"),
            format!("{id}-passwd")
        );
        assert_eq!(safe_file_name(id, "a\\b\\c.txt"), format!("{id}-c.txt"));
        assert_eq!(safe_file_name(id, ".."), format!("{id}-file"));
        assert_eq!(safe_file_name(id, ""), format!("{id}-file"));
        assert_eq!(safe_file_name(id, "a:b?.jpg"), format!("{id}-a_b_.jpg"));
    }

    #[test]
    fn safe_file_name_caps_length_and_keeps_extension() {
        // Arrange
        let long = format!("{}.jpg", "日".repeat(200));
        // Act
        let name = safe_file_name("id", &long);
        // Assert
        assert!(name.len() <= 255, "{} bytes", name.len());
        assert!(name.ends_with(".jpg"));
        assert!(name.starts_with("id-日"));
    }

    fn search_result(category: Option<&str>) -> SearchResult {
        from_value(json!({
            "id": "019f5463-06e7-7362-8fc4-3289ee74b546",
            "project_key": "DEV",
            "number": 12,
            "title": "deploy pipeline broken",
            "status_label": "In progress",
            "category": category.map(|name| json!({
                "id": "019f5463-06e7-7362-8fc4-3289ee74b547",
                "name": name,
                "color": "#ff8800",
                "ordering": 0,
                "active": true,
            })),
        }))
        .expect("a search result deserializes")
    }

    #[test]
    fn search_row_shows_the_category() {
        assert_eq!(
            search_row(&search_result(Some("Astragal"))),
            vec![
                "DEV-12".to_string(),
                "In progress".to_string(),
                "Astragal".to_string(),
                "deploy pipeline broken".to_string(),
            ]
        );
    }

    #[test]
    fn search_row_keeps_a_long_category_name_whole() {
        // The name is what `search --category` matches on, so a truncated cell
        // would be unusable and would collapse two categories that share a
        // long prefix into the same text (Codex review).
        let long = "Customer support escalations";
        assert_eq!(search_row(&search_result(Some(long)))[2], long);
        assert_ne!(
            search_row(&search_result(Some("Customer support escalations")))[2],
            search_row(&search_result(Some("Customer support integrations")))[2],
        );
    }

    #[test]
    fn search_row_marks_a_task_without_a_category() {
        // `-`, as in the `task show` summary line. An empty cell would read as
        // "the API did not say" rather than "this task has no category".
        assert_eq!(search_row(&search_result(None))[2], "-");
    }

    #[test]
    fn search_result_without_a_category_key_still_deserializes() {
        // The field is served by a newer backend than some deployments run, and
        // the CLI must not fail against an API that predates it.
        let item: SearchResult = from_value(json!({
            "id": "019f5463-06e7-7362-8fc4-3289ee74b546",
            "project_key": "DEV",
            "number": 12,
            "title": "deploy pipeline broken",
            "status_label": "In progress",
        }))
        .expect("category is optional");
        assert!(item.category.is_none());
    }

    #[test]
    fn activity_body_is_empty_without_options() {
        // Both fields are optional server-side: an empty body means "default
        // typing indicator, default TTL".
        let args = ActivityArgs {
            task: "DEV-1",
            project: None,
            set: true,
            clear: false,
            text: None,
            text_ja: None,
            ttl: None,
        };
        assert_eq!(activity_body(&args), json!({}));
    }

    #[test]
    fn activity_body_fills_missing_language_from_the_other() {
        let args = ActivityArgs {
            task: "DEV-1",
            project: None,
            set: false,
            clear: false,
            text: Some("searching"),
            text_ja: None,
            ttl: Some(30),
        };
        assert_eq!(
            activity_body(&args),
            json!({"text": {"en": "searching", "ja": "searching"}, "ttl_seconds": 30})
        );

        let args = ActivityArgs {
            task: "DEV-1",
            project: None,
            set: false,
            clear: false,
            text: None,
            text_ja: Some("検索中"),
            ttl: None,
        };
        assert_eq!(
            activity_body(&args),
            json!({"text": {"en": "検索中", "ja": "検索中"}})
        );
    }

    #[test]
    fn activity_body_keeps_both_languages() {
        let args = ActivityArgs {
            task: "DEV-1",
            project: None,
            set: false,
            clear: false,
            text: Some("searching"),
            text_ja: Some("検索中"),
            ttl: None,
        };
        assert_eq!(
            activity_body(&args),
            json!({"text": {"en": "searching", "ja": "検索中"}})
        );
    }

    const SUZUKI_ID: &str = "019f31d1-0000-0000-0000-000000000001";
    const BOT_ID: &str = "019f31d1-0000-0000-0000-000000000002";

    fn mention_candidates() -> Vec<MentionCandidate> {
        from_value(json!([
            {
                "type": "user",
                "id": SUZUKI_ID,
                "handle_name": "Suzuki",
                "display_name": "Suzuki Taro",
            },
            // Bots have no email, so the server cannot derive a handle name.
            {
                "type": "user",
                "id": BOT_ID,
                "handle_name": "",
                "display_name": "Amedeo",
            },
            {
                "type": "group",
                "id": "019f31d1-0000-0000-0000-000000000003",
                "handle_name": "dev-team",
                "display_name": "Dev team",
            },
        ]))
        .unwrap()
    }

    fn org_users() -> Vec<OrgUser> {
        mention_candidates()
            .iter()
            .filter(|c| c.candidate_type == "user")
            .map(OrgUser::from_candidate)
            .collect()
    }

    fn matched_ids(spec: &str) -> Vec<String> {
        match_org_users(&org_users(), spec)
            .iter()
            .map(|u| u.id.clone())
            .collect()
    }

    #[test]
    fn matches_user_by_handle_display_name_and_id() {
        for spec in ["suzuki", "SUZUKI", "Suzuki Taro", " suzuki "] {
            assert_eq!(
                matched_ids(spec),
                vec![SUZUKI_ID.to_string()],
                "spec {spec}"
            );
        }
        assert_eq!(matched_ids(SUZUKI_ID), vec![SUZUKI_ID.to_string()]);
    }

    #[test]
    fn matches_a_bot_without_a_handle_by_display_name() {
        assert_eq!(matched_ids("amedeo"), vec![BOT_ID.to_string()]);
    }

    #[test]
    fn an_empty_handle_name_matches_nothing() {
        assert_eq!(
            OrgUser::from_candidate(&mention_candidates()[1]).handle_name,
            None
        );
        assert!(matched_ids("").is_empty());
    }

    #[test]
    fn mention_groups_are_not_users() {
        assert!(matched_ids("dev-team").is_empty());
    }

    fn workflows(spec: &[(&str, &[(i64, &str)])]) -> Vec<Workflow> {
        let value = json!(spec
            .iter()
            .map(|(name, stages)| json!({
                "name": name,
                "stages": stages
                    .iter()
                    .map(|(value, label)| json!({"value": value, "label": label}))
                    .collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>());
        from_value(value).unwrap()
    }

    #[test]
    fn resolves_label_from_single_workflow() {
        let flows = workflows(&[("default", &[(10, "起案"), (40, "対応中")])]);
        assert_eq!(resolve_list_status_label(&flows, "対応中").unwrap(), 40);
    }

    #[test]
    fn same_label_same_value_across_workflows_is_not_ambiguous() {
        let flows = workflows(&[
            ("default", &[(40, "対応中")]),
            ("review", &[(40, "対応中"), (50, "検収中")]),
        ]);
        assert_eq!(resolve_list_status_label(&flows, "対応中").unwrap(), 40);
    }

    #[test]
    fn same_label_different_values_is_an_error() {
        let flows = workflows(&[
            ("default", &[(40, "対応中")]),
            ("review", &[(45, "対応中")]),
        ]);
        assert!(resolve_list_status_label(&flows, "対応中").is_err());
    }

    #[test]
    fn unknown_label_is_an_error() {
        let flows = workflows(&[("default", &[(10, "起案")])]);
        assert!(resolve_list_status_label(&flows, "no-such-label").is_err());
    }

    #[test]
    fn inactive_stage_is_not_matched() {
        let value = json!([{
            "name": "default",
            "stages": [{"value": 10, "label": "起案", "active": false}],
        }]);
        let flows: Vec<Workflow> = from_value(value).unwrap();
        assert!(resolve_list_status_label(&flows, "起案").is_err());
    }

    #[test]
    fn detects_same_value_used_by_a_different_label() {
        // Another workflow assigns a different label to 40: exclude sweeps them in
        let flows = workflows(&[
            ("default", &[(40, "対応中")]),
            ("review", &[(40, "レビュー中")]),
        ]);
        let collisions = status_value_collisions(&flows, "対応中", 40);
        assert_eq!(collisions.len(), 1);
        assert!(collisions[0].contains("レビュー中"));
        assert!(collisions[0].contains("review"));
    }

    #[test]
    fn no_collision_when_value_is_used_consistently() {
        let flows = workflows(&[
            ("default", &[(40, "対応中")]),
            ("review", &[(40, "対応中")]),
        ]);
        assert!(status_value_collisions(&flows, "対応中", 40).is_empty());
    }

    #[test]
    fn resolves_phase_from_label_and_english_value() {
        assert_eq!(resolve_phase("無効").unwrap(), "invalid");
        assert_eq!(resolve_phase("完了").unwrap(), "done");
        assert_eq!(resolve_phase("invalid").unwrap(), "invalid");
        assert_eq!(resolve_phase(" 進行中 ").unwrap(), "in_progress");
    }

    #[test]
    fn unknown_phase_is_an_error() {
        // 起案 is a status, not a phase
        assert!(resolve_phase("起案").is_err());
        assert!(resolve_phase("bogus").is_err());
        assert!(resolve_phase("").is_err());
    }

    #[test]
    fn resolve_phases_dedupes_across_label_and_value() {
        // "無効" and "invalid" fold into the same value
        let out = resolve_phases(&["完了".into(), "無効".into(), "invalid".into()]).unwrap();
        assert_eq!(out, vec!["done".to_string(), "invalid".to_string()]);
    }

    fn project_keys(input: &[&str]) -> Result<Vec<String>> {
        normalize_project_keys(&input.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn project_keys_are_trimmed_and_deduped_in_order() {
        assert_eq!(
            project_keys(&["DEV", " SALES ", "DEV"]).unwrap(),
            ["DEV", "SALES"]
        );
    }

    #[test]
    fn an_omitted_project_skips_archived_projects_unless_asked() {
        let projects = || -> Vec<Project> {
            from_value(json!([
                {"key": "GENERAL", "name": "general", "is_default": true},
                {"key": "OLD", "name": "archived", "active": false},
                {"key": "DEV", "name": "dev"},
            ]))
            .unwrap()
        };
        // the API order is kept: it is the tiebreaker of the merged listing.
        // GENERAL and DEV carry no `active` field and still survive the filter:
        // a project sent without it is active (default_true), not archived
        assert_eq!(all_project_keys(projects(), false), ["GENERAL", "DEV"]);
        assert_eq!(
            all_project_keys(projects(), true),
            ["GENERAL", "OLD", "DEV"]
        );
        // an organization with no project at all
        assert!(all_project_keys(Vec::new(), false).is_empty());
    }

    #[test]
    fn an_unknown_label_is_distinguished_from_an_ambiguous_one() {
        // only the unknown one may be dropped from an OR'd --status in a sweep;
        // an ambiguous label cannot be turned into a filter at all
        let flows = workflows(&[
            ("default", &[(10, "起案"), (40, "対応中")]),
            ("review", &[(20, "起案")]),
        ]);
        assert!(matches!(
            resolve_list_status_label(&flows, "draft")
                .unwrap_err()
                .downcast_ref(),
            Some(UnanswerableProject::UnknownStatus(_))
        ));
        assert!(matches!(
            resolve_list_status_label(&flows, "起案")
                .unwrap_err()
                .downcast_ref(),
            Some(UnanswerableProject::AmbiguousStatus(_))
        ));
    }

    #[test]
    fn a_sweep_drops_an_unknown_label_and_keeps_the_other_ord_values() {
        // "--status draft,起案" over an organization whose projects use different
        // initial-stage labels: this project only knows 起案, and must still
        // return its 起案 tasks rather than being dropped entirely
        let flows = workflows(&[("default", &[(10, "起案"), (40, "対応中")])]);
        let resolved =
            resolve_status_inputs(&flows, &["draft", "起案"], LabelStrictness::Lenient).unwrap();
        assert_eq!(resolved.values, [10]);
        // only the resolved label is re-filtered client-side
        assert_eq!(resolved.labels, ["起案"]);
        // a project named with --project still fails on the unknown label
        assert!(
            resolve_status_inputs(&flows, &["draft", "起案"], LabelStrictness::Strict).is_err()
        );
        // nothing resolving is not an error here -- project_tasks decides what an
        // empty include filter means (and lets an empty exclude filter through)
        let none = resolve_status_inputs(&flows, &["draft"], LabelStrictness::Lenient).unwrap();
        assert!(none.values.is_empty());
    }

    #[test]
    fn a_sweep_still_fails_on_an_ambiguous_label() {
        // unlike an unknown label this is undecidable, not "matches nothing"
        let flows = workflows(&[("default", &[(10, "起案")]), ("review", &[(20, "起案")])]);
        assert!(resolve_status_inputs(&flows, &["起案"], LabelStrictness::Lenient).is_err());
    }

    #[test]
    fn only_an_unanswerable_project_is_skipped_and_only_when_implicit() {
        let unanswerable = || {
            resolve_list_status_label(&workflows(&[("default", &[(10, "起案")])]), "nope")
                .unwrap_err()
                .context("project TEST")
        };
        assert!(is_skippable_project_error(&unanswerable(), true));
        // a project the user named must fail loudly instead
        assert!(!is_skippable_project_error(&unanswerable(), false));
        // an outage must never be downgraded to "this project has no tasks"
        let outage = anyhow::anyhow!("API error 503: upstream down").context("project TEST");
        assert!(!is_skippable_project_error(&outage, true));
    }

    #[test]
    fn an_unanswerable_project_keeps_its_original_message() {
        let error = resolve_list_status_label(&workflows(&[("default", &[(10, "起案")])]), "nope")
            .unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "unknown status 'nope' in this project's workflows"
        );
    }

    #[test]
    fn a_blank_project_key_is_an_error() {
        // "--project DEV,,SALES" splits into an empty key
        assert!(project_keys(&["DEV", "", "SALES"]).is_err());
        assert!(project_keys(&["  "]).is_err());
        assert!(project_keys(&[]).is_err());
    }

    fn task_json(latest_event_at: Option<&str>, created_at: &str) -> Value {
        json!({"latest_event_at": latest_event_at, "created_at": created_at})
    }

    #[test]
    fn merged_tasks_sort_newest_first_across_projects() {
        // as returned by two projects, each already newest-first
        let mut items = [
            task_json(
                Some("2026-08-05T09:00:00+00:00"),
                "2026-08-01T00:00:00+00:00",
            ),
            task_json(
                Some("2026-08-03T09:00:00+00:00"),
                "2026-07-01T00:00:00+00:00",
            ),
            task_json(
                Some("2026-08-04T09:00:00+00:00"),
                "2026-08-02T00:00:00+00:00",
            ),
        ];
        sort_tasks_newest_first(&mut items);
        let order: Vec<&str> = items
            .iter()
            .map(|t| t["latest_event_at"].as_str().unwrap())
            .collect();
        assert_eq!(
            order,
            [
                "2026-08-05T09:00:00+00:00",
                "2026-08-04T09:00:00+00:00",
                "2026-08-03T09:00:00+00:00",
            ]
        );
    }

    #[test]
    fn a_task_without_events_sorts_by_its_creation_time() {
        let no_events = task_json(None, "2026-08-04T00:00:00+00:00");
        let older = task_json(
            Some("2026-08-03T00:00:00+00:00"),
            "2026-08-01T00:00:00+00:00",
        );
        assert!(task_sort_key(&no_events) > task_sort_key(&older));
    }

    #[test]
    fn an_unparsable_timestamp_sorts_last() {
        let broken = task_json(Some("not a timestamp"), "also not a timestamp");
        let ancient = task_json(
            Some("1970-01-01T00:00:00+00:00"),
            "1970-01-01T00:00:00+00:00",
        );
        assert!(task_sort_key(&broken) < task_sort_key(&ancient));
    }

    #[test]
    fn timestamps_parse_to_the_same_instant_in_every_written_form() {
        let epoch = Some((0, 0));
        assert_eq!(parse_timestamp("1970-01-01T00:00:00+00:00"), epoch);
        assert_eq!(parse_timestamp("1970-01-01T00:00:00Z"), epoch);
        assert_eq!(parse_timestamp("1970-01-01T00:00:00.000000Z"), epoch);
        assert_eq!(parse_timestamp("1970-01-01T00:00:00"), epoch);
        // the same instant written in three other zones
        assert_eq!(parse_timestamp("1970-01-01T09:00:00+09:00"), epoch);
        assert_eq!(parse_timestamp("1970-01-01T09:00:00+0900"), epoch);
        assert_eq!(parse_timestamp("1969-12-31T19:00:00-05:00"), epoch);
        // a leading zero of the fraction counts: ".05" is 50000 microseconds
        assert_eq!(
            parse_timestamp("1970-01-01T00:00:00.05Z"),
            Some((0, 50_000))
        );
        // nanosecond precision is truncated, not misread
        assert_eq!(
            parse_timestamp("1970-01-01T00:00:00.123456789Z"),
            Some((0, 123_456))
        );
        // a date the leap-year rules have to get right
        assert_eq!(
            parse_timestamp("2000-02-29T00:00:00Z"),
            Some((951_782_400, 0))
        );
    }

    #[test]
    fn a_mixed_form_timestamp_still_sorts_chronologically() {
        // "+00:00" > "Z" and "0" < "9" as text, so a text comparison would put
        // these two backwards
        let with_offset = task_json(
            Some("2026-08-05T00:00:00.000001+00:00"),
            "2026-08-01T00:00:00Z",
        );
        let with_z = task_json(Some("2026-08-05T00:00:00.9Z"), "2026-08-01T00:00:00Z");
        assert!(task_sort_key(&with_z) > task_sort_key(&with_offset));
    }

    #[test]
    fn a_malformed_timestamp_is_rejected_rather_than_guessed() {
        for raw in [
            "",
            "2026-08-05",
            "2026-08-05T09:00",
            "2026-08-05T09:00:00:00Z",
            "2026-13-05T09:00:00Z",
            "2026-08-05T09:00:0a Z",
            "2026-08-05T09:00:00+9",
            "2026-08-05T09:00:00.１２Z",
        ] {
            assert_eq!(parse_timestamp(raw), None, "{raw} should not parse");
        }
    }

    fn row_task(number: Option<u64>) -> Task {
        from_value(json!({
            "id": "019f31d1-0000-0000-0000-0000000000ff",
            "project_key": "SALES",
            "number": number,
            "title": "見積もりを送る",
            "workflow": {"id": "019f31d1-0000-0000-0000-000000000010", "name": "デフォルト"},
            "phase": "in_progress",
            "status": 40,
            "status_label": "対応中",
            "progress": 30,
            "assignee": null,
            "owner": null,
            "reporter": null,
            "tracked": number.is_some(),
            "latest_event_at": "2026-08-05T09:00:00Z",
            "created_at": "2026-08-01T00:00:00Z",
        }))
        .unwrap()
    }

    #[test]
    fn a_single_project_row_has_no_project_column() {
        let row = task_row(&row_task(Some(12)), false);
        assert_eq!(row[0], "SALES-12");
        assert_eq!(row[1], "対応中");
    }

    #[test]
    fn a_merged_row_names_its_project() {
        let row = task_row(&row_task(Some(12)), true);
        assert_eq!(row[0], "SALES-12");
        assert_eq!(row[1], "SALES");
        assert_eq!(row[2], "対応中");
    }

    #[test]
    fn an_untracked_merged_row_names_the_project_its_uuid_needs() {
        // an untracked task has no number, so its ref is a bare UUID and
        // "task show <uuid>" cannot tell which --project to pass
        let row = task_row(&row_task(None), true);
        assert_eq!(row[0], "019f31d1-0000-0000-0000-0000000000ff");
        assert_eq!(row[1], "SALES");
    }

    fn ids_of(tasks: &[Value]) -> Vec<&str> {
        tasks
            .iter()
            .map(|t| t["id"].as_str().unwrap_or(""))
            .collect()
    }

    #[test]
    fn merging_an_or_keeps_the_first_copy_of_a_task_matched_twice() {
        // the assigned half and the mentioned half of --mentioned-or-assignee
        // both return a task that is assigned to the user and mentions them
        let mut tasks = vec![
            json!({"id": "a"}),
            json!({"id": "b"}),
            json!({"id": "a"}),
            json!({"id": "c"}),
        ];
        dedupe_tasks_by_id(&mut tasks);
        assert_eq!(ids_of(&tasks), ["a", "b", "c"]);
    }

    #[test]
    fn merging_keeps_rows_that_carry_no_id() {
        // an unrecognizable row is kept rather than folded into one another
        let mut tasks = vec![json!({}), json!({"id": "a"}), json!({})];
        dedupe_tasks_by_id(&mut tasks);
        assert_eq!(tasks.len(), 3);
    }

    #[test]
    fn a_merged_or_listing_is_ordered_newest_first() {
        // each half comes back sorted on its own, so the union is re-sorted on
        // the server's key (-latest_event_at, -created_at)
        let mut tasks = vec![
            json!({"id": "old", "latest_event_at": "2026-08-01T00:00:00Z",
                   "created_at": "2026-07-01T00:00:00Z"}),
            json!({"id": "new", "latest_event_at": "2026-08-05T09:00:00Z",
                   "created_at": "2026-07-02T00:00:00Z"}),
            // no event yet: created_at stands in for latest_event_at
            json!({"id": "mid", "latest_event_at": null,
                   "created_at": "2026-08-03T00:00:00Z"}),
        ];
        sort_tasks_newest_first(&mut tasks);
        assert_eq!(ids_of(&tasks), ["new", "mid", "old"]);
    }
}
