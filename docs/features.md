# What Taskshoot CLI can do

`taskshoot` does the task work of [Taskshoot](https://taskshoot.com) from your terminal: list, claim, comment,
complete. It is made for people and for AI agents. Every command has `--json`, and the exit code is `0` on success
and `1` on error, so a script or an agent loop can trust it.

The screenshots use a demo organization with made-up tasks.

![Counting the waiting tasks, listing them, then claiming, commenting on and completing one](images/demo.gif)

- [Check for work before you start an agent](#check-for-work-before-you-start-an-agent)
- [Claim a task without racing other agents](#claim-a-task-without-racing-other-agents)
- [Claim, comment and complete from the terminal](#claim-comment-and-complete-from-the-terminal)
- [One list across every project](#one-list-across-every-project)
- [Find the tasks that mention you](#find-the-tasks-that-mention-you)
- [See what blocks a task, and skip blocked tasks](#see-what-blocks-a-task-and-skip-blocked-tasks)
- [Read the thread and download its files](#read-the-thread-and-download-its-files)
- [Get notifications as a stream of JSON lines](#get-notifications-as-a-stream-of-json-lines)
- [Show that a bot is working on a task](#show-that-a-bot-is-working-on-a-task)
- [Keep the API key out of your disk](#keep-the-api-key-out-of-your-disk)
- [Teach your AI agent with the bundled skills](#teach-your-ai-agent-with-the-bundled-skills)

## Check for work before you start an agent

![--count prints 4, --count --json prints {"count": 4}, and a shell line starts the agent only when the count is above 0](images/count.png)

`--count` prints only the number of tasks that match, instead of the list. Use it in a shell loop to decide whether
to start an AI agent at all, so an agent is not started when there is nothing to do.

`0` always means "no task matched". When the query fails (a network or API error), the command exits `1` instead of
printing `0`, so it is safe to branch on.

```bash
n=$(taskshoot tasks --bot-ready true --assignee me --exclude-phase done --count)
[ "$n" -gt 0 ] && claude -p "Pick up one Taskshoot task and finish it"
```

`--bot-ready true` keeps only the tasks a person has marked as ready for a bot.

## Claim a task without racing other agents

![Agent A claims WEB-43; agent B tries the same task and gets "API error 409: task is already assigned", exit code 1](images/claim-race.png)

`task claim` sets the assignee to you and moves the task to "In progress" in one step. With `--if-unassigned`, the
claim only succeeds when nobody has the task yet. If another agent took it first, the server answers 409 and the
command exits `1`. Several agents can watch the same list, and each task is still done only once.

## Claim, comment and complete from the terminal

![Claiming WEB-41, commenting with a file attached, and completing it with a comment that links the pull request](images/lifecycle.png)

The whole life of a task works from the command line:

```bash
taskshoot task claim WEB-41
taskshoot task comment WEB-41 "Started. Screenshot of the draft attached." --file ./draft.png
taskshoot task complete WEB-41 --comment "Done. PR: https://github.com/acme/web/pull/88"
```

`task complete` moves the task to the last stage of its workflow. When the project has an acceptance step, the task
goes there instead of being closed. The comment is posted only after the status change succeeds. There are also
`task create`, `task update` (status, progress, priority, category, parent, start date), `task cancel`,
`task resume` and `task log-time`.

## One list across every project

![The project list, then one task list that mixes the WEB, APP and OPS projects with a PROJECT column](images/all-projects.png)

`taskshoot tasks` without `--project` lists the tasks of every project in the organization in one table, newest
first. Archived projects are left out unless you add `--include-archived-projects`. You can also name projects:
`--project WEB,OPS`.

The filters run on the server, before the list is cut by `--limit`:

```bash
taskshoot tasks --status Draft,"In progress"          # several values are OR'd
taskshoot tasks --exclude-phase done,invalid,rejected,cancelled
taskshoot tasks --label frontend --category bug
taskshoot tasks --due overdue                          # also: today, week, none
taskshoot search "hero images"                         # search titles, descriptions and comments
```

A network or API error in any project fails the whole command, so a partial list is never printed as if it were
complete.

## Find the tasks that mention you

![Tasks that @-mention me, then tasks assigned to Alex or mentioning Alex](images/mentioned.png)

`--mentioned me` lists the tasks whose description or comments @-mention you, including mentions of a group you are
in. `--mentioned-or-assignee alex` lists the tasks assigned to Alex **or** mentioning Alex, one list with no
duplicates. A person can be given as `me`, a handle name, a display name or a user id.

## See what blocks a task, and skip blocked tasks

![task show APP-19 shows it is blocked by APP-18 and is a child of APP-15; the bot-ready list with --exclude-blocked leaves APP-19 out](images/blocked.png)

`task show` prints the details of a task: status, assignee, labels, due date, logged time, and which tasks block it
and which task is its parent. `task block DEV-12 --by OPS-3` says DEV-12 cannot start until OPS-3 is closed (the
blocker can be in another project).

`tasks --exclude-blocked` leaves out the tasks that still have an open blocker, so an agent does not pick up work it
cannot finish yet.

## Read the thread and download its files

![The thread of WEB-40 with comments, a status change, an attached file, logged time and emoji reactions, then the attachment downloaded to ./files](images/thread.png)

`task events` prints the thread of a task: comments, status changes, logged time, attached files and emoji
reactions. `task attachments --download` saves the attached files (a screenshot from a bug report, for example) and
prints their paths, so an agent can open them. `task reaction add` adds an emoji to a message.

## Get notifications as a stream of JSON lines

![The unread notifications, then taskshoot listen printing two new notifications as JSON lines through jq](images/listen.png)

`notifications list` shows your mentions and assignments. `taskshoot listen` keeps a WebSocket open and prints each
new notification as one line of JSON on stdout, so a bot can react in seconds:

```bash
taskshoot listen --types task_mentioned | while read -r event; do
  ref=$(printf '%s' "$event" | jq -r '.notification.task.ref // empty')
  [ -n "$ref" ] && ./handle-mention.sh "$ref"
done
```

It reconnects by itself and remembers the last notification it printed, so after a restart it goes on from there.
Keep a periodic `tasks` check as well: after a reconnect the server sends at most the last 50 missed notifications.

## Show that a bot is working on a task

![Setting the activity text "Compressing the blog thumbnails…" for 60 seconds, then reading it back](images/activity.png)

`task activity --set` shows "typing…" on the task in the web UI, and `--text` shows your own words. It is not a
message: nothing is saved and nobody is notified. It goes away after `--ttl` seconds (10 by default), so if a bot
stops, its message disappears by itself. Posting a comment clears it.

## Keep the API key out of your disk

The API key can come from a password manager or a cloud secret store each time a command runs. Write the command in
`~/.config/taskshoot/config.yml`:

```yaml
config_override_command: op read "op://development/taskshoot/config-yaml"
```

The command prints YAML (`api_key:` and `organization:`), and nothing is saved on disk. AWS Systems Manager
Parameter Store and other stores with a command line client work the same way. For CI and bots, set
`TASKSHOOT_CLI_API_KEY`, `TASKSHOOT_CLI_ORGANIZATION` and `TASKSHOOT_CLI_API_ORIGIN`; when all three are set, the
config file is not read at all.

## Teach your AI agent with the bundled skills

The repository has two agent skills: `taskshoot-cli` (how to use the commands) and `taskshoot-agent-loop` (a loop
that picks up tasks by itself, using `--if-unassigned` so two agents never do the same task). Install them in Claude
Code, Codex, Cursor and other agents:

```bash
npx skills add cyberneura/taskshoot-cli --all
```

In Claude Code you can also use `/plugin marketplace add cyberneura/taskshoot-cli`.
