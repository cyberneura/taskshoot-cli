# taskshoot

Command-line client for [Taskshoot](https://taskshoot.com) — task management with a
Slack-like chat UI.

Website: https://www.cyberneura.com/app/taskshoot-cli

`taskshoot` lets you drive the task operations you would otherwise do in the web UI
(list, search, claim, comment, complete, …) from your terminal. It is designed to be
friendly to **both humans and AI agents**: every command supports `--json` output and
returns exit code `0` on success / `1` on error, so it composes cleanly in scripts and
autonomous agent loops.

> Taskshoot itself is closed-source; this CLI is an open-source API client and contains
> no server-side logic.

![Counting the waiting tasks, listing them, then claiming, commenting on and completing one](docs/images/demo.gif)

## What it can do

**[See every feature with screenshots →](docs/features.md)**

- **Check for work before starting an agent.** `tasks --bot-ready true --count` prints only the number of matching
  tasks; `0` always means "nothing to do", never "the query broke".
- **Claim without racing.** `task claim --if-unassigned` takes a task only if nobody has it (409 otherwise), so
  several agents never do the same task.
- **The whole task life.** Claim, comment (with files), complete, cancel, resume, log time, and update status,
  priority, category, parent and start date.
- **One list across every project.** `tasks` without `--project` covers the whole organization, with server-side
  filters for status, phase, label, category, due date and bot-ready.
- **Mentions.** `--mentioned me` and `--mentioned-or-assignee alex` find the tasks that @-mention a person.
- **Blockers.** `task show` prints what blocks a task and its parent / children; `--exclude-blocked` skips tasks
  that cannot start yet.
- **Threads and files.** `task events` prints the thread; `task attachments --download` saves the attached files.
- **Live notifications.** `taskshoot listen` prints each new notification as one JSON line.
- **"Working on it" indicator.** `task activity --text "..."` shows what a bot is doing, and goes away by itself.
- **No key on disk.** `config_override_command` reads the API key from 1Password, AWS Parameter Store and so on.
- **Agent skills included** for Claude Code, Codex, Cursor and others.

## Installation

### Homebrew (macOS / Linux)

```bash
brew install cyberneura/tap/taskshoot
```

### Shell script (macOS / Linux)

```bash
curl --proto '=https' --tlsv1.2 -LsSf \
  https://github.com/cyberneura/taskshoot-cli/releases/latest/download/taskshoot-installer.sh | sh
```

### PowerShell (Windows)

```powershell
powershell -c "irm https://github.com/cyberneura/taskshoot-cli/releases/latest/download/taskshoot-installer.ps1 | iex"
```

### Cargo

```bash
cargo install taskshoot
```

### From source

```bash
git clone https://github.com/cyberneura/taskshoot-cli
cd taskshoot-cli
cargo install --path .   # installs to ~/.cargo/bin/taskshoot
```

Prebuilt binaries for macOS (Apple Silicon / Intel), Linux (x86_64 / aarch64) and
Windows (x86_64) are attached to every [GitHub release](https://github.com/cyberneura/taskshoot-cli/releases).

## Authentication

An API key (`tssk-...`) is issued from Taskshoot under `/settings/api-keys` (a personal
key), or from a Bot user in organization management. Write operations require a
write-scoped key. Organization-scoped keys (deprecated) are not accepted.

This CLI is designed with a strong bias toward keeping the API key in a cloud secret
store — 1Password, AWS Systems Manager Parameter Store, or anything else with a command
line client. `config_override_command` (below) fetches the key at the moment it is
needed, so the key never has to sit in plaintext on disk, and rotating it in the store is
enough to rotate it everywhere.

The key and organization are resolved in this order of precedence:

1. **Command line flags** — `--org` overrides the organization for a single invocation.
2. **Environment variables** — `TASKSHOOT_CLI_API_KEY` / `TASKSHOOT_CLI_ORGANIZATION` /
   `TASKSHOOT_CLI_API_ORIGIN`. Use this when CI or an AI agent passes credentials directly,
   or in any process where 1Password Touch ID approval is unavailable.
3. **Config file** — `~/.config/taskshoot/config.yml`, optionally overlaid with the YAML
   printed by its `config_override_command`.

### Config file

```bash
taskshoot config init   # create ~/.config/taskshoot/config.yml (mode 600)
taskshoot config path   # print the file that will be read
taskshoot config show   # print the merged result (the API key is masked)
```

`config.yml` is preferred; `config.yaml` is used when `config.yml` does not exist. Only
one of the two is ever read. The file may hold a plaintext API key, so it is created
with mode `600`, and permissions are tightened back to `600` whenever it is read.

```yaml
api_key: tssk-...
organization: cyberneura
api_origin: https://taskshoot-api.cyberneura.com   # optional
```

### Keeping the key out of the file

`config_override_command` runs a command **without a shell** (so pipes, redirects and
substitutions are not available) and merges the YAML it prints on stdout over the rest of
the file. Mappings are merged recursively; scalars and sequences are replaced wholesale.
Values from the command win over values written in the file.

```yaml
# ~/.config/taskshoot/config.yml
api_origin: http://127.0.0.1:8008
config_override_command: op read "op://development/taskshoot/config-yaml"
```

Whatever the command prints must be a YAML mapping, so the stored secret looks like this:

```yaml
api_key: tssk-...
organization: cyberneura
```

Any secret store with a command line client works the same way. AWS Systems Manager
Parameter Store, for example:

```yaml
config_override_command: aws ssm get-parameter --name /taskshoot/config --with-decryption --query Parameter.Value --output text
```

Notes:

- The command runs on **every invocation**, so a slow or interactive helper (`op read`
  with Touch ID) is felt on every command. Wrap it in your own caching script if that
  matters.
- A non-zero exit, empty output, or output that is not a YAML mapping is an error. The
  CLI never silently falls back to a different credential.
- `config_override_command` in the fetched YAML is ignored — there is no second round.
- The command does not inherit `TASKSHOOT_CLI_API_KEY` from the environment, so it cannot
  read back a key that is already set.
- The config file is skipped entirely when `TASKSHOOT_CLI_API_KEY`, `TASKSHOOT_CLI_API_ORIGIN`
  and the organization all come from flags or the environment, since it could not
  contribute anything. Set all three to keep the command from running in a bot loop.

### Migrating from 0.1.0

Two things changed in 0.2.0.

**Environment variables were renamed** so that every variable this CLI reads shares the
`TASKSHOOT_CLI_` prefix:

| 0.1.0 | 0.2.0 |
|---|---|
| `TASKSHOOT_API_KEY` | `TASKSHOOT_CLI_API_KEY` |
| `TASKSHOOT_API_ORIGIN` | `TASKSHOOT_CLI_API_ORIGIN` |
| `TASKSHOOT_CLI_ORGANIZATION` | unchanged |

The old names are not read. The CLI prints a notice on stderr when it sees one still set,
so a stale variable cannot quietly look like it is in effect.

**`.loadenv.sh` discovery, `TASKSHOOT_CLI_ENV_GETTER_COMMAND` and the `taskshoot trust`
subcommand were removed.** Replace them with the config file:

1. Run `taskshoot config init`.
2. Move the getter command to `config_override_command:` in that file.
3. Change what the command prints from `KEY=VALUE` lines to YAML — `TASKSHOOT_API_KEY`
   becomes `api_key`, `TASKSHOOT_CLI_ORGANIZATION` becomes `organization`, and
   `TASKSHOOT_API_ORIGIN` becomes `api_origin`.
4. Delete `~/.config/taskshoot/trusted-loadenv` and any leftover `.loadenv.sh`.

Nothing outside `$HOME` is read any more, not even to detect a leftover `.loadenv.sh`, so
running the CLI inside an untrusted checkout cannot make it open a file there. A setup
that still exports `TASKSHOOT_CLI_ENV_GETTER_COMMAND` is reported on stderr, and one that
supplies nothing usable fails with the migration steps above rather than falling back to
a key or an API origin you did not intend.

### API endpoint

The default is `https://taskshoot-api.cyberneura.com`. To point at a local dev server,
either export the variable or set `api_origin:` in the config file:

```bash
export TASKSHOOT_CLI_API_ORIGIN=http://127.0.0.1:8008
```

## Usage

Every command supports `--json` (raw JSON output) and `--org <code>` (override the
organization).

```bash
taskshoot me                                   # who am I (verify auth)
taskshoot orgs                                 # organizations you can access (works with no org set)
taskshoot projects                             # list projects
taskshoot users                                # organization users (id / handle / display name)
taskshoot user ytyng                           # one user (handle name, display name or user id)
taskshoot user me --json                       # your own user row (id for scripting)
taskshoot workflows --project DEV              # progress flows and stages (value / label / terminal)
taskshoot categories --project DEV             # task categories (id / name / color / ordering / state)
taskshoot priorities --project DEV             # priority options (value / label / state; smaller = higher)

taskshoot category create --project DEV --name Bug --color red --ordering 5
taskshoot category update Bug --project DEV --name Defect       # rename (name or id)
taskshoot category update Defect --project DEV --active false   # hide from the task form

taskshoot tasks --project DEV                  # list tasks
taskshoot tasks --project DEV,SALES            # several projects merged into one list (OR)
taskshoot tasks --project DEV --project SALES  # repeating the flag also ORs
taskshoot tasks                                # no --project: every non-archived project in the org
taskshoot tasks --include-archived-projects    # ... archived ones too
taskshoot tasks --project DEV --status draft --assignee me
taskshoot tasks --project DEV --status draft,in-progress    # multiple values are OR'd
taskshoot tasks --project DEV --status draft --status 40    # repeating the flag also ORs
taskshoot tasks --project DEV --exclude-status done         # exclude a status (mutually exclusive with --status)
taskshoot tasks --project DEV --exclude-phase done,invalid,rejected,cancelled  # exclude terminal tasks by phase
taskshoot tasks --project DEV --mentioned me   # tasks that @-mention you
taskshoot tasks --project DEV --mentioned suzuki   # a specific person (handle / display name / id)
taskshoot tasks --project DEV --mentioned-or-assignee me   # assigned to you OR @-mentioning you
taskshoot tasks --project DEV --untracked      # casual tasks only
taskshoot tasks --project DEV --tracked        # numbered tasks only
taskshoot tasks --project DEV --category bug   # only this category (name or id)
taskshoot tasks --project DEV --category bug,chore          # multiple values are OR'd
taskshoot tasks --project DEV --label frontend --label design  # labels: exact match, repeat to OR
taskshoot tasks --project DEV --bot-ready true # only tasks a bot may pick up
taskshoot tasks --project DEV --bot-ready true --count         # just how many matched (prints "3")
taskshoot tasks --bot-ready true --count --json                # {"count": 3}
taskshoot tasks --project DEV --bot-ready true --exclude-blocked  # drop tasks whose blocker is not closed yet
taskshoot tasks --project DEV --due overdue    # open tasks past their due date (also: today, week, none)

taskshoot search "search index"                # org-wide task search (--limit 1-50)
taskshoot search DEV-12                         # a KEY-number reference matches directly
taskshoot search deploy --category bug          # narrow to a category (name or id)

taskshoot task show DEV-12
taskshoot task create --project DEV --title "New feature" --description "..." --assignee me
taskshoot task create --project DEV --content "a casual note"   # untracked (no number)
taskshoot task create --project DEV --title "Sub task" --parent DEV-12  # create as a child of DEV-12
taskshoot task create --project DEV --title "Login fails" --template "Bug report"   # start from a task template
taskshoot task update DEV-12 --status in-progress --progress 50
taskshoot task update DEV-12 --bot-ready true  # bot-ready flag (change is logged)
taskshoot task update DEV-12 --category Dev    # set category (name or id; "" clears it)
taskshoot task update DEV-12 --priority high    # priority label (case-insensitive) or number
taskshoot task update DEV-12 --start-available-date 2026-09-06  # earliest date work may start ("" clears it)
taskshoot task update DEV-13 --parent DEV-12   # make DEV-13 a child of DEV-12 ("" removes the parent)
taskshoot task claim DEV-12                     # assignee=me + move to in-progress (--status overrides)
taskshoot task claim DEV-12 --if-unassigned     # claim only if unassigned (409 if already taken)
taskshoot task complete DEV-12 --comment "Done"     # move to the terminal stage
taskshoot task comment DEV-12 "progress update" --file ./screenshot.png
taskshoot task events DEV-12                     # show the thread (prints message and attachment ids)
taskshoot task attachments DEV-12                # list the files attached in the thread
taskshoot task attachments DEV-12 --download     # save them under $TMPDIR/taskshoot-attachments-<uid>/DEV-12/, print the paths
taskshoot task attachments DEV-12 --id <attachment-id> --out-dir ./files  # just one, into ./files
taskshoot task log-time DEV-12 --minutes 90 --note "review"  # log time (--date YYYY-MM-DD, default today)
taskshoot task track <uuid> --project DEV        # untracked -> tracked (assigns a number)
taskshoot task block DEV-12 --by OPS-3           # DEV-12 cannot start until OPS-3 closes (any project of the org)
taskshoot task unblock DEV-12 --by OPS-3         # remove the relation (both are idempotent)
taskshoot task cancel DEV-12 --reason "duplicate"
taskshoot task resume DEV-12
taskshoot task activity DEV-12                   # who is shown as typing / working right now
taskshoot task activity DEV-12 --set             # show yourself as typing (expires in 10s)
taskshoot task activity DEV-12 --text "Searching the web…" --ttl 60
taskshoot task activity DEV-12 --clear           # take your own indicator down now
```

Emoji reactions on a message. The message id comes from `taskshoot task events`,
and the emoji is a shortcode (not the character itself). Both add and remove are
idempotent, so a retry never double-counts:

```bash
taskshoot task reaction emojis                  # shortcodes the server accepts
taskshoot task reaction add DEV-12 <message-id> eyes
taskshoot task reaction remove DEV-12 <message-id> eyes
```

`taskshoot task events` shows the reactions on each message; a `*` after the
count means you reacted with that emoji.

Shortcodes that start with a hyphen (`-1`) are passed as-is — no `--` separator
is needed:

```bash
taskshoot task reaction add DEV-12 <message-id> -1
```

Notifications (mention inbox):

```bash
taskshoot notifications list                   # your notifications (newest first) + unread count
taskshoot notifications list --unread-only     # unread only
taskshoot notifications list --limit 50 --json # for AI agents (max 100)
taskshoot notifications list --types task_mentioned,task_assigned  # only these types
taskshoot notifications list --before <id>     # the page behind this notification
taskshoot notifications read <id> [<id> ...]   # mark ids read (needs a write key)
taskshoot notifications read --all             # mark all read
```

Streaming the same inbox over a WebSocket, for a bot that should react in
seconds rather than at the next poll:

```bash
taskshoot listen                                     # every type, until killed
taskshoot listen --types task_mentioned              # mentions only
taskshoot listen --types task_mentioned,task_assigned
taskshoot listen --since <notification id>           # replay from a cursor
taskshoot listen --max-events 1                      # exit after the first one
taskshoot listen --no-state                          # do not persist the cursor
```

Each notification is written to **stdout** as one compact JSON object
(`{"type":"notification_created","notification":{…}}`); connection logs go to
stderr, so the stream can be piped straight into a consumer:

```bash
taskshoot listen --types task_mentioned | while read -r event; do
  ref=$(printf '%s' "$event" | jq -r '.notification.task.ref // empty')
  [ -n "$ref" ] && ./handle-mention.sh "$ref"
done
```

## Command notes

- Task references are `KEY-number` (e.g. `DEV-12`). Untracked tasks have no number, so
  reference them by UUID + `--project`.
- `tasks --project` **accepts multiple projects** (comma-separated or by repeating the
  flag), and merges them into one list ordered newest-first, exactly as a single project
  is ordered. There is no cross-project API, so one request is sent per project:
  - `--limit` is **per project** (a merged list of 3 projects can hold `3 x limit` tasks).
    Trimming the merged list afterwards would silently drop tasks, so it is not done.
  - `--status` / `--exclude-status` labels are resolved **per project**, because a status
    label belongs to that project's workflows. A label none of a project's workflows
    define is an error naming the project (`error: project TEST: unknown status ...`),
    not a project that silently matches nothing.
  - `--assignee` / `--mentioned` are resolved **once**: a user id is organization-wide.
    The projects are tried in order and the first match wins, so a person who is not a
    member of every listed project still resolves.
  - Duplicate keys are folded, and any of the requests failing fails the command (a
    partial list is never printed as if it were complete).
  - The table gains a **PROJECT** column when several projects are listed, since an
    untracked task's ref is a bare UUID and `task show <uuid>` needs `--project`. Output
    for a single explicitly named project is unchanged.
- `tasks` **without `--project` covers every non-archived project** of the organization, in
  the order `taskshoot projects` returns them. Archived (`inactive`) projects are left out:
  each one costs a request (two with `--mentioned-or-assignee`) to return tasks nobody works
  on. Add **`--include-archived-projects`** to sweep them too. The flag only widens a sweep,
  so it is rejected together with `--project` — a project named explicitly is always listed,
  archived or not. It behaves like listing those keys explicitly, with one deliberate
  difference:
  - A status label a project's **workflows do not define** is dropped for that project
    rather than failing the command. `--status` values are OR'd, so with
    `--status draft,起案` a project that only knows `起案` still returns its `起案` tasks
    — losing them because a *sibling* project uses a different initial-stage label would
    make a sweep useless across heterogeneous workflows. With an explicit `--project` the
    same label is still an error.
  - A project is **skipped with a warning on stderr**
    (`warning: skipped project TEST: none of the requested statuses (draft) exist ...`)
    when *none* of the `--status` labels resolve there, so the filter would select
    nothing, or when a label is **ambiguous** (it maps to different values in different
    workflows of that project — undecidable rather than "matches nothing"). An
    `--exclude-status` that resolves to nothing needs no skip: having nothing to exclude
    is a real answer.
  - **Only that failure is skipped.** A transport error, an API error or an unexpected
    response shape still fails the command, so an outage can never be downgraded to a
    short list that exits `0`.
  - The **PROJECT** column is always shown, even in an organization that happens to
    have one project: you never typed that key, so a bare UUID ref would otherwise leave
    you without it.
  - If **every** project is skipped the command exits `1`
    (`error: none of the 6 projects could be listed`) rather than printing an empty list:
    a filter no project can answer and "no tasks matched" must not look alike to a script.
    An organization whose projects are *all* archived fails the same way, naming
    `--include-archived-projects` as the way to see them.
- `tasks --count` prints **only how many tasks matched** (a bare number, or `{"count": N}`
  with `--json`) instead of the list. It is meant for deciding whether there is any work
  before handing the list to an AI agent, so an agent is not started for an empty result.
  - It counts **the same list the command would otherwise print**: every filter applies,
    the union of `--mentioned-or-assignee` is de-duplicated first, and the count is
    therefore capped by `--limit` (per project). A truncated result still warns on stderr,
    so a count equal to the limit should be read as "at least this many".
  - The skip / failure rules above are unchanged, so a failed query still exits non-zero
    instead of printing `0`. **`0` always means "no task matched", never "the query broke"**
    — which is what makes it safe to branch on.
- `--status` accepts a label (e.g. `in-progress`) or a numeric value (e.g. `40`). For
  single-task operations (`task update`, …) it is resolved against that task's workflow.
  For `tasks --status` (the list filter) it is resolved against all of the project's
  workflows, and if one label maps to more than one value it errors (use a numeric value).
- `tasks --status` / `tasks --exclude-status` **accept multiple values** (comma-separated
  or by repeating the flag). Multiple values are OR'd: `--status` means "matches any",
  `--exclude-status` means "matches none". The two are mutually exclusive. Both are
  server-side filters, so they apply *before* the `limit` truncation (more accurate than
  filtering with `jq`).
- `tasks --category` filters by task category, given as a **name (case-insensitive) or an
  id**, and accepts multiple values (comma-separated or by repeating the flag) which are
  OR'd. It is a server-side filter, so it too applies before the `limit` truncation.
  - A category name is only unique **within a project** (the API takes ids for that
    reason), so a name is resolved per project, the same way a status label is. In a
    `--project`-less sweep, a project defining none of the names is skipped with a warning
    rather than listed empty; naming the project with `--project` makes it an error.
  - A value that is already a UUID is passed through untouched, so an id belonging to
    another project of the sweep simply matches nothing there.
- `search --category` filters the organization-wide search the same way. Search spans
  every project and a name is not unique across them, so a **name matches that category in
  every project that defines it** (the ids are OR'd). A name no project defines is an
  error rather than an empty result. The names are resolved with one organization-wide
  request, and only when a name (rather than an id) is actually given.
- **Caveat when passing a label to `--exclude-status`**: the server can only filter status
  by its numeric value, so if another workflow assigns a different label to the same value,
  tasks with that label are excluded too. The `--status` (include) path can correct this
  client-side by re-filtering the response by label text, but exclude cannot (the rows are
  already gone from the response). When this is detected a warning is printed to stderr;
  to exclude precisely, look up the per-workflow numeric value with
  `taskshoot workflows --project <KEY>` and pass the number.
- **`status` (stage) and `phase` (lifecycle) are independent axes.** `status` is the
  stage (draft → … → done); `--status` / `--exclude-status` filter on it. `done`,
  `invalid`, `rejected`, `cancelled` are **phases**, not statuses. In particular
  "invalid" only sets `phase=invalid` and leaves the status unchanged (a task can be
  invalid while still in the "draft" stage), so `--exclude-status` cannot reliably remove
  terminal tasks. **To drop terminal tasks (done / invalid / …), use `--exclude-phase`**
  (e.g. `--exclude-phase done,invalid,rejected,cancelled`). Values may be a label
  (Japanese) or the english value
  (`done` / `invalid` / `rejected` / `cancelled` / `in_progress` / `acceptance` /
  `pre_approval`). The JSON `phase` field is returned as the english value.
- `task activity` shows or sets a **transient** "typing / working" indicator on the task
  thread. It is not a message: nothing is stored in the database, no notification is sent,
  and the task's `latest_event_at` / unread state are untouched. The indicator **expires**
  (`--ttl`, default 10s, max 300s), so a long-running bot should call `--set` again
  periodically to keep it up — which also means a crashed bot's indicator disappears by
  itself. Posting a message clears your own indicator automatically, so a bot that ends
  with `task comment` / `task complete` does not need `--clear`. Omitting `--text` /
  `--text-ja` means "the default typing indicator", whose wording each client renders in
  its own language; passing only one of them uses it for both languages.
- `task complete` moves to the workflow's terminal stage. If the project's workflow has an
  acceptance flow, the task enters the acceptance phase rather than being completed (by
  design). `--comment` is posted to the thread after completion succeeds.
- `tasks --mentioned <user>` narrows to "tasks whose description or a comment @-mentions
  that user" (server-side filter `mentioned_user_id`). The user is given as `me` / handle
  name / display name / user id, same as `--assignee`. Matching follows the same rules as
  the web UI's mention rendering (handle_name, or a default handle derived from the email
  local part), and includes mentions of MentionGroups the user belongs to (`@dev-team`, …).
- `tasks --mentioned-or-assignee <user>` is the **union** of `--assignee` and `--mentioned`:
  "assigned to that user **or** @-mentioning them". Note that a bot **work loop** should
  filter by `--assignee me` alone: mentions are conversations, answered in real time by
  [taskshoot-socket-agent](https://github.com/cyberneura/taskshoot-socket-agent), and a
  loop that also picks up mentions double-responds (see the `taskshoot-agent-loop` skill).
  The API filters with AND only, so the union is done client-side:
  - Two requests are sent **per project** (one filtered by assignee, one by mention) and
    merged, so `--limit` applies to each half; a project can return up to `2 x limit` tasks.
    A task matching both halves is returned once (folded by task id).
  - The merged list is re-ordered newest-first on the server's own key, so it reads exactly
    like a single-filter listing.
  - It cannot be combined with `--assignee` or `--mentioned` (it already is both).
- `--start-available-date` (task create / update) is the earliest date work may start
  (`YYYY-MM-DD`, no time part). Use it when a task is already fully specified but cannot be
  started until a known date — an embargo lifting, a dependency's release becoming
  installable, a contract renewal. The web UI shows the date on the task card and pushes the
  task to the end of the list, dimmed, until that day arrives, so a task with the date set
  stays out of the way instead of looking like work that is being ignored.
  `task update --start-available-date ""` clears it.
- `--priority` (task create / update) takes a priority label of the project (case-insensitive)
  or its number. **Smaller numbers are higher priorities**: the defaults are `10` = High,
  `20` = Medium, `30` = Low, but a project can define its own options, so prefer the label.
  List them with `taskshoot priorities --project <KEY>`; an unknown label fails with the list.
- `--category` (task create / update) takes a category name (case-insensitive) or id. List
  them with `taskshoot categories --project <KEY>`. `task update --category ""` clears it.
- `--parent` (task create / update) takes the parent as `KEY-<number>` and makes the task its
  child. `task update --parent ""` removes the parent. The parent must be a tracked task of
  the same project, and the tree is one level deep: a task that has a parent cannot be a
  parent, and a task that has children cannot get one (the API answers 400 with the reason).
  `task show` prints the parent and the children (`parent` / `child` lines); `--json` has
  `parent` and `children` there, and `tasks --json` has `parent` and `child_count`. Listing
  by parent (`tasks --parent`) is not available.
- `--template` (task create) starts from a task template of the project, picked by name
  (case-insensitive; templates are managed in the project settings of the web app). The
  template's name prefix is added to `--title` unless it already starts with it, its labels are
  added to `--label`, and its details / category are used only when `--description` /
  `--category` are not given. An unknown name fails with the list of templates.
- `category create` / `category update` manage the categories themselves and **require the
  manager role or higher** (member returns `403 manager role required`). `category update`
  takes a name (case-insensitive) or id as its positional argument, and needs at least one
  of `--name` / `--color` / `--ordering` / `--active`. `--name` is truncated to 100 and
  `--color` to 20 characters by the server, and `--ordering` must be between 0 and
  2147483647.
- The CLI intentionally has no `category delete`. The API does support deleting, but that
  detaches the category from the tasks already using it, so hide it with
  `category update <name> --active false` instead: it disappears from the task form while
  staying on those tasks.
- `users` lists the organization's users, and `user <spec>` shows one of them. `spec` is
  the literal `me`, a handle name, a display name (both case-insensitive) or a user id;
  `user` errors when it matches no one, or more than one member. Use them to look up the
  handle names and ids that `--assignee` / `--mentioned` take.
- Both read the mention candidates (`/mention-candidates/`), so the handle names are
  exactly the ones `@` mentions resolve, and members with no handle name of their own get
  the default derived from their email. Bots have neither, so `HANDLE` prints `-` for them
  and they can only be referenced by display name or id. Mention *groups* are not listed
  (they are not users). The organization member list, which also carries email and role,
  is admin-only and is intentionally not used here.
- `me` / `orgs` / `notifications` / `listen` work with no organization set
  (`TASKSHOOT_CLI_ORGANIZATION` unset); notifications are user-scoped and cross-org.
- `listen` is **not a replacement for polling.** The server broadcasts on a channel layer
  that has no ACK and no replay, so anything created while this process is disconnected
  only comes back through the reconnect catchup, which the server caps at 50 events. Keep
  the periodic `tasks --bot-ready true …` sweep as the backstop and treat the stream as
  what shortens the delay:
  - It reconnects on its own with exponential backoff (1s → 60s, jittered); a connection
    that stayed up for a minute resets the backoff.
  - It exits non-zero instead of retrying when the server *decided* — a rejected key, or a
    `--types` / `--since` value it will not accept — because reconnecting cannot change
    that answer.
  - The cursor and the last 256 delivered ids are stored in
    `~/.config/taskshoot/state/listen-<host>-<user id>-<types>.json` (`--state` to move it,
    `--no-state` to turn it off). The ids are what keeps the catchup's deliberate overlap
    from emitting the same event twice, across restarts too. The `--types` filter is part
    of the name because a cursor only summarises what *that* subscription was sent:
    sharing one across filters would let a narrow run advance past events a later, wider
    run then never replays. The order the types are given in does not matter.
  - Delivery is still **at least once**: an event is printed before the cursor is
    persisted, so a consumer has to be idempotent by `notification.id`.
  - A JSON keepalive ping goes out every 30s; no reply within 30s drops the connection and
    reconnects.
- `search` searches across all projects in the organization (`/task-search/` API). The
  server side is a hybrid of bigram (substring) + vector (semantic) search over title,
  description and comment bodies; a `KEY-number` or bare number matches directly.
  - The table has a `CATEGORY` column (`-` when the task has none). Because the search
    spans every project, read the category together with the ref in the same row: the
    same category name can exist in more than one project.

### Example AI-agent flow

```bash
# find pickable, unstarted tasks handed to this bot (assigned to it; mentions are
# handled separately by taskshoot-socket-agent)
taskshoot tasks --project DEV --bot-ready true --status draft \
  --exclude-phase done,invalid,rejected,cancelled --assignee me --json
taskshoot task claim DEV-12 --if-unassigned --json     # claim it (avoids double-processing: 409 if taken)
taskshoot task comment DEV-12 "Starting now" --json
# ... development ...
taskshoot task complete DEV-12 --comment "Done. PR: <URL>" --json
```

## Agent skills

The repository ships the agent-facing documentation as **skills** in [`skills/`](skills):

| Skill | What it covers |
| :--- | :--- |
| [`taskshoot-cli`](skills/taskshoot-cli/SKILL.md) | Driving the CLI: auth, listing, claiming, commenting, completing |
| [`taskshoot-agent-loop`](skills/taskshoot-agent-loop/SKILL.md) | An unattended pick-up loop, including the atomic claim that stops two agents from processing one task |

They are plain `skills/<name>/SKILL.md` directories, so any tool that reads that layout
can install them.

### With `npx skills` (Claude Code, Codex, Cursor, OpenCode, …)

```bash
npx skills add cyberneura/taskshoot-cli --list        # see what the repo offers
npx skills add cyberneura/taskshoot-cli               # pick interactively
npx skills add cyberneura/taskshoot-cli --skill taskshoot-cli   # just one
npx skills add cyberneura/taskshoot-cli --all         # both, no prompts
```

### As a Claude Code plugin

The repository is also a [plugin marketplace](https://code.claude.com/docs/en/plugin-marketplaces),
which additionally lets `/plugin` manage updates:

```bash
/plugin marketplace add cyberneura/taskshoot-cli
/plugin install taskshoot@taskshoot-tools
```

Both routes install the same files — pick whichever your agent supports. Neither
installs the `taskshoot` binary itself; see [Installation](#installation) for that.

> **Moved in 0.4.0**: the skills used to live in `plugins/taskshoot/skills/`, which is not
> a path `npx skills` looks in. They are now at `skills/` in the repository root, and the
> plugin manifest moved with them to `.claude-plugin/plugin.json` (the marketplace entry's
> `source` is `"./"`). Plugin users get the new layout on the next release; anyone who
> copied the old paths directly should re-point them at `skills/<name>/SKILL.md`.

## Development

```bash
cargo test          # unit tests (task_ref parsing / env parsing / stage resolution)
cargo clippy --all-targets -- -D warnings
cargo fmt
```

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
