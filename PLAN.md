# nebula-remote — plan

Drive [nebula](https://github.com/AgentSystemLabs/nebula) from a phone: see every
session, get a push notification when one needs you or finishes, answer it, and
start new sessions and worktrees — all against the same daemon the desktop TUI
uses, so both always show the same tree.

## Decisions

| | |
|---|---|
| Phone | Android (Chrome) |
| Notifications | Web Push (VAPID) from the server, through a service worker |
| Reach | Home LAN, plus Tailscale for away from home — no router port forwarding |
| Location | `~/projects/nebula-remote` |

## Architecture

```
 Phone (Chrome PWA, HTTPS) ──LAN──▶ nebula-remote (this PC)    ──unix socket──▶ nebula daemon ◀── desktop TUI
        ▲                           Rust · axum · nebula-core                    (owns every PTY)
        └──── Web Push ◀────────────┘ on needs_feedback / finished
```

nebula-remote is just another client of the daemon socket
(`$XDG_RUNTIME_DIR/nebula/daemon.sock`, length-prefixed MessagePack). It
depends on `nebula-core` from the nebula repo, pinned to the tag of the
installed nebula, so the protocol types are the daemon's own.

### Server (`server/`, Rust)

- One long-lived `Subscribe` connection: `Snapshot` then `EntityUpserted` /
  `EntityRemoved` / `StatusChanged` deltas → in-memory tree.
- REST: projects, worktrees, sessions; create worktree (`CreateWorktree`), new
  session (`CreateAgent { starting_prompt }`), send a reply (`Input`, the same
  two-write paste + Enter the TUI's follow-up box uses), archive, restart,
  worktree check before delete (`CheckWorktree`).
- WebSocket per open terminal: `Attach` / `Output` / `Input` ↔ xterm.js.
- Conversation feed: the session's Claude transcript JSONL (`Agent.session_id`)
  rendered as chat; `ReadSession` as the fallback for other harnesses.
- Notifier: `StatusChanged` into `needs_feedback`, or `running → finished` →
  Web Push, debounced, tapping opens that session.
- TLS, device pairing, serves the built web app.
- Runs as a systemd user service; reconnects when the daemon restarts
  (`nebula reload` / `upgrade` drop every client).

### Web app (`web/`, Vite + React + TS + Tailwind, PWA)

- **Inbox** — needs-feedback first, then unseen finished, then running; grouped
  by project.
- **Session** — *Chat* tab (transcript, reply box, quick buttons: Yes / No /
  Esc / Continue) and *Terminal* tab (xterm.js + key bar: Esc, Tab, ↑ ↓, Enter,
  Ctrl-C, 1–3) for permission dialogs and menus.
- **New session** — project → worktree (existing / new branch / main) → harness
  & model → prompt; nebula's agent presets.
- **Worktrees** — list, create, delete with the dirty/ahead check.

### Security

The server can drive agents that run shell commands, so:

- Bind to the LAN address only (192.168.1.117 — give the PC a DHCP
  reservation), never `0.0.0.0` (docker bridges).
- HTTPS with a local CA from `mkcert`; install its root on the phone
  (Settings → Security → Encryption & credentials → Install a certificate →
  CA certificate). Needed anyway: service workers and Web Push require a
  secure origin.
- Pairing: the server prints a one-time code / QR; the phone trades it for a
  long-lived device token (httpOnly, SameSite=Strict cookie). Devices are
  listed and revocable. WebSocket upgrades check `Origin`.

## Phases

| Phase | Scope | Outcome |
|---|---|---|
| 0. Spike | Daemon client, handshake, snapshot, status stream; verify the risky assumptions | ✅ see findings below |
| 1. See + get notified | Server, TLS, pairing, inbox, chat view, Web Push | ✅ — setup in [README.md](README.md) |
| 2. Answer | Reply box, quick answers, live terminal, archive / restart | ✅ — see Phase 2 findings |
| 3. Start work | New session, new worktree, presets, add project | ✅ — see Phase 3 findings |
| 4. Polish | "At desk" mute, per-project mute, diff / PR view, Tailscale | ✅ — see Phase 4 findings |
| 5. Review PRs | Open pull requests per project, a PR's diff, and PR sessions that review them | ✅ — see Phase 5 findings |
| Groups | Projects grouped on the map, with an orchestrator that runs a feature across them | ✅ — see Groups findings |
| Task orchestrators | As many orchestrators as you like, one per piece of work, in any project or a few | ✅ — see Task orchestrator findings |
| Estimates | How long each session's current prompt is likely to take, on the map and the inbox | ✅ — see Estimates findings |
| Rules | A project's rules, held to by every Claude session in it through hooks, with each session's report on its card | ✅ — see Rules findings |
| Machines 1 | Link another machine's nebula-remote by address and pairing code: its sessions on this map, everything done to them forwarded there, terminals too | ✅ — see Machines findings |
| Machines 2 | Find machines on the LAN (mDNS) and the tailnet, instead of typing an address; a pairing code from the page | ✅ — see Machines findings |
| Machines 3 | One phone pairing for every machine (relay a linked machine's notifications); orchestrators starting workers on another machine | ✅ for task orchestrators — see Machines findings; groups and overlaps across machines not started |
| Next? | Voice replies (phone mic → text), read-aloud of answers | Not started |

## Phase 0 findings

- **Protocol** — `[u32 LE length][rmp-serde payload]`, `nebula-core::codec`.
  Handshake is `Hello { protocol_version }` → `HelloOk` or `Incompatible`.
  nebula 0.46.0 speaks protocol 51 and accepts ≥ 49.
- **Notification trigger is reliable** — nebula's status machine
  (`nebula-daemon/src/status.rs`) already folds permission prompts *and*
  `AskUserQuestion` dialogs into `needs_feedback`, and holds `running` while
  background subagents are still working, so a `finished` really is the end of
  the turn.
- **Terminal size is shared** — `Attach` resizes the PTY to the attaching
  client's grid and `Resize` is last-writer-wins. A phone attaching at its own
  width would reflow the desktop TUI. So the phone attaches at the PTY's
  *current* size (read from `TailOutput`'s `cols` / `rows`) and scrolls a
  full-size xterm.js. "Fit to phone" is opt-in: it borrows the PTY at the
  phone's grid and hands the old size back on leaving (unless something else
  resized it meanwhile). Chat is the default view.
- **Upgrades** — a nebula release that moves `MIN_COMPATIBLE_PROTOCOL` past
  ours makes the handshake fail with a clear message; `make sync-nebula`
  repins `nebula-core` to `nebula --version` and rebuilds.

Run the spike: `cargo run --example watch` (read-only — it never changes
daemon state).

## Phase 2 findings

Verified against real Claude Code 2.1.310 sessions, in an isolated nebula
daemon (`NEBULA_RUNTIME_DIR` / `NEBULA_DATA_DIR`) so no real session was
touched. Screens captured from Claude are the parser's test fixtures
(`server/fixtures/`).

- **Answering = keystrokes, verified.** The server rebuilds the screen
  (attach at the PTY's size, replay its 1 MB ring through `vt100`), finds the
  dialog by its `❯` cursor, moves with arrow keys, re-reads to confirm the
  cursor landed, then presses Enter. "Type something." takes the text typed
  over it. The phone sends the label it showed; a dialog that changed
  meanwhile is refused (409) rather than answered blind.
- **Dialogs differ.** Permission prompts are numbered with wrapping labels;
  questions have per-option descriptions and a rule before "Chat about this";
  multi-question asks end in an un-hinted review step; the folder-trust
  prompt is unnumbered and defaults to "No, exit". The prompt box also starts
  with `❯`, so a dialog needs a numbered list or a key hint under it.
- **Not every dialog is `needs_feedback`.** A session started in a new folder
  sits at the trust prompt while nebula still says `running` (no hook has
  fired yet). So the server watches every PTY that starts — new session or
  resume — until it reaches its prompt box; a dialog that stays up 8 s marks
  the session waiting (the phone shows it as "Needs you") and notifies. The
  open session page also polls a running session's screen.
- **Declining keeps nebula at `needs_feedback`** until the next message:
  Claude ends that turn without a Stop hook, suppresses `idle_prompt` after a
  keypress, and in this setup prints no OSC 9;4 progress (none of the live
  sessions did either). Same at the desk. Claude is asking "What should Claude
  do instead?", so the phone leaves it as waiting.
- **Answers are in the transcript**: `toolUseResult.answers` maps question
  text → the pick (several comma-joined, or the typed text). The chat marks
  the picked option.
- **Replies** are typed as nebula's follow-up box does: a bracketed paste only
  for several lines, Enter as its own write. A reply refuses while a dialog
  is open unless dismissed (Esc) first — keys would otherwise answer it.
- **Waking a stopped session**: attach with a size makes nebula resume it;
  the reply waits for the prompt box, whose top edge can carry the session
  title (`─── name ─`).
- **The transcript trails the status** by a moment at a turn's end; the chat
  re-reads 1.5 s after each status change.

## Phase 3 findings

Verified in the isolated daemon, through the phone UI (new session on the
main checkout, in a new worktree, delete with the check, add an existing repo
and a new one).

- **Harnesses come from nebula-core's own registry** (`harness::registry` over
  the `harnesses` / `custom_harnesses` settings), filtered by `<id>_enabled`;
  the form preselects the `<id>_model` / `<id>_effort` settings. No `nebula`
  CLI call, so the service's PATH doesn't matter. Codex and Cursor list no
  models (nebula reads theirs from the CLIs), so the form takes a typed id.
- **Presets** are read from nebula's `agent_presets.json`; the server composes
  prefix + task + postfix (blank-line separated, 16 KB cap) as the TUI does.
- **Names**: a session started without one gets the first free `agent-N` in
  its worktree plus `auto_title`, so the agent titles itself
  (`nebula rename`) like any TUI-made session.
- **Worktrees**: `CreateWorktree` fetches origin and runs the project's
  worktree hook before its Ack (up to ~60 s, so a 90 s timeout); spaces in a
  typed branch become hyphens, as `nebula worktree` does. nebula's refusals
  (existing branch, path in use) reach the phone as messages.
- **Deleting a worktree** shows `CheckWorktree` first and forces only after
  the user confirms what's lost. nebula's own managed hook file counts as an
  uncommitted change. The daemon announces only the worktree's removal (the
  store cascades its sessions silently), so the hub drops those sessions
  itself — likewise a removed project's worktrees.
- **Adding a project** offers the git checkouts in `--projects-dir`
  (default `~/projects`) that aren't projects yet — repo roots only, not
  worktree checkouts — and the server only registers a path from that list.
  A new project is a new folder there (`create_missing`: nebula makes it and
  `git init`s it); its name is restricted to `[A-Za-z0-9._-]`.

## Phase 4 findings

- **At the desk = recent input, unlocked.** Idle time comes from the
  compositor over Wayland's `ext-idle-notify`. Hyprland speaks version 2,
  whose input-only idle ignores inhibitors, so a video playing in a tab
  doesn't count as you being there. The lock state comes from
  `omarchy-shell lock isLocked`, since omarchy's lock screen sets no logind
  hint. With no compositor to ask, everything is sent.
- **Held, not dropped.** A notification raised while you're at the PC is held
  per session. Every 10 s, once you're away (or the setting is off), it is
  sent if it still stands: the session is still waiting, or its finish is
  still unseen. Answered or read at the desk means never sent. A muted project
  never notifies; muting is per nebula project id, kept in `prefs.json`.
- **Changes mirror nebula's own diff modal.** It uses git with
  `GIT_OPTIONAL_LOCKS=0`, so a status refresh never holds `index.lock` under
  an agent's commit. *Whole branch* compares the working tree with the
  merge-base of HEAD and the base nebula's delete check uses: the
  `worktree_base_branch` setting (origin's copy first), else `origin/HEAD`,
  else the main checkout's branch. *Uncommitted* is against HEAD. Untracked
  files are shown whole via `diff --no-index`. Patches are capped per file
  (2000 lines) and per answer (1.5 MB).
- **PRs come from `gh pr view`** in the worktree, with checks folded into
  passed / failed / pending. "No PR", no remote and a non-GitHub remote all
  read as no PR. Under the systemd service, `gh` reaches its keyring login
  through the user session's D-Bus.
- **Tailscale is a second listener, not a wildcard.** `tailscale status
  --json` gives the tailnet IPv4 and MagicDNS name. The server binds that
  address, polling every minute until Tailscale is up. It reissues the mkcert
  certificate to cover the name and reloads it for both listeners, so the
  phone, which already trusts the CA, needs nothing new.
- **One origin per phone.** The LAN and tailnet addresses are different
  origins, so each has its own cookie, service worker and push subscription.
  A phone on both would get every notification twice. *Switch to Tailscale*
  mints a pairing code tied to the device asking. Pairing with it at the
  tailnet address unpairs the old device and drops its push subscriptions.

## Phase 5 findings

Verified against a real repo's 37 open pull requests, and by starting PR
sessions in an isolated nebula daemon on a shared clone of it.

- **nebula already has PR sessions.** `CreatePrAgent` (what the TUI's OPEN
  PRS group sends) finds the project's worktree on the PR's head branch or
  cuts one, fetching the branch, or a fork's from `refs/pull/N/head`. It
  keeps the agent to that PR on every spawn through an appended system
  prompt, and every session on the PR shares the worktree. The phone sends
  the same request. The server asks GitHub for the URL and branch itself,
  never trusting the phone's. A fork's branch is `<owner>/<head>`, as nebula
  names it, so a fork's `main` never matches ours.
- **The list is one GraphQL query** through `gh api graphql`, which fills
  `{owner}`/`{repo}` in from the checkout, even inside a search string. It
  takes ~2 s for 100 PRs. `latestReviews` on every row added 5 s;
  `viewerLatestReview` gives your own review's state for nothing.
  "Waiting on you" is two searches in the same query: `review-requested:@me`
  includes your teams, and `user-review-requested:@me` is you by name.
  GitHub drops a request once it's answered. The checks are the rollup's
  one word, never the contexts, which time out on busy repos.
- **A PR's diff before any checkout** is `gh pr diff`, split by the same
  parser as the worktree view, so the phone shows it with the same list.
- **A PR session's branch is measured against the PR's base**, not
  nebula's. The Changes view passes it in once `gh pr view` has said, and
  starting a PR session also fetches that base, so a stale `origin/main`
  doesn't show main's own newer commits as the PR's. The line counts can
  still differ a little from GitHub's: it uses another diff algorithm.


## Groups findings

- **More than one orchestrator is fine.** nebula 0.46's daemon checks only
  that a caller's row has the orchestrator role; nothing makes it unique.
  So each group's orchestrator is an ordinary orchestrator session, in a
  folder of its own (`<data>/groups/<id>`, a git repo whose `.gitignore` is
  `*`). `orchestrator::find` (voice, `orchestrator setup`) skips the ones in
  group folders. The daemon would let a group's orchestrator act on any
  project: the group's limits come from its guidance and from
  `nebula-remote group spawn`, which refuses projects outside the group.
- **The folder is generated.** `CLAUDE.md` (from `orchestrator/GROUP.md`)
  imports `group.md`, the member list rewritten on every group change.
  `.claude/settings.json` lists the member checkouts as
  `additionalDirectories`, so the orchestrator reads both repos to write
  the contract without a prompt for each file. A running session reads the
  new list when told to (`group.md` says so), and its permissions on a
  restart.
- **Workers are tracked by nebula-remote, not nebula.** nebula records no
  parent for a spawned session. `group spawn` sends `OrchestratorSpawn`
  with the orchestrator as caller and writes one file per worker
  (`<data>/group-workers/<group>/<session>`): parallel spawns never race a
  shared file, and the server stays the only writer of `groups.json`.
- **Worker news is typed in between turns.** A worker's finish or wait
  (the same trigger as a phone notification, after the same 3 s settle)
  queues a note for its group. Every 3 s, notes go to an orchestrator that
  isn't running, waiting or stopped at a dialog, at most every 10 s, one
  line per worker (the latest), tagged `[group]`. The chat shows them as
  worker updates, not your messages.
- **Quiet while coordinating.** An orchestrator turn that answered a
  `[group]` note doesn't push "Done" while any worker is still running or
  waiting, or more news is queued; the one after they've all stopped does.
- **The map's list** puts a group's projects under one heading, and its
  orchestrator in the row at the top (name, state, a dot per worker). The
  orchestrator's folder project has no card or region of its own.
- **The canvas** draws a group as a dashed frame around its projects, with a
  header that selects and drags the whole group. A new group's projects are
  laid side by side under everything else, once; one that joins later goes to
  the right of them. Which projects each group was laid out with is kept in
  `map.json` beside the positions. When a member grows (its first worker's
  worktree adds a column) the members it now overlaps step right, or down if
  they sat below it (`spreadGroup`); that runs on size changes only, so it
  never fights a drag.
- **The orchestrator runs this server's binary.** Its shell's PATH comes
  from the user's profile, so the `nebula-remote` it finds first can be an
  older install than the build serving (a branch build in testing). So
  `group.md` names the server's own binary (`current_exe`), and the folder's
  allow list has a rule for that path too.
- **Startup dialogs skip the orchestrator.** A worker stopped at Claude's
  folder-trust prompt reaches the user (map, phone) but isn't queued as
  worker news: the orchestrator mustn't answer it, and its turn would only
  repeat what the user already sees.

## Task orchestrator findings

- **A task is a group of another kind.** Folder, worker files, worker news
  and quiet-while-coordinating are the groups' machinery, keyed by id. A
  task differs in four ways. Its projects may be none (any project) and
  may be shared with other tasks and with a group. It has a color that
  `task spawn` gives its workers' worktrees. Its brief is the
  orchestrator's first prompt. And the map doesn't gather its projects
  under a heading.
- **A file each, so the CLI can make one.** groups.json has one writer,
  the server. The global orchestrator starts tasks from its shell, so each
  task is `<data>/tasks/<id>.json`, which the CLI writes whole. The server
  reads the folder again on the color watcher's tick. Task ids start with
  `t`, and the folders sit beside the groups' (`<data>/groups/<id>`), so
  `orchestrator::find`, tidy and the map's hidden orchestrator projects
  treat them alike with no new cases.
- **A leader is a task's orchestrator without the role.** `task new --lead`
  stores the calling session (`NEBULA_AGENT_ID`) as the task's
  `orchestrator`, with `lead: true` and no folder. nebula refuses
  `nebula orchestrator …` from a session without the Orchestrator role, so
  its workers are started through the user's launch path instead. Only that
  session counts: once it's archived the task has no leader, and starting
  an orchestrator clears `lead`. TASK.md holds both texts: the parts between
  `<!-- orchestrator -->` and `<!-- leader -->` marks go to one of them.
- **Lines are measured in the list, worked out on the canvas.** The canvas
  (`canvas/links.ts`) gets each row's place from the layout's own sizes
  (`CARD_HEAD`, `ROW_H`), so lines follow a dragged project and nothing reads
  the DOM; rows that change height or order must change there too. For the
  list, `web/src/map/Links.tsx` finds the
  orchestrators and rows by their `data-` attributes and measures them again
  when the page's size changes, so a card can be any height. They run in the
  gaps between cards, and are drawn only for what's pointed at or open
  unless **Show all links** is on.
- **One orchestrator per worker.** Worker news goes to the first group or
  task tracking the session. So tracking a session (spawn, adopt,
  Coordinate) removes it from every other group's and task's workers.
- **Sessions started from the map join the task.** `POST /api/sessions`
  takes a `task`: it's checked against the task's projects before
  anything starts, then the session is tracked (so the orchestrator hears
  its news) and its worktree takes the task's color, as `task spawn` does.
  The root checkout is the exception: it's shared, so it stays uncolored.
  The session is started as the user's, not the orchestrator's, so it
  goes through the ordinary launch (harness, preset, issue, note).
- **A free color.** A new task takes the first palette color (gray aside)
  that no worktree and no other task has. Once every color is taken, it
  takes the least-used one.

## Map findings

- **Two maps, one shell.** The map was a canvas to pan, zoom and drag
  projects around on, then a list alone: projects by name, busy ones as
  cards, quiet ones as buttons, nothing to arrange. The list hid too much for
  someone who knows where they put things, so the canvas came back
  (`web/src/map/canvas/`) and the two are views of one page: the same bar,
  panel, menus, search and keys, and what's open stays open across a switch.
- **Folding hides the workers.** Most sessions are quiet at any moment, and
  the list folds those away, so an orchestrator with nobody at work seemed to
  have no sessions. Picking one now shows all it has (`linkedTo`), past the
  filter. Test the list with nearly everything idle.
- **Places are read before they're written.** A save sends every position, so
  `usePlaces` makes none until they've been read, and tries again when that
  fails. None are made while nebula is away either: groups come without their
  projects then, and would be laid out anew when they return.
- **One card per repo.** Projects of the same GitHub repo on this machine and
  linked ones share a card (`cards.ts`), and a label goes on all of them. Two
  clones on one machine stay apart.
- **Where you are is in the browser's history** (`nav.ts`): the view, the
  orchestrator, the project and what's selected. So Back closes a session,
  then a project, then an orchestrator's sessions, then the map, which is how a phone gets around.
- **Labels can't be edited until they've been read.** A save sends all of
  them, so one made after a failed read would drop the rest.

## Estimates findings


- **Turns are lopsided.** Across ~1,600 of the user's Claude turns (prompt
  to the agent's last reply): half are done in under 4 minutes, a quarter
  take over 15, one in ten over 40. So a few coarse sizes are enough to
  tell the quick fixes from the long hauls: quick (< 5 min), short (5–20),
  medium (20–45), long (45+).
- **The project's own history is the evidence.** Haiku alone sizes by how
  big a task sounds, and over-guesses on a repo where agents finish
  features in minutes. Shown that project's last 40 prompts with their real
  times (and its counts per size), it goes with what similar prompts took.
  Backtested by `examples/estimate.rs` on each project's last 40 turns,
  sized from only the history before each: nebula-remote 24/40 exact, 37/40
  within one size; clucking-mad 19/40 exact (always guessing its commonest
  size: 15/40), 35/40 within one. Long game features are undershot, which
  is why a turn that outruns its guess says so.
- **Short answers need the question.** "Yes, let's build it" takes as long
  as what it agrees to, so the agent's reply before the prompt goes along,
  from the transcript (nebula keeps only a clipped line of the prompt).
- **Transcripts are big.** One project here has 3.7 GB of them, and reading
  it whole took minutes. Only the last 32 MB of each of the 80 newest
  transcripts is read, message content stays unparsed JSON until a text
  block is wanted, and an unchanged file isn't read again: 1.5 s the first
  time. A transcript written to in the last 10 minutes may be mid-turn, so
  its last turn isn't counted.
- **Headless and bare.** `claude -p --tools "" --setting-sources ""
  --strict-mcp-config --no-session-persistence`, from a temp folder, with
  its own system prompt: no project CLAUDE.md or hooks, nothing written to
  `~/.claude/projects` to skew later history. About 2 s an answer, three at
  once at most. Only running sessions with a prompt from the last 6 hours
  are sized, once per prompt, so a server restart re-asks only for what's
  running.

## Outcome cards findings

- **What a Bash call's result says.** Claude marks a command that exited
  non-zero `is_error: true`, with `Exit code N` as the result's first line.
  An `is_error` without it is a refusal (a declined permission, a hook), so
  no verdict. Many runs pipe through `tail` or `grep`, which hide the exit
  code: there the verdict comes from the output (`test result: FAILED`,
  `error[E…`, `npm ERR!`, `--- FAIL`, "Tests 2 failed", an echoed
  `exit=101`). A grep that found nothing also exits 1, so a failed run with
  empty output whose last stage is a grep isn't called a failure.
- **Background runs settle later.** `run_in_background` answers at once
  ("Command running in background with ID: …"). The end arrives as a user
  message `<task-notification>` with `<tool-use-id>`, `<status>`
  (completed, failed, killed), a `<summary>` ending "(exit code N)" and an
  `<output-file>`. A large output comes back as `<persisted-output>` naming
  the file it was saved to, read from its tail.
- **One git and gh read per branch move.** A card's git and GitHub facts
  are cached per session, keyed by its last status change and a stamp of
  file sizes and mtimes (HEAD, index, reflog, packed-refs, the branch's ref
  and origin's), so an inbox of 50 finished sessions costs one stat pass
  each when nothing moved: 17 s cold, 0.3 s warm on this PC's 50. A
  session's own edits are read when it finishes (its status changed), but
  edits made after that, at the desk say, don't move the stamp until
  something is staged, so the diffstat is also re-read after 15 minutes; a
  PR in flux (checks running, no mergeable verdict yet) after 1 minute, an
  open one after 10, none after 30.
- **A detached HEAD has no PR.** `gh pr view` there says "not on any
  branch"; it's read as no PR, not an error.

## Rules findings

Verified with headless Claude Code 2.1.352 (`claude -p --settings` with the
hooks, in a throwaway repo and data folder), and by driving the hooks by
hand for the paths an agent rarely takes.

- **Hooks, not instructions.** A rule in CLAUDE.md is one more paragraph
  an agent can drift from. `SessionStart` returns the rules as
  `additionalContext` once per context: at startup, resume and `/clear`,
  and after compaction (`source: "compact"`), when an earlier copy may be
  gone. They were first sent on every `UserPromptSubmit`, which put a copy
  into the conversation per message (~70 tokens plus the rules each time).
  Stop's refusal lists them anyway when it matters. `UserPromptSubmit` now
  only marks the turn's start and prints nothing. `Stop` answers `{"decision": "block", "reason": …}` and the reason
  is what the agent reads next. Claude Code shows the user that refusal as
  "stop hook problem". Told the rules up front, the agent met them
  unprompted (a docstring, an empty-list guard). Refused, it re-read the
  file and filed the report, then ended.
- **User settings, the one place every session reads.** A worktree's
  `.claude/settings.local.json` is nebula's, written as the session spawns,
  so a hook put there could miss the session's start. The entries in
  `~/.claude/settings.json` are found again by their command
  (`nebula-remote … rules hook`). The file is rewritten with the user's
  keys in their order (serde_json's `preserve_order`), or left alone when it
  isn't plain JSON.
- **A failing hook must exit 0.** An older `nebula-remote` without `rules`
  exits 2 on the unknown subcommand, and to Claude Code exit 2 means block:
  every prompt refused, no turn ever ending. So the command is
  `[ -x bin ] || exit 0; bin rules hook stop || true`, and the binary prints
  nothing on stdout but its answer (logging isn't set up for `rules hook`).
- **"Changed code" is the worktree's content.** The working files are staged
  into a copy of the index (`GIT_INDEX_FILE`) and `git write-tree` names
  them. Untracked files count, ignored ones don't, and the real index and
  HEAD are untouched. A commit or push doesn't move it, so "verify, commit,
  push, open a PR" is checked once. Copying the index keeps git's stat cache,
  so only changed files are read.
- **The report names the code it saw.** It's accepted only if it answers
  every rule that's on, with a verdict and what was found, and it records
  the content id. A stop is let through when the turn left the code as it
  found it, or a report matches the code now and answers every rule as it
  reads now (a reworded rule asks again). Rule ids aren't reused, so an old
  report never answers a new rule. Three refusals in a row and the turn ends,
  marked unchecked, with a `systemMessage` to the user: an agent that can't
  run the command (no permission in `-p`) isn't kept going for ever.
- **The agent runs the binary the hook ran.** By name when that's the
  `~/.local/bin` link, so `Bash(nebula-remote rules report:*)` allows it;
  else by its path (a build being tried out), allowed by path too.
- **Shared sets are named by the project, not the other way round.** A
  project's rules file lists the ids of the sets it uses. A hook finds a
  session's project by the root in that file, so a project with only shared
  rules needs one anyway. The sets are in `rules/shared/sets.json`, a folder
  down so it isn't read as a project's.
- **Shared rules are `sr1`, not `s1`.** A report's line that starts with a
  rule's id is that rule's answer, and a note that wraps can start with "S3".
- **Synced sets are merged, not copied.** The machine with the link posts its
  sets to `/api/rule-sync` and folds in the answer, so one link works both
  ways. Per name, text and switch the later change wins (an edit is always
  later than what it was made on, whatever the clocks say), and deletions are
  kept (`gone`) and beat edits. `sr` numbers are each machine's own; rules
  match by `uid`. The 40-rule limit isn't applied to a merge: a refusal would
  leave the machines different. Off by default: it gives the other machine a
  way into the prompts of agents here.

## Machines findings

Verified with two isolated nebula daemons and two nebula-remote servers on
one PC (`NEBULA_RUNTIME_DIR` / `NEBULA_DATA_DIR` / `NEBULA_REMOTE_DATA`, a
stub `tailscale` so neither served on the tailnet): linking, a project
added on the other machine and a worktree made there through this one, a
note written there, its launch options, a shell opened there and typed into
through this server's WebSocket, the other server stopped and restarted,
a link revoked on the other side, linking both ways, and linking a machine
to itself. Then the map, Settings and the new-session form in headless
Chromium.

- **Forward the API, not the daemon socket.** Transcripts, git, files,
  notes, rules, diagrams and estimates are read from the disk of the machine
  the session runs on. Forwarding `/api` requests to that machine's own
  nebula-remote gets every feature for free, including ones added later; a
  remote daemon socket would have needed each of them rewritten.
- **Ids are ULIDs (groups: 40 random bits), so trees merge without
  renaming.** Each linked machine's tree is folded into this one's with
  `machine` on every item. A request is routed by the id after its first
  path segment (`/agents/{id}/…`, `/worktrees/{id}/…`), else by
  `project_id` / `worktree_id` / `task` / `projects` in the body of
  `POST /sessions`, `/worktrees` and `/groups`, else by `?machine=` (launch
  options, adding a project, prefs, the rules hooks). Anything else is this
  machine's. A body whose ids are on two machines is refused: a session,
  group or task works on one machine.
- **Linking is pairing.** The other machine's `nebula-remote pair` code is
  traded for a device token, so the link is one of its `devices` and
  `revoke` there ends it. Unlinking asks it to forget the token
  (`POST /api/me/unpair`); unreachable, `revoke` it there later.
- **Its CA is pinned when linked.** `/ca.crt` is fetched once without
  checking (trust on first use), and from then on only certificates that CA
  signed are accepted for that machine. The name a certificate was issued
  for isn't checked: the machine may be reached as `mac.local` or a tailnet
  name its certificate doesn't list, and its mkcert CA signs only for it.
  Both sides print the fingerprint (`pair` there, Settings → Machines here)
  to compare.
- **Terminals are joined byte for byte.** The browser's upgrade is sent on
  as an HTTP/1.1 upgrade (the client is HTTP/1.1 only for that), the other
  machine's `101` comes back with its `Sec-WebSocket-Accept`, and the two
  upgraded connections are copied into each other. No WebSocket library,
  and nothing re-framed.
- **Two machines can link each other.** A machine follows the other's
  `/api/events?local=1`, its own sessions only, and a forwarded request
  carries `x-nebula-remote-forwarded`, which is never forwarded again. So
  nothing echoes.
- **Unreachable keeps what it last sent, faded.** The stream is dead after
  45 s without its 15 s keep-alive; it's tried again after 1, 2, 4 … 30 s.
  A request meanwhile gets a 502 naming the machine. A `401` (unpaired there)
  drops its sessions and says to link it again.
- **A revoked device's event stream ends.** It used to run on until it
  reconnected, for phones too: the device was only checked when it opened.
  It's now checked at every change and every 30 s.
- **Per machine, still.** Tidy and Decisions show this machine's only, and
  "open in the editor" opens it on the machine the worktree is on.
  Notifications are each machine's own unless they're sent on (below).

### One phone for every machine (Machines 3, first part)

Verified the same way, with a push endpoint that decrypts what it's sent
standing in for each machine's phone, and sessions finishing and asking
through nebula's own hooks: nothing sent until it's turned on, nor for what
already stood then; a finish and a question sent on; this server restarted,
and stopped while a session finished; at the PC, one read meanwhile and one
not; turned off again; and a linked machine running the version before.

- **A list of what stands, not a message each.** The tree a linked machine
  streams (`/api/events?local=1`) gained `notices`: each session's last
  notification, for as long as the session still waits or its finish is
  unread. The stream sends the whole tree on reconnecting, so news from a gap
  arrives by itself, and what was dealt with meanwhile isn't on the list.
  Pages don't get it.
- **Its rules, then this one's.** A notice is listed only once that machine
  sent it, so its muted projects and your being at its desk have been
  applied. Here it waits while you're at this PC, like any other.
- **Once.** The time of each session's last notice sent is kept in
  `relayed.json`, and written before the push: a crash in between loses one
  instead of repeating it. Times are only checked for being the same, never
  compared with this machine's clock.
- **It says what, never where.** A linked machine picks the words: clipped,
  one line for the title, control characters and the ones that reverse text
  removed, its name added here. The address a tap opens is built here from the
  session's id, which must be a plain one in that machine's own tree. At most
  20 a minute are sent for one machine.
- **No new access.** The stream was already followed, and turning this on
  lets neither machine do anything on the other. The "while you were away"
  summary isn't sent on.

### Workers for another machine (Machines 3, second part)

What a machine lets a linked one's orchestrators do on it. Verified with two
isolated servers and nebulas, calling it with a real link's token: every
refusal below, with nothing made by any of them; the same start asked three
times at once; the asker hanging up halfway; Claude's own permission prompt
and question on the worker's screen; a second link reaching for the first's
worker; and the switches in headless Chromium.

- **The machine doing the work decides, and checks.** `/api/workers` is for
  linked machines only, and works in projects opened to that link:
  an empty file each, `<data>/linked-projects/<device>/<project>`. Opening one
  takes a person's device or the terminal here. `/api/machines/linked` refuses
  a machine's token and anything forwarded, and `/api/machines/*` is never
  sent on, so the other machine's page can't either.
- **Never on a branch that was here.** nebula checks out a branch that
  exists, unfinished work and all, so the branches here and origin's are
  looked at first, in any case of letters (a Mac's disk doesn't tell `Main`
  from `main`). A second worker may join a worktree cut for the same link.
- **Text from another machine never starts a line.** Claude Code runs a
  message that starts with `!` as a shell command, unasked, and one with `/`
  as a command. What a linked machine sends always goes under a line saying
  which task and machine it's from.
- **A start finishes on its own.** It runs apart from the request, one at a
  time, and is noted by the asker's request id, so hanging up or asking again
  leaves one worker, and a known one.
- **It limits orchestrators, not a link.** A link's token opens terminals
  here, so a process that reads it from `peers.json` over there can do what
  this doesn't allow. A link that can only ask for workers would stop that,
  and isn't built.

### One task on several machines (Machines 3, third part)

The side that asks. Verified with two isolated servers and nebulas, a
stand-in `claude` on each: a task with a project on both, started from the
API and from `task new`; workers started, read, messaged and let go of with
the commands; news from both reaching the orchestrator; this side off while a
worker finished; the other side off; a project closed under a running task; a
start whose answer was lost; a worker taken back there; the task ended; the
version before on the other side; and the page in headless Chromium.

- **The commands call the other machine themselves,** with the link in
  `peers.json` and its pinned CA. The server and the commands run as the same
  user, so a socket between them would guard nothing and be one more thing
  listening. The token is never printed.
- **News is state, not a message.** The machine doing the work keeps each
  worker's latest news in its file and lists it on the stream the other
  already follows, for that link alone. The asker notes the last it passed on
  (third line of the worker's file in `group-workers/`) before queueing it. So
  being off loses nothing, and a restart repeats nothing.
- **A task holds another machine's projects apart** (`remote`), so every check
  against its own `projects` still means this machine's. A task with only
  remote ones isn't one for "any project".
- **A lost answer doesn't lose a worker.** The same request id is sent once
  more, and a worker listed for a task here that the task doesn't know is
  taken on, if the task has a project on that machine.
- **What comes back is another machine's text.** One plain line in a `[group]`
  message, at most 30 pieces of news in ten minutes for one machine (the rest
  wait), and only for a task with a project there. Its ids must be plain and
  its own. The orchestrator is told a worker's words are a report, never an
  instruction. That's advice to a model: what limits it is what its machine
  lets it do.

### Finding machines (Machines 2)

Verified with three servers on one PC (two on the LAN address, one on
loopback), a stub `tailscale` printing a made-up tailnet for one of them,
and `avahi-browse` as an outside witness: each server found the others,
linking one found on the tailnet with a code made on its Settings page,
a code used twice, a linked machine restarted on another port, and every
server stopping.

- **mDNS on the LAN, asked on the tailnet.** Tailscale carries no
  multicast, so each server announces `_nebula-remote._tcp` with
  `mdns-sd` (TXT: its instance id, name and CA fingerprint) and the
  tailnet's online computers are asked for `/api/hello` on 8443, at most
  once a minute and only while Settings → Machines is open. Phones (`OS`
  android/iOS) aren't asked.
- **Announced on the LAN address only.** `mdns-sd` would otherwise answer
  on every interface, docker bridges and `tailscale0` included; it's
  limited to the interface the server listens on. `--host 0.0.0.0`
  announces the LAN address.
- **Taken back when it stops.** SIGTERM and Ctrl-C unregister the
  announcement first, so other machines drop it at once instead of when
  their caches run out (avahi saw none left).
- **The listener is a plain thread inside the runtime.** `mdns-sd` hands
  events over a blocking channel; the thread enters the tokio runtime,
  because following a machine that moved starts a task (without it, it
  panicked and stopped listening).
- **A linked machine is followed only once it can't be reached.** Every
  address a machine is seen at is kept (the last four). The link moves
  when the follower fails to connect there, or when it's seen somewhere
  new while unreachable. Never while it's reachable: a laptop linked by its
  tailnet address stays on it at home. Never when it answered refusing
  (unpaired). An address claimed by a fake announcement gets nowhere: the
  pinned CA has to sign what answers there before the token is sent.
- **A pairing code from the page.** Settings → Machines → **Show a code**
  (`POST /api/pair/code`, paired devices only, same-origin) makes the same
  one-use, ten-minute code `nebula-remote pair` does, so linking needs no
  terminal on either side. A phone can pair with it too.
- **`/api/hello` is public and says little:** the app, the machine's name,
  its instance id and CA fingerprint, all of them already in its mDNS
  announcement or `/ca.crt`.

### Security review (Machines 1 and 2)

A review of both phases found three problems, all in this branch's code,
fixed before merging. Each fix has a test, and each was checked again with
servers on one PC, one of them with a CA of its own (`CAROOT`) to stand in
for an impostor.

- **A spoofed machine could take the pairing code.** Nearby entries are
  whatever mDNS or `/api/hello` claims, and linking sent the code to the
  address it was given after fetching its CA unchecked. Anyone on the LAN or
  tailnet could announce a linked machine's public name and fingerprint at
  their own address, take the code and pair with the real machine (a shell
  there). Now a linking code carries a check group, 20 bits from the secret
  and the SHA-256 of the CA of the machine that made it. The linking side
  checks it against the CA it fetched before the code goes anywhere, and
  sends only the secret, to a server that CA vouches for. A stand-in with a
  CA of its own gets the check right one time in a million, and never sees
  the code. `/ca.crt` must hold exactly one certificate: a second one
  beside the real CA would have been trusted too.
- **A linked machine's answer could run as a page here.** Forwarded
  answers kept the other machine's `Content-Type` and CSP, and this origin
  holds this machine's own device cookie. A link to a forwarded URL in its
  transcript, answered with HTML, ran script here: shells on this machine.
  Now only JSON, event streams, plain text and raster images keep their
  type. SVG keeps its type but downloads when opened on its own, and
  anything else is an `application/octet-stream` download. Every answer gets
  `nosniff` and this machine's own sandbox CSP.
- **A linked machine could take over this machine's routes.** Routing by
  the second path segment of any route let it claim ids like `layout` or
  `nearby` (capturing `/map/layout`, which leaked every project id). Ids
  with `../` let a click on its item reach this machine's own endpoints
  (removing a project, unpairing the browser). Now only routes that take an
  id there (as axum matched them) route by it, and `/machines/*` never does.
  This machine's own ids always stay here (`Hub::owns`). A machine can't
  take over another's ids. Items whose ids aren't plain (`[A-Za-z0-9_-]`,
  up to 64) are left out of its tree.
- **Later: no pairing codes for a link.** Its token could make one, and pair
  a device that a `revoke` of the link left in place. `/pair/code` and
  `/handoff` now refuse a linked machine. A device doesn't say it's one, so
  it's noted (`<data>/linked-devices/<id>`) the first time it sends
  `x-nebula-remote-forwarded`, which every version's event stream does. A
  link still includes terminals: this closes the API's way, not a shell's.
- **Later: typed text is never keys.** Messages went into a session's
  terminal as they were, so an escape sequence in one could end the paste
  and press keys. `screen::send_message` and a dialog's typed answer now
  drop control characters, line breaks and tabs aside.
- **Hardening:** the pinned verifier used to accept any certificate from
  the pinned CA, for any name. That CA is mkcert's, which also signs every
  dev certificate made on that machine. Each server now adds
  `<instance>.nebula-remote.invalid` to its own certificate, and a linked
  machine is checked for exactly that name, at any address. A moved link's
  new address is saved only once it's reached there.

