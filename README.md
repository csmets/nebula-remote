# nebula-remote

Your [nebula](https://github.com/AgentSystemLabs/nebula) sessions on your
phone: an inbox of what needs you, each session's conversation, and a push
notification when one asks something or finishes. It talks to the same nebula
daemon as the desktop TUI, so both always agree. See [PLAN.md](PLAN.md) for
the design and what's next.

> **Built for one person.** I'm making nebula-remote for myself, around the way
> I like to work: my phone, my PC, my network, my habits. Some of that is
> baked in, like the LAN address in the setup steps below. It may not fit how
> you work, and I'm not trying to make it fit everyone. If it's close but not
> quite right, fork it and change whatever you like to make it work for you.

## Setup

On the PC, once:

```sh
sudo ufw allow from 192.168.1.0/24 to any port 8443 proto tcp   # LAN only
make install-service    # builds, runs at login, puts `nebula-remote` on PATH
```

nebula's daemon normally starts when you open `nebula`, so after a reboot the
phone has nothing to show until you do. To start it at login instead, add this
to `~/.config/hypr/autostart.lua` (omarchy):

```lua
o.launch_on_start("bash -lic 'exec nebula daemon'")
```

Going through a login shell gives the daemon the same PATH and ssh-agent as
when a terminal starts it.

On the phone (Chrome, same Wi-Fi):

1. Open `https://192.168.1.117:8443`. Chrome warns about the certificate the
   first time; tap **Advanced → Proceed**.
2. Tap **Download certificate**, then in Android Settings search for
   **CA certificate** → **Install a certificate → CA certificate** → pick
   `nebula-remote-ca.crt`. Fully close Chrome and reopen the page. The warning
   is gone for good, and notifications can work.
3. On the PC run `nebula-remote pair`, and scan the QR code it prints (or type
   the code). Codes last 10 minutes and work once.
4. Tap **Turn on** for notifications, then **Settings → Send a test**.

Add it to the home screen from Chrome's menu for a full-screen app.

## Notifications

While you're at the PC, notifications wait: the desktop shows the session
anyway. Once you've had no keyboard or mouse input for 2 minutes, or you lock
the screen, whatever still needs you is sent. Anything you've dealt with at
the desk in the meantime is never sent. Change the delay, or turn this off, in
**Settings**. Mute a noisy project from its page (the bell) or in
**Settings → Muted projects**. A [linked machine](#machines)'s can come to the
same phone.

## Still working in the background

A Claude session can end its turn with agents, shells, monitors or workflows
still running. Those show in green rather than gray: a green dot with a ring
going round it, and what's running ("1 agent · 2 shells"; hover for each by
name). The inbox lists them under **In background**, and the map counts them
beside the ones working. A finish you haven't read stays blue, with the green
ring. "Archive the finished ones" leaves them alone.

## Switching effort

A Claude session's reply box shows the effort level it's on. Tap it to pick
another: `low` is fastest, `max` thinks hardest. The switch counts from
Claude's next step, so you can make it before a message or while it's
working, and the chat notes it.

- **This chat only.** Your default for new sessions stays as it is (typing
  `/effort high` changes that too).
- **It sticks.** nebula stops idle sessions and resumes them later; the
  session comes back on the level you picked. (nebula has no request for
  this, so the level is written to the session's row in nebula's own
  database.) Picking a level for a session that isn't running wakes it. A
  level picked with `/effort` in the terminal still goes back when the
  session is next restarted.
- **Nothing is typed over your work.** With a question open, or an unsent
  message in the session's own prompt on the computer, it says so instead.

Other agents (Codex, Cursor…) don't have the switch yet.

## What a finished session did

Each finished session in the inbox's **Done** is a card with what it did,
so you can decide without opening it: what it **said** (its last message's
first sentence or two), the question it **asks** if it ended on one, its
**PR** (state, checks, review, conflicts), what **changed** on its branch
(files and lines against the base, commits, uncommitted and unpushed work)
and what it **checked**: the tests, builds and linters it ran this turn and
whether they passed, read from its transcript. Archive it (with undo), reply
in place, or open the PR or the changes. A session selected on the map shows
the same facts at the top of its panel.

**Triage all** steps through the Done cards one at a time: archive, keep
(marks it read), reply, open the PR or the changes, or skip. At the PC the
keys are a, m, r, o, c and j / k. When nothing is unread but finished
sessions you've already read are still open, the inbox offers to step
through those instead.

A finish notification carries the card on one line ("Done — PR #184 open,
checks passing, 6 files +210 −14"). Back at the PC after half an hour or
more away, one notification sums up what happened meanwhile ("6 finished,
3 PRs ready, 1 needs you") and opens triage.

## The map

The map is every project and session on one page, for the PC's big screen.
(The inbox is for the phone, but the map works there too: **Inbox** at the
top left goes back.) It has three views, at the top: **Canvas**, **Projects**
and **Tasks**. **V** switches between the canvas and the list you last had.
The browser remembers the one you pick; until then it's the canvas on a
computer and the list on a phone.

### The canvas

Every project is a region that stays where you put it: drag its name to move
it, a group's header to move the whole group. Drag the canvas to look around
and use the wheel to zoom; **F** shows everything. The places are kept on the
PC, so every screen has the same ones.

Up close a region lists its worktrees and their sessions; from afar, its name
and what's going on there. Click an orchestrator, in the task bar at the top
or on the canvas, and it moves to have all its sessions in view, each marked,
with a line to each. The counts beside **Filter** go to the next session that
needs you, works or is done.

### The lists

- **On the left**, what wants you: sessions waiting on an answer, then the
  ones that finished, then the ones at work. Answer a question right there
  (a long one has to be opened in full first), or click a session to open it.
- **Orchestrators** are a row at the top: what each is doing, and a dot for
  every worker it has, by machine. Click one for every session linked to it,
  quiet or not, on their projects' cards, with its chat beside them (on a
  phone, **Open its chat**). **Show everything** goes back.
- **Projects** are cards, by name, with a group's projects together. A card
  lists the sessions with something going on; the quiet ones fold into one
  line. A project with nothing going on is a small button under **Quiet
  projects**. The same repo on two machines is one card, with the machine on
  each session.
  Click its name and it fills the page: each session with what it said and
  changed, the quiet ones, and its branches, notes, rules, issues and reviews.
- **Tasks** is the same work by task: each one's workers in columns by
  project, and how many have finished.

### In every view

Click a session and it opens on the right, beside the map. **Esc** or the
browser's Back closes one thing at a time. **.** and **,** step through the
sessions that want you.

**/** finds a session, a branch, a task or a project, whatever is filtered:
the arrows pick one, and Enter opens it. Filter by **label** (add them in a
project's panel or on its page) or by machine. **H** hides the quiet projects
in the lists, and the ones with no sessions at all on the canvas. If the
filter hides a session that needs you, the map says so. **N** starts a
session, **T** opens a terminal.

## The kitchen

A page to leave up on a computer's screen, so you can see from across the room
whether it's busy. Open it with the pot at the top of the inbox or the map,
**K** on the map, or go to `/kitchen` (on a phone, it's in the map's **⋯**).

- **Cooking**: each session at work is a pan on the stove, with its name, its
  project and how long it's been going. Work left in the background simmers on
  a low green flame.
- **Waiting**: a session that needs you comes off the heat with a red **!**.
  When nothing else is cooking, the cook rings the bell.
- **Ready to serve**: finished sessions you haven't looked at.
- **Asleep**: nothing's going on. If the page can't reach nebula it says so
  instead, so asleep always means idle.

It shows the computer it's opened on; **All computers** adds the
[linked](#machines) ones. Move the mouse for the buttons. **F** fills the
screen and keeps it on; **Esc** ends that, and again leaves.

In full screen the computer doesn't turn its screen off, sleep or lock itself
for being idle, as when a video plays. So use it only where you're happy to
leave a computer unlocked, or click **Keep screen on** to turn just that part
off. The same button keeps the screen on without full screen. Neither is
remembered: open the page again and it's back to normal. The page shows session, project and branch names, never your prompts.

## Tidying up on the map

Right-click a session, a branch or a project on the map (long-press on the
phone), or use the **⋯** on a branch or project, for nebula's actions right
there: archive or restart a session, archive a branch's or a project's
finished sessions at once, delete a worktree (after a check for unsaved work),
rename, mute or remove a project. Archiving can be undone from the toast.
Archived sessions are listed under **Archived** in a branch's or project's
panel, where you can restore them or delete them for good.

## Terminals on the map

A branch's panel has a **Terminal** tab: the shells nebula keeps open in that
checkout, the same ones its TUI lists under the worktree, so one opened on
either side shows on both. Press **T** with a branch or a session selected
(or right-click → **Open a terminal**) to go straight to it, with a shell
started if there's none; **+** opens another. At the PC you type into it
directly (Ctrl+Shift+C / V copy and paste, Ctrl+C stays an interrupt); on the
phone it has the key bar and typing line. It fits the panel as you resize it,
and gives nebula's size back when you leave. **⋯** renames or closes one;
closing kills what it runs.

## Colors

Give worktrees that belong together one color, to see them as one on the
map: one feature's branches across a group's projects, or the sessions an
orchestrator started for one task. Right-click a worktree (or a session, or
use the **⋯**) and pick **Color…**, or tap the swatch at the top of its
panel: one of 14 colors, any color of your own, or none. Its branch gets a
dot in that color wherever it's shown, and the picker lists the other
worktrees with the same color.

Orchestrators color them too. A group's orchestrator gives a feature's
workers one color as it starts them (`nebula-remote group spawn --color
teal`), and nebula's orchestrator, or any session, runs `nebula-remote
color set <color>` with `--session`, `--worktree` or `--branch` (without
one, its own worktree). `nebula-remote color list` shows which colors are
taken. Colors are kept in `~/.local/share/nebula-remote/worktree-colors/`
and go when the worktree does.

## Tidy

**Tidy** (beside the inbox's Idle list, or at the top of the map) lists what's
done with, project by project, and what it has tidied:

| | |
|---|---|
| **Merged** | The branch's pull request merged: its sessions are archived and nebula's own merged cleanup removes the worktree, after checking it's clean, still on the merged commit, and nothing runs in it |
| **Stale** | A session you've read, with no pull request open, untouched for 3 days (or 1, 7, 14): archived, so it can be restored |
| **Closed** | The pull request closed without merging: shows what deleting the worktree would lose |
| **Empty** | No sessions left and nothing its base lacks |

Tick what should go and tap **Tidy**. Stale sessions come back with **Undo**
(or from **Archived**), and a removed worktree's sessions leave with it. It
never touches a main checkout (only its stale sessions), a worktree with a
session working or waiting on you, or a group orchestrator's folder.

Merged worktrees and stale sessions can also go on their own, every hour:
turn either on in **Settings → Tidy on its own**. Both are off until you do,
and while both are off nothing runs in the background; the page looks things
over when you open it. Asking GitHub is one `gh api graphql` query per
project. What it did is kept in `~/.local/share/nebula-remote/tidy.json`.

## Notes

Each project keeps notes: things to do next, jotted down on the phone while
you're away and there at the PC when you're back. The notes button at the
top of the inbox opens the project you last wrote in (switch projects from
the title); on the map they're the project panel's **Notes** tab. Each note
is a task item: tick it off and it moves under **Done**. Tap a note to edit
it. If it changed on the other screen meanwhile, you see both and choose.

Select some of a note's text and tap **Start a session on …** (or **Start
session** for the whole note). The new-session form opens with that text as
the task, so you can still pick the branch and agent and edit the task
before starting. The session is then listed on the note; tap it to open.
Notes are kept on the PC, in `~/.local/share/nebula-remote/notes/`.

## Rules

Some things every change to a project must do, whatever the task: "account
for thousands of users", "no new dependencies without saying why". Written
into a CLAUDE.md, they get lost in a long session. A project's **rules**
are held to instead: on the map they're the project panel's **Rules** tab,
on the phone **Rules** on the project's page. They're kept on the PC, in
`~/.local/share/nebula-remote/rules/`, never in the repo.

Claude Code hooks do the holding, in every Claude session working in
the project (its worktrees too), started from nebula or not:

- **Each session starts** with the rules, and gets them again whenever
  Claude compacts its context, the one time an earlier copy could be lost.
  That's once per context, not once per message, so they don't pile up.
- **A turn that changed code can't end** until the agent has checked its
  work against each rule and recorded what it found:
  `nebula-remote rules report`, one line per rule, `pass`, `fail` (it
  couldn't meet it, and says why) or `na` (doesn't apply), with the file and
  line. A report that skips a rule is refused, and code changed after the
  report needs a new one. A turn that changed nothing (a question, a plan, a
  commit or a push) isn't asked. An agent that still hasn't reported after
  being asked three times is let go, marked **not checked**.

What it found is on the session's card, beside what it changed and the
tests it ran: how many rules it met, the ones it didn't with its reason, and
the rest under **Details**. A finish notification says "1 rule not met" or
"rules not checked". Switch a rule off to keep it without holding agents to
it.

**Shared rules** are for what several projects must meet. Under **Shared
rules** on the same tab, make a set ("Production web apps"), add rules to it,
and tap **Use here** in each other project that should meet them. A set is
kept once, so a change to it reaches every project that uses it. Its rules are
numbered `sr1`, `sr2`… in an agent's report, beside the project's own `r1`,
`r2`…. A project can have 40 rules, shared ones counted.

To have the same sets on a [linked machine](#machines), turn on **Share rule
sets** under it in **Settings → Machines**. It works both ways over the one
link, so turn it on on either machine: a change made on the one with the
switch goes at once, one made on the other within 15 seconds, and any made
while one was off once it's back. Until then that machine's agents go by the
rules they had. The latest edit wins, and a deletion wins over any edit. Tap
**Use here** once in each project there: which projects use a set isn't
synced, and neither are a project's own rules. Two sets made separately stay
two, even with the same name. The `sr` numbers can differ between machines.
It's off until you turn it on, since it lets that machine write rules this
one's agents are held to. Both need a nebula-remote that has it.

The hooks are in Claude Code's user settings (`~/.claude/settings.json`),
put there when a project gets its first rule, beside whatever else is
there. In a project without rules they stop at once. They run the
`nebula-remote` that `make install-service` links into `~/.local/bin`; one
without `rules` does nothing. A hook on every prompt notes where each turn
starts (to tell whether it changed code) and adds nothing to the context. Sessions already running pick them up when
they restart. Other harnesses (Codex, Cursor) have no such hooks, so their
sessions aren't held to the rules.

| | |
|---|---|
| `nebula-remote rules show` | The rules of the project you're in, shared ones too |
| `nebula-remote rules status` | Whether the hooks are in, and which projects have rules |
| `nebula-remote rules install` / `uninstall` | Put the hooks in, or take them out |

## Issues

A project's open GitHub issues, as nebula's issues modal shows them: the
issues button at the top of the inbox (or **Open issues** on a project's
page), and on the map the project panel's **Issues** tab. Filter by number,
words or a label. Open one to read it and its comments, then **Start a
session on it**: the new-session form opens on a fresh worktree named after
the issue (`issue-15-fix-login-redirect`) with the issue as the task, and
you can change either. It starts as nebula's issue session, so the agent is
told which issue it's fixing every time it starts, and nebula shows the
issue on it too. An issue lists the sessions started for it, and a session
started for one links back to it. Everything comes from `gh` on the PC.


On a session's **Changes** (or the map's changes pane), **Draw a diagram**
asks Claude Code, run headless on the PC in that worktree with read-only
tools, to explain the changes: a short summary and a few Mermaid diagrams
(the request's path, the data or state flow, how the parts relate). It
takes a minute or less and keeps going if you leave; the diagram is there
when you come back, and says so when the changes have moved on since. Boxes
with an accent border stand for code: tap one to open that file at that
line in the code view (file paths in the summary work the same way). Tap
elsewhere on a diagram for full screen with zoom. Nothing in a diagram
links outside the app. It uses `claude` from the service's
PATH (or `NEBULA_REMOTE_CLAUDE`) and Sonnet (or
`NEBULA_REMOTE_DIAGRAM_MODEL`).

## How long it'll take

Each prompt a session starts working on gets a rough size: under 5 minutes,
~15, ~30, or an hour or more. A working session shows how it's going against
that ("12m of ~30m"), and "past 45m" in amber once it outruns the guess. On
the map, a project's card counts the sessions likely to be busy for 20
minutes or more (⧗), so you can tell at a glance when it's time to go do
something else.

The guess comes from Claude Code run headless on the PC with no tools, on
Haiku (or `NEBULA_REMOTE_ESTIMATE_MODEL`). It's shown the prompt, what the
agent said just before it (so "yes, build it" is sized as the build), and
that project's recent prompts with how long each really took, timed from
the transcripts in `~/.claude/projects`. It takes a couple of seconds, once
per prompt. It's a size, not a clock: right about half the time and within
one size nine times in ten on this repo's own history
(`cargo run --example estimate -- <repo> [turns]` replays it).

## Talking a review through with the agent

On a pull request's page, **Review** starts an agent on the pull request's
branch. It files each finding with `nebula-remote review comment`, and each
one shows in the code view as a thread under the lines it's about, marked
high, medium, low, nit or question. The **Threads** tab lists them all, file
by file. Reply under a finding to ask why, push back, or ask for an example.
The reply goes to the session that filed it, which answers in the same
thread (`nebula-remote review reply`). Resolve a thread once it's settled.
**Copy** on a message gives you its Markdown for your own review on GitHub.

On the map, a project's **Reviews** tab lists the same pull requests, with
the ones asking for your review first, and starts a review in place. When
the same GitHub repo is a project on a linked machine too, **Run on** picks
which machine's checkout the review runs in, so another computer can do it.
That machine's server checks the number names the same pull request in its
checkout before it starts anything.

To ask about any code yourself, select it and choose **Ask the agent**
instead of **Add to review**. That starts a thread of its own.

**Fix it** on an open thread starts a new session on the same branch to fix
just that finding. Its first prompt is the finding, the code it's on and the
conversation so far. Type something in the reply box first and use **Fix
with this** to give the session instructions of its own. The thread goes to
that session: it says in the thread what it changed, then resolves it.
**Open session** on the thread takes you to it.

Threads are kept on the PC, in `~/.local/share/nebula-remote/discussions/`.
Nothing is posted to GitHub. The first time an agent runs
`nebula-remote review`, Claude asks permission. Allow it for the session, or
add `Bash(nebula-remote review:*)` to your Claude settings.

| | |
|---|---|
| `nebula-remote review comment --file <path> --line 12-18 --severity high --title "…"` | File a finding (the message comes from the arguments or stdin) |
| `nebula-remote review reply <thread>` | Answer in a thread |
| `nebula-remote review list` / `show <thread>` / `resolve <thread>` | What's open, one whole thread, settle one |

## Groups

Some features span several repos: an API and its web app, a library and the
services that use it. On the map, **New → Group projects** puts those
projects together, with an orchestrator session of their own. A project
can be in one group; the repos stay where they are on disk.

Tell the group's orchestrator (the group's panel, by typing or by voice)
what to build. It reads every project in the group, writes the contract
between them (endpoints, payloads, shared types), shows you a task per
project, and once you say go, starts a worker in each on the same branch
name. Whenever a worker finishes a turn or needs you, nebula-remote tells
the orchestrator, so it can relay changes between the workers and hold one
back until the other is ready. It reports when every part is done. Its turns
that only handle worker news don't notify the phone while the workers are
still going; its wrap-up does.

The orchestrator runs in `~/.local/share/nebula-remote/groups/<id>/`, a
folder nebula-remote writes and nebula shows as the project "*Name* (group)".
It uses these, from its own session:

| | |
|---|---|
| `nebula-remote group show` | The group's projects, and its workers with their status |
| `nebula-remote group spawn --project <p> --branch <b> <task>` | Start a worker in one of the group's projects |
| `nebula-remote group adopt <session>` / `release <session>` | Coordinate a session started by hand, or stop |
| `nebula-remote overlaps --project <p>` | Files the branches in flight change, and which collide: checked before spawning |

Its panel's
**Projects** tab adds and removes projects, and hands any session in them to
the orchestrator (**Coordinate**) or takes it back (**Release**).

## Task orchestrators

nebula's orchestrator sees every project, which is too much for work that
has nothing in common. A **task orchestrator** is an orchestrator for one
piece of work. You can run as many as you like, each in its own lane. Two
can work in the same repo, each in its own worktrees, without mixing up
whose sessions are whose.

Start one from the map (**New → Task orchestrator**, or **Task
orchestrator here…** on a project's menu). Give it a name, say what it
should do, and if you want, pick the projects it should keep to. With none
picked, it may work in any project on its machine. Or ask nebula's orchestrator, by typing
or by voice ("start an orchestrator for the login redirect in the API"). It
runs `nebula-remote task new` and hands the task over.

Each one gets a color of its own. Every worker it starts gets a worktree in
that color, so the map shows which worktrees belong to which task. Running
tasks are listed at the top of the map: click one for its sessions, its
chat, its workers, and the projects it keeps to. Like a group's
orchestrator, it plans the work, shows you the plan, starts its workers,
hears when each finishes or needs you, and reports when it's all done.

You can start workers for a task yourself, too. Pick the task on the map
and press **+ Session** on its panel (or **N**). The new-session
form opens for that task, in its projects, on a new branch by default.
The session is one of the task's workers, so its orchestrator hears when
it finishes, and its worktree gets the task's color (the root checkout is
everyone's, so a session started there keeps its color off).

A session works for one orchestrator at a time: handing it to another one
(**Coordinate**) takes it away from the first. **End task** stops the
orchestrator. Its workers, their worktrees and their colors stay.

It runs in `~/.local/share/nebula-remote/groups/<id>/` (shown in nebula as
"*Name* (task)"), with its settings in `~/.local/share/nebula-remote/tasks/<id>.json`,
and uses these from its own session:

| | |
|---|---|
| `nebula-remote task show` | Its projects, and its workers with their status |
| `nebula-remote task spawn --project <p> --branch <b> <work>` | Start a worker (its worktree gets the task's color); `<name>@<machine>` for one on a linked machine |
| `nebula-remote task read <session>` / `send <session> <message>` | Read one of its workers, or send it a follow-up, on any machine |
| `nebula-remote task adopt <session>` / `release <session>` | Coordinate a session started by hand, or stop |

nebula's orchestrator uses `nebula-remote task new --name <name> [--project
<p>]... [--color <c>] <task>` and `nebula-remote task list`.

### Let a session lead a task

A task doesn't need an orchestrator of its own. When a session you're
already talking to should hand out work, let it lead: **Let this session
lead a task…** on its menu on the map, or ask it to run

```
nebula-remote task new --name <name> --lead [<task>]
```

It prints the rules for coordinating, and from then on `task show`,
`spawn`, `read` and `send` work from that session without `--task`. News
from its workers is typed into it between its turns. It stays an ordinary
session in its own project, and may still write code itself.
`nebula-remote task rules` prints the rules again.

A session leads one task at a time. While it does, **Tidy** and "archive
the finished ones" leave it alone. **End task** only stops the
coordinating: the session is never stopped or archived. If you archive the
session yourself, the task stays without a leader, and its panel offers to
start an orchestrator to take over.

### Lines on the map

Lines run from an orchestrator to each of its workers, in the task's color,
across projects and machines.

On the canvas they're always there, and move while the worker is working.
Select a session, a branch, a project or a task, and the ones it's part of
stand out while the rest fade. A task orchestrator has no card there, so its
lines start at a sign with the task's name, under its first worker's project:
click it for the task.

In the project list, point at an orchestrator or one of its workers for its
lines. They stay while the task or one of its sessions is open, and **Show
all links** keeps every task's on. A dashed line is work sent to another
machine.

A worker's panel lists who it works with, by machine: click one to go to it.

### One task on several machines

A task orchestrator can lead workers on this PC and on a
[linked machine](#machines) at once: the API here, the iOS app on the
MacBook.

1. On the other machine, open **Settings → Machines → Linked to this one**
   and turn on the projects this one's orchestrators may work in.
2. Here, start a task orchestrator and pick projects from both. A project
   that isn't turned on says so. (All of them on one other machine? Then the
   orchestrator runs there, as before.)

It runs here. Its worker on the other machine runs there, on a new branch
that must be named, with that machine's own Claude. The task's panel lists
every worker with the machine it's on, and the orchestrator hears from all of
them the same way. What a worker did while this machine was off arrives when
it's back. When the other machine can't be reached, the orchestrator is told
so if it asks, and its workers there show as they last were.

It can't read the other machine's checkouts, and [overlaps](#overlaps) aren't
compared across machines. Two workers in the same repo on two machines share
commits only by pushing. Groups still keep to one machine. Both machines need
a nebula-remote that has this.

## Overlaps

Parallel branches are cheap until two of them edit the same file: then one
pays at merge time. nebula-remote compares what each live checkout of a
project changes (since its branch left the base, untracked files included;
the root checkout's uncommitted edits) and shows the files two of them
share while the work is still going on:

- **On the map**, a branch that changes a file another branch changes too
  gets an amber badge with the number of files. Tap it for which files,
  which branch, and how many lines each side changed there. A muted badge
  means only the base moved: `origin/main` changed some of the branch's
  files since it branched.
- **On the project panel**, under **Branches**, the **Overlaps** list has
  each pair of branches and the files they share.
- **On a branch's panel**, the same as the badge, folded to one line.
- **Before fanning out**, `nebula-remote overlaps [--project p] [--json]`
  lists it all for one project (default: the calling session's). Both
  orchestrators are told to run it before starting sessions, and to
  serialize or split tasks that would touch the same files.

A checkout is scanned again when one of its sessions changes status (a turn
ends), not on a timer; when the base has moved, the project's other
branches are scanned again too. Scanning uses git plumbing with
`GIT_OPTIONAL_LOCKS=0`, so it never takes `index.lock` from under an
agent's `git commit`. A branch counts while it has a session that isn't
archived; the root checkout always does.

## Away from home (Tailscale)

Notifications reach the phone anywhere already, through Google's push
service. Opening the app needs the PC, which is on your Wi-Fi only. Tailscale
links the two from anywhere without opening your router:

```sh
sudo pacman -S tailscale
sudo systemctl enable --now tailscaled
sudo tailscale up                                                # sign in
sudo ufw allow in on tailscale0 to any port 8443 proto tcp
```

Install the Tailscale app on the phone, sign in to the same account, and turn
on **Always-on VPN** for it in Android settings. nebula-remote picks Tailscale
up within a minute, with no restart. Then on the phone, open **Settings →
Away from home → Switch to Tailscale**. The phone pairs at the new address
and its old pairing is removed, so nothing arrives twice. Then turn
notifications on again, add the new page to the home screen, and remove the
old icon. It works at home too, as long as Tailscale is on.

## Machines

Running nebula on more than one computer (a desktop and a MacBook, say)?
Link them, and one page shows every machine's projects and sessions: on the
map, in the inbox, in the new-session form. Everything you do to a session
happens on the machine it runs on: replies, terminals, changes, notes,
archiving. Starting a session in one of its projects starts it there.

1. Run nebula-remote on both (`make install-service` on each).
2. Here, open **Settings → Machines** (or **New → Link a machine** on the
   map). Machines running nebula-remote on this network or your tailnet
   are listed under **Nearby**: tap **Link…** beside the one you want.
3. On that machine, open **Settings → Machines** and tap **Show a code**
   (or run `nebula-remote pair` there). Enter all of it here, three groups:
   `XXXX-XXXX-YYYY`.

Not listed? **Not listed? Type its address** takes `192.168.1.50`,
`mac.local` or its tailnet name, with the code.

Its projects get its name on the map, and an outline in its color
there, in the inbox and in the projects list, so the same project on two
machines is easy to tell apart. Each machine is given a color of its own when
it's linked; change it under **Color** in **Settings → Machines**. While it
can't be reached they're faded, as they last were. The link is one of that machine's
`nebula-remote devices`. **Unlink…** in Settings ends it from this side,
`nebula-remote revoke` from the other. A link can't be used to ask that
machine for a pairing code: those are made from its own page or terminal.

The code's last group is made from that machine's certificate authority.
Before the code leaves this machine, it checks the CA of whatever answered
at that address against it, so something answering in that machine's place
(a spoofed `mac.local`, a fake entry under Nearby) is refused and never sees
the code. From then on only a certificate that CA issued for that machine's
own id (`<id>.nebula-remote.invalid`, which each server adds to its own
certificate) is accepted, at any address. A phone can pair with the same
code; it needs only the first two groups.

**One phone for every machine.** Turn on **Send its notifications here too**
under a linked machine in **Settings → Machines**, and when a session there
needs you or finishes, the phones paired with this one hear it too, with that
machine's name in the title. Tapping it opens the session here. That machine's own settings come
first (its muted projects, your being at it), then this one's: while you're at
this PC they wait too. It's off until you turn it on, since a phone paired
with both machines would get everything twice, and both need a nebula-remote
that has it. One sent while this machine was off or out of reach arrives once
it's back, if it still stands.

**Where another machine's orchestrators may work.** Under **Settings →
Machines → Linked to this one**, each machine that was linked to this one has
a list of this one's projects. Its orchestrators may start workers only in the
ones you turn on, and none are on to begin with. It's set on the machine that
does the work, not from the other one's page. From a terminal here it's
`nebula-remote machines allow` and `deny`.

A worker started that way gets a branch of its own that didn't exist before,
and this machine's default harness and model. The other machine can read it,
send it messages and let go of it, not answer its questions or permission
prompts, and can't do any of that to a session it didn't start. It gets no new
worker while four of its own are going, or after twenty in an hour. This
limits its orchestrators, not the link: whoever can use that machine can still
open this one's sessions and terminals from its page. The session says which
task and machine it's for, and **Take it back** on its menu ends that.

To use it from the other side, see [one task on several
machines](#one-task-on-several-machines).

Link them both ways if you'd like to be able to open either one. On the
desktop the firewall rule in [Setup](#setup) already lets the Mac in. On the
Mac, allow incoming connections when macOS asks.

Each server announces itself on the LAN over mDNS (`_nebula-remote._tcp`,
on its LAN address only) and asks your tailnet's computers whether they
run it (`/api/hello` on 8443), so finding one needs UDP 5353 open for
multicast: ufw's default `before.rules` allows it. A linked machine that
turns up at another address (a new DHCP lease, or the LAN while Tailscale's
down) is followed there once it can't be reached where it was, and kept
once it's reached there. Being found grants nothing: linking still takes a
code from that machine, checked as above.

A linked machine is trusted with what you do to its own sessions, not with
this one (unless you [share rule sets](#rules) with it: then what it says is a
rule is one here). Its answers are served here as JSON, text or pictures only, under
this machine's sandbox policy, so nothing it sends runs as a page here. Its
items' ids must be plain ids, and they never take over one of this
machine's own ids or routes.

## Commands

| | |
|---|---|
| `nebula-remote pair` | Code + QR to pair a phone (at the Tailscale address when it's up), or to link another machine to this one |
| `nebula-remote devices` | List paired devices |
| `nebula-remote revoke <id>` | Unpair one (and drop its notifications) |
| `nebula-remote machines` | Machines linked to this one, and the projects here their orchestrators may work in (`allow` / `deny <machine> --project <name>`) |
| `nebula-remote group …` | Run by a group's orchestrator (see [Groups](#groups)) |
| `nebula-remote task …` | Start and run task orchestrators (see [Task orchestrators](#task-orchestrators)) |
| `nebula-remote overlaps [--project p] [--json]` | Files parallel branches both change (see [Overlaps](#overlaps)) |
| `nebula-remote rules …` | A project's rules and their hooks (see [Rules](#rules)) |
| `nebula-remote cert` | Reissue the HTTPS certificate (done automatically when an address changes) |
| `journalctl --user -u nebula-remote -f` | Server log |
| `make sync-nebula` | After `nebula upgrade`: rebuild against the new protocol |
| `make dev` | Run in the foreground |
| `make uninstall-service` | Stop and remove the service |

Data lives in `~/.local/share/nebula-remote/` (TLS cert, VAPID key, paired
device token hashes, linked machines and their tokens, which of their
notifications were sent on, the projects open to their orchestrators and the
workers they started, push subscriptions, notification settings, where
projects sit on the map and their labels, groups and their orchestrators' folders, projects' rules and each
session's rules report). The local CA is mkcert's, in
`~/.local/share/mkcert/`. Its private key never leaves the PC.
