use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use nebula_remote::api::{self, AppState};
use nebula_remote::auth::Auth;
use nebula_remote::cert::{self, CertPaths};
use nebula_remote::colors;
use nebula_remote::config;
use nebula_remote::discussion;
use nebula_remote::groups::{self, GroupStore};
use nebula_remote::hub::Hub;
use nebula_remote::config::Tailnet;
use nebula_remote::notify::Notifier;
use nebula_remote::orchestrator::{self, Setup};
use nebula_remote::presence::Presence;
use nebula_remote::remote;
use nebula_remote::rules;
use nebula_remote::transcript::Transcripts;
use nebula_remote::voice::Speaker;
use nebula_remote::workers;
use axum_server::tls_rustls::RustlsConfig;
use qrcode::render::unicode::Dense1x2;
use qrcode::QrCode;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_PORT: u16 = 8443;
/// How often to look for Tailscale coming up, while it isn't.
const TAILNET_CHECK: Duration = Duration::from_secs(60);

/// Drive nebula from a phone, on the LAN or a tailnet.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server (the default).
    Serve(ServeArgs),
    /// Print a one-time code and QR that pairs a phone.
    Pair(HostArgs),
    /// List paired devices.
    Devices,
    /// Unpair a device by id (or a unique prefix of it).
    Revoke { id: String },
    /// Machines linked to this one, and the projects here their
    /// orchestrators may start workers in: none until you allow them.
    Machines {
        #[command(subcommand)]
        command: Option<MachinesCommand>,
    },
    /// Reissue the HTTPS certificate for this machine's current addresses.
    Cert(HostArgs),
    /// nebula's orchestrator session, which coordinates every project.
    #[command(subcommand)]
    Orchestrator(OrchestratorCommand),
    /// A group of projects, for its orchestrator session to run: start a
    /// worker in one of them, and hear when it finishes. Groups themselves
    /// are made on the map.
    Group(GroupArgs),
    /// Task orchestrators: one per piece of work, as many as you like, in
    /// any project or a few. The global orchestrator starts them (`task
    /// new`); each runs its own workers with the rest.
    Task(TaskArgs),
    /// The files parallel checkouts of a project both change, and what the
    /// base changed under a branch since it left. Run it before starting
    /// workers, to keep their tasks off each other's files.
    Overlaps {
        /// The project's name or id (default: the calling session's; from an
        /// orchestrator, its group's projects, or every project).
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Review threads in the code view, for an agent to run: file a
    /// finding under the lines it's about, and answer the user's replies.
    /// Nothing is posted to GitHub.
    Review(ReviewArgs),
    /// A worktree's color on the map, so the worktrees that belong
    /// together (one feature across a group's projects) read as one.
    #[command(subcommand)]
    Color(ColorCommand),
    /// A project's rules: what every change to it must meet. Claude Code
    /// hooks put them in front of every agent working in the project (once
    /// per context: at its start and after compaction), and
    /// won't let a turn that changed code end until the agent has checked
    /// its work against each one (`rules report`). Rules are written on the
    /// map or the phone.
    #[command(subcommand)]
    Rules(RulesCommand),
}

#[derive(Subcommand)]
enum MachinesCommand {
    /// Let a linked machine's orchestrators start workers in a project here.
    Allow(MachineProjects),
    /// Stop them. Workers already there carry on as ordinary sessions.
    Deny(MachineProjects),
}

#[derive(clap::Args)]
struct MachineProjects {
    /// The machine's id or name, as `nebula-remote machines` lists it.
    machine: String,
    /// The project's name or id; repeat for several.
    #[arg(long = "project", value_name = "PROJECT", required = true)]
    projects: Vec<String>,
}

#[derive(Subcommand)]
enum RulesCommand {
    /// Record what you found checking your work against the project's
    /// rules: one line per rule, `r1 pass|fail|na: what you found`, as
    /// arguments or on stdin. Refused unless it answers every rule.
    Report {
        /// Your Claude session's id (the hook that asks for the report gives it).
        #[arg(long)]
        session: String,
        lines: Vec<String>,
    },
    /// The rules of the project this runs in.
    Show {
        #[arg(long)]
        json: bool,
    },
    /// Put the hooks into Claude Code's user settings (done on its own when
    /// a project gets its first rule).
    Install,
    /// Take the hooks out of Claude Code's user settings. Agents are no
    /// longer held to the rules until they're put back.
    Uninstall,
    /// Whether the hooks are in.
    Status,
    /// What Claude Code runs: `start` (SessionStart), `prompt`
    /// (UserPromptSubmit) or `stop` (Stop).
    #[command(hide = true)]
    Hook { event: HookEvent },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum HookEvent {
    Start,
    Prompt,
    Stop,
}

#[derive(Subcommand)]
enum ColorCommand {
    /// Color worktrees: a name `color list` shows (teal, pink…) or a hex
    /// color like #e5484d. Without a target, the calling session's worktree.
    Set {
        color: String,
        #[command(flatten)]
        target: ColorTarget,
    },
    /// Take worktrees' color off. Without a target, the calling session's
    /// worktree.
    Clear {
        #[command(flatten)]
        target: ColorTarget,
    },
    /// The worktrees with a color, and the names to pick from (free ones
    /// first).
    List {
        #[arg(long)]
        json: bool,
    },
}

#[derive(clap::Args)]
struct ColorTarget {
    /// A session: its worktree. Repeat for several.
    #[arg(long = "session", value_name = "ID")]
    sessions: Vec<String>,
    /// A worktree, by id. Repeat for several.
    #[arg(long = "worktree", value_name = "ID")]
    worktrees: Vec<String>,
    /// Every worktree on this branch: in --project, else (from a group's
    /// orchestrator) the group's projects, else every project. Repeat for
    /// several.
    #[arg(long = "branch", value_name = "NAME")]
    branches: Vec<String>,
    /// Where --branch looks: a project's name or id.
    #[arg(long)]
    project: Option<String>,
}

impl From<ColorTarget> for colors::Targets {
    fn from(t: ColorTarget) -> Self {
        Self { sessions: t.sessions, worktrees: t.worktrees, branches: t.branches, project: t.project }
    }
}

#[derive(clap::Args)]
struct ReviewArgs {
    /// The worktree's id (default: the calling session's, else the one
    /// this runs in).
    #[arg(long, global = true)]
    worktree: Option<String>,
    #[command(subcommand)]
    command: ReviewCommand,
}

#[derive(Subcommand)]
enum ReviewCommand {
    /// File a finding on some lines of a file, shown under them in the code
    /// view. The message is the words given, or what's piped in (Markdown).
    Comment {
        /// The file, relative to the worktree; `path:12-18` gives the lines too.
        #[arg(long)]
        file: String,
        /// A line or range as the file is on disk now: `12` or `12-18`.
        /// Without it, the comment is on the file as a whole.
        #[arg(long)]
        line: Option<String>,
        /// high, medium, low, nit or question.
        #[arg(long)]
        severity: Option<String>,
        /// A one-line summary.
        #[arg(long)]
        title: Option<String>,
        #[arg(trailing_var_arg = true)]
        body: Vec<String>,
    },
    /// Answer in a thread. The message is the words given, or what's piped in.
    Reply {
        thread: String,
        #[arg(trailing_var_arg = true)]
        body: Vec<String>,
    },
    /// The open threads (with --all, the resolved ones too).
    List {
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// One thread: its code and every message.
    Show { thread: String },
    /// Mark a thread resolved (or, with --reopen, open again).
    Resolve {
        thread: String,
        #[arg(long)]
        reopen: bool,
    },
}

#[derive(clap::Args)]
struct GroupArgs {
    /// The group's id or name (default: the group whose orchestrator runs this).
    #[arg(long, global = true)]
    group: Option<String>,
    #[command(subcommand)]
    command: GroupCommand,
}

#[derive(Subcommand)]
enum GroupCommand {
    /// The group's projects, and its workers with their status.
    Show {
        #[arg(long)]
        json: bool,
    },
    /// Start a worker on a task in one of the group's projects.
    Spawn {
        /// The project's name or id.
        #[arg(long)]
        project: String,
        /// Work on this branch, in its worktree (cut when there's none);
        /// without it, in the root checkout. Use one branch name for a
        /// feature across every project.
        #[arg(long)]
        branch: Option<String>,
        /// The session's name (default: it titles itself).
        #[arg(long)]
        name: Option<String>,
        /// Color its worktree on the map (a name `nebula-remote color
        /// list` shows, or #rrggbb): give one feature's workers one color.
        #[arg(long)]
        color: Option<String>,
        /// The task; several words need no quotes.
        #[arg(required = true, trailing_var_arg = true)]
        task: Vec<String>,
    },
    /// Coordinate a session that was started some other way.
    Adopt { session: String },
    /// Stop hearing about a worker.
    Release { session: String },
}

#[derive(clap::Args)]
struct TaskArgs {
    /// The task's id or name (default: the one the session running this leads).
    #[arg(long, global = true)]
    task: Option<String>,
    #[command(subcommand)]
    command: TaskCommand,
}

#[derive(Subcommand)]
enum TaskCommand {
    /// Start a task orchestrator: a session of its own that plans this task,
    /// starts and coordinates its workers, and hears when they finish. With
    /// --lead, the session running this does that itself.
    New {
        /// A short name for the task ("Login redirect", "Q3 cleanup").
        #[arg(long)]
        name: String,
        /// Keep it to this project (name or id); repeat for several. One on
        /// a linked machine is `name@machine`. Without it, it may work in
        /// any project on this machine.
        #[arg(long = "project", value_name = "PROJECT")]
        projects: Vec<String>,
        /// Its color on the map (a name `nebula-remote color list` shows,
        /// or #rrggbb); its workers' worktrees get it. Default: a free one.
        #[arg(long)]
        color: Option<String>,
        /// Lead the task from the session that runs this, which stays where
        /// it is, instead of starting an orchestrator. Prints how to lead.
        #[arg(long)]
        lead: bool,
        /// What it should do: its first prompt (with --lead, optional).
        /// Several words need no quotes; options go before them.
        #[arg(required_unless_present = "lead", trailing_var_arg = true)]
        brief: Vec<String>,
    },
    /// Every task orchestrator, with its workers.
    List {
        #[arg(long)]
        json: bool,
    },
    /// How to run the task: what `task new --lead` printed, to read again.
    Rules,
    /// The task's projects, and its workers with their status.
    Show {
        #[arg(long)]
        json: bool,
    },
    /// Start a worker on part of the task. Its worktree gets the task's color.
    Spawn {
        /// The project's name or id; `name@machine` for one on a linked
        /// machine, as `task show` lists it.
        #[arg(long)]
        project: String,
        /// Work on this branch, in its worktree (cut when there's none);
        /// without it, in the root checkout. On a linked machine it must be
        /// given, and new there.
        #[arg(long)]
        branch: Option<String>,
        /// The session's name (default: it titles itself).
        #[arg(long)]
        name: Option<String>,
        /// A color other than the task's own.
        #[arg(long)]
        color: Option<String>,
        /// What the worker should do; several words need no quotes.
        #[arg(required = true, trailing_var_arg = true)]
        work: Vec<String>,
    },
    /// One of the task's workers' recent conversation, on this machine or a
    /// linked one.
    Read {
        session: String,
        /// The most lines to show, from the end.
        #[arg(long, default_value_t = remote::READ_LINES)]
        lines: usize,
    },
    /// Send one of the task's workers a follow-up, on this machine or a
    /// linked one. Refused while it's waiting on the user.
    Send {
        session: String,
        #[arg(required = true, trailing_var_arg = true)]
        message: Vec<String>,
    },
    /// Coordinate a session that was started some other way.
    Adopt { session: String },
    /// Stop hearing about a worker.
    Release { session: String },
}

#[derive(Subcommand)]
enum OrchestratorCommand {
    /// Make the orchestrator session, once, in a folder of its own.
    Setup {
        /// Its folder (default: ~/projects/orchestrator).
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Send the orchestrator something you said; its answer is read aloud.
    Say {
        #[arg(required = true, trailing_var_arg = true)]
        text: Vec<String>,
    },
}

#[derive(clap::Args)]
struct HostArgs {
    /// Address the phone reaches this machine at (default: the LAN address).
    #[arg(long)]
    host: Option<IpAddr>,
    #[arg(long, default_value_t = DEFAULT_PORT)]
    port: u16,
}

#[derive(clap::Args)]
struct ServeArgs {
    #[command(flatten)]
    host: HostArgs,
    /// The built web app.
    #[arg(long, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../web/dist"))]
    web_dir: PathBuf,
    /// Where the phone can add repos from and create new projects
    /// (default: ~/projects).
    #[arg(long)]
    projects_dir: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    // A hook's stdout is its answer to Claude Code: nothing else may go there.
    if let Some(Command::Rules(RulesCommand::Hook { event })) = cli.command {
        let event = match event {
            HookEvent::Start => rules::hook::Event::Start,
            HookEvent::Prompt => rules::hook::Event::Prompt,
            HookEvent::Stop => rules::hook::Event::Stop,
        };
        rules::hook::run(event).await;
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "nebula_remote=info".into()),
        )
        .init();
    match cli.command.unwrap_or(Command::Serve(ServeArgs {
        host: HostArgs { host: None, port: DEFAULT_PORT },
        web_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../web/dist").into(),
        projects_dir: None,
    })) {
        Command::Serve(args) => serve(args).await,
        Command::Pair(args) => {
            let host = match config::tailnet().await {
                Some(tailnet) => tailnet.host(),
                None => host(&args)?.to_string(),
            };
            print_pairing(&Auth::new(), &host, args.port)?;
            Ok(())
        }
        Command::Devices => {
            let devices = Auth::new().devices();
            if devices.is_empty() {
                println!("no paired devices — run `nebula-remote pair`");
            }
            for d in devices {
                println!("{}  {}", d.id, d.name);
            }
            Ok(())
        }
        Command::Revoke { id } => {
            let device = Auth::new().revoke(&id)?;
            Notifier::load()?.forget_device(&device.id)?;
            println!("unpaired {} ({})", device.name, device.id);
            Ok(())
        }
        Command::Machines { command } => match command {
            None => workers::list_cli().await,
            Some(MachinesCommand::Allow(m)) => workers::open_cli(&m.machine, &m.projects, true).await,
            Some(MachinesCommand::Deny(m)) => workers::open_cli(&m.machine, &m.projects, false).await,
        },
        Command::Cert(args) => {
            let hosts = cert_hosts(host(&args)?, config::tailnet().await.as_ref());
            cert::issue(&CertPaths::new(), &hosts)
        }
        Command::Orchestrator(OrchestratorCommand::Setup { dir }) => {
            let dir = dir.unwrap_or_else(orchestrator::default_dir);
            match orchestrator::setup(&dir).await? {
                Setup::Existing(agent) => println!("the orchestrator is already set up: {} ({})", agent.name, agent.id),
                Setup::Created(id) => {
                    println!("made the orchestrator ({id}) in {}", dir.display());
                    println!("open it in nebula once: if Claude asks to trust the folder, say yes");
                }
            }
            Ok(())
        }
        Command::Orchestrator(OrchestratorCommand::Say { text }) => orchestrator::say(&text.join(" ")).await,
        Command::Group(args) => {
            let group = groups::resolve(args.group.as_deref())?;
            match args.command {
                GroupCommand::Show { json } => groups::show(&group, json).await,
                GroupCommand::Spawn { project, branch, name, color, task } => {
                    let spawn = groups::Spawn { project: &project, branch: branch.as_deref(), name: name.as_deref(), color: color.as_deref() };
                    groups::spawn(&group, spawn, &task.join(" ")).await
                }
                GroupCommand::Adopt { session } => groups::adopt(&group, &session).await,
                GroupCommand::Release { session } => groups::release_cli(&group, &session).await,
            }
        }
        Command::Task(args) => {
            let task = || -> Result<groups::Group> {
                let task = groups::resolve(args.task.as_deref())?;
                anyhow::ensure!(task.is_task(), "“{}” is a group: use `nebula-remote group`", task.name);
                Ok(task)
            };
            match args.command {
                TaskCommand::New { name, projects, color, lead, brief } => {
                    let how = groups::NewTask { name: &name, projects: &projects, color: color.as_deref(), brief: &brief.join(" "), lead };
                    groups::new_task_cli(how).await
                }
                TaskCommand::List { json } => groups::list_tasks_cli(json).await,
                TaskCommand::Rules => {
                    print!("{}", groups::rules(&task()?));
                    Ok(())
                }
                TaskCommand::Show { json } => groups::show(&task()?, json).await,
                TaskCommand::Spawn { project, branch, name, color, work } => {
                    let spawn = groups::Spawn { project: &project, branch: branch.as_deref(), name: name.as_deref(), color: color.as_deref() };
                    groups::spawn(&task()?, spawn, &work.join(" ")).await
                }
                TaskCommand::Adopt { session } => groups::adopt(&task()?, &session).await,
                TaskCommand::Release { session } => groups::release_cli(&task()?, &session).await,
                TaskCommand::Read { session, lines } => remote::read_cli(&task()?, &session, lines).await,
                TaskCommand::Send { session, message } => remote::send_cli(&task()?, &session, &message.join(" ")).await,
            }
        }
        Command::Overlaps { project, json } => nebula_remote::overlaps::cli(project.as_deref(), json).await,
        Command::Color(ColorCommand::Set { color, target }) => colors::set_cli(Some(&color), &target.into()).await,
        Command::Color(ColorCommand::Clear { target }) => colors::set_cli(None, &target.into()).await,
        Command::Color(ColorCommand::List { json }) => colors::list_cli(json).await,
        Command::Rules(command) => match command {
            RulesCommand::Report { session, lines } => rules::hook::report_cli(&session, &lines).await,
            RulesCommand::Show { json } => rules::hook::show_cli(json).await,
            RulesCommand::Install => {
                let changed = rules::install::ensure()?;
                let path = rules::install::status().settings;
                println!("{} {path}", if changed { "Put the rules' hooks into" } else { "The rules' hooks were already in" });
                Ok(())
            }
            RulesCommand::Uninstall => {
                let changed = rules::install::remove()?;
                let path = rules::install::status().settings;
                println!("{} {path}", if changed { "Took the rules' hooks out of" } else { "The rules' hooks weren't in" });
                if changed && rules::any() {
                    println!("Projects still have rules: the server puts the hooks back when it starts, or when a rule changes.");
                }
                Ok(())
            }
            RulesCommand::Status => {
                let status = rules::install::status();
                match (&status.error, status.installed) {
                    (Some(e), _) => println!("Can't tell: {e}"),
                    (None, true) => println!("The rules' hooks are in {}", status.settings),
                    (None, false) => println!("The rules' hooks aren't in {} (`nebula-remote rules install`)", status.settings),
                }
                for held in rules::all() {
                    let n = held.active.len();
                    println!("{} ({}): {n} rule{} on", held.project, held.root.display(), if n == 1 { "" } else { "s" });
                }
                Ok(())
            }
            RulesCommand::Hook { .. } => unreachable!("handled before logging starts"),
        },
        Command::Review(args) => {
            let wt = args.worktree.as_deref();
            match args.command {
                ReviewCommand::Comment { file, line, severity, title, body } => {
                    discussion::comment_cli(wt, discussion::NewFinding { file, lines: line, severity, title, body }).await
                }
                ReviewCommand::Reply { thread, body } => discussion::reply_cli(wt, &thread, &body).await,
                ReviewCommand::List { all, json } => discussion::list_cli(wt, all, json).await,
                ReviewCommand::Show { thread } => discussion::show_cli(wt, &thread).await,
                ReviewCommand::Resolve { thread, reopen } => discussion::resolve_cli(wt, &thread, reopen).await,
            }
        }
    }
}

fn host(args: &HostArgs) -> Result<IpAddr> {
    match args.host {
        Some(ip) => Ok(ip),
        None => config::lan_ip().context("finding this machine's LAN address (pass --host)"),
    }
}

fn cert_hosts(ip: IpAddr, tailnet: Option<&Tailnet>) -> Vec<String> {
    let name = config::hostname();
    // What machines linked to this one check, wherever they reach it.
    let mut hosts = vec![
        ip.to_string(),
        "localhost".into(),
        "127.0.0.1".into(),
        nebula_remote::peers::cert_name(&config::instance_id()),
    ];
    if !name.is_empty() {
        hosts.push(name.clone());
        hosts.push(format!("{name}.local"));
    }
    if let Some(tailnet) = tailnet {
        hosts.push(tailnet.ip.to_string());
        hosts.extend(tailnet.name.clone());
    }
    hosts
}

async fn serve(args: ServeArgs) -> Result<()> {
    let ip = host(&args.host)?;
    let port = args.host.port;
    let tailnet = config::tailnet().await;
    let certs = CertPaths::new();
    cert::ensure(&certs, &cert_hosts(ip, tailnet.as_ref()))?;
    if !args.web_dir.join("index.html").exists() {
        tracing::warn!(dir = %args.web_dir.display(), "web app not built — run `make web`");
    }

    let auth = Arc::new(Auth::new());
    let notifier = Arc::new(Notifier::load()?);
    let hub = Hub::new(
        notifier.clone(),
        auth.clone(),
        Arc::new(Transcripts::default()),
        Presence::start(),
        Speaker::start(),
        Arc::new(GroupStore::load()),
    );
    tokio::spawn(hub.clone().run());
    tokio::spawn(hub.clone().release_held());
    tokio::spawn(hub.clone().deliver_notes());
    tokio::spawn(hub.clone().scan_overlaps());
    tokio::spawn(hub.clone().watch_colors());
    tokio::spawn(hub.clone().watch_background());
    tokio::spawn(nebula_remote::outcome::digest::watch(hub.clone(), notifier.clone(), auth.clone()));
    tokio::spawn(nebula_remote::tidy::run());
    tokio::task::spawn_blocking(|| {
        rules::install::ensure_if_needed();
        rules::hook::prune();
    });

    let root_ca = cert::root_ca().context("reading mkcert's root CA")?;
    let peers = nebula_remote::peers::Peers::load();
    let discovery = nebula_remote::discover::Discovery::start(
        ip,
        port,
        &nebula_remote::discover::Hello::of_this_machine(&root_ca),
        peers.clone(),
    );
    // Stopping (systemd's SIGTERM, or Ctrl-C) takes the LAN announcement back first.
    tokio::spawn({
        let discovery = discovery.clone();
        async move {
            let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) else { return };
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            discovery.stop();
            std::process::exit(0);
        }
    });
    let state = AppState {
        hub,
        auth: auth.clone(),
        notifier,
        root_ca: Arc::new(root_ca),
        projects_dir: Arc::new(args.projects_dir.unwrap_or_else(|| {
            std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join("projects")
        })),
        tailnet_url: Default::default(),
        peers,
        discovery,
    };
    state.peers.start();
    tokio::spawn(nebula_remote::relay::run(
        state.hub.clone(),
        state.peers.clone(),
        state.notifier.clone(),
        state.auth.clone(),
    ));
    tokio::spawn(remote::watch(state.hub.clone(), state.peers.clone()));
    tokio::spawn(rules::sync::run(state.peers.clone()));
    let tailnet_url = state.tailnet_url.clone();
    let app = api::router(state, args.web_dir);
    let tls = RustlsConfig::from_pem_file(&certs.cert, &certs.key).await?;
    let addr = SocketAddr::new(ip, port);

    println!("nebula-remote on https://{addr}");
    if auth.devices().is_empty() {
        let host = tailnet.as_ref().map_or_else(|| ip.to_string(), Tailnet::host);
        print_pairing(&auth, &host, port)?;
    }
    tokio::spawn(serve_tailnet(app.clone(), tls.clone(), ip, port, tailnet_url));
    axum_server::bind_rustls(addr, tls)
        .serve(app.into_make_service())
        .await?;
    Ok(())
}

/// Serves on the tailnet address too, from whenever Tailscale is up: the
/// certificate is reissued to cover the tailnet name, and the LAN listener
/// shares it. Never binds a wildcard address (docker bridges).
async fn serve_tailnet(
    app: axum::Router,
    tls: RustlsConfig,
    lan: IpAddr,
    port: u16,
    url: Arc<parking_lot::RwLock<Option<String>>>,
) {
    let mut reported = false;
    loop {
        if let Some(tailnet) = config::tailnet().await {
            let hosts = cert_hosts(lan, Some(&tailnet));
            let certs = CertPaths::new();
            let issued = tokio::task::spawn_blocking(move || cert::ensure(&certs, &hosts)).await;
            let certs = CertPaths::new();
            match issued {
                Ok(Ok(())) => {
                    if let Err(e) = tls.reload_from_pem_file(&certs.cert, &certs.key).await {
                        tracing::warn!(error = %e, "couldn't load the reissued certificate");
                    }
                }
                Ok(Err(e)) => tracing::warn!(error = %e, "couldn't cover the tailnet name in the certificate"),
                Err(e) => tracing::warn!(error = %e, "certificate task failed"),
            }
            let public = format!("https://{}:{port}", tailnet.host());
            *url.write() = Some(public.clone());
            println!("nebula-remote on {public} (Tailscale)");
            let served = axum_server::bind_rustls(SocketAddr::new(tailnet.ip, port), tls.clone())
                .serve(app.clone().into_make_service())
                .await;
            *url.write() = None;
            if let Err(e) = served {
                tracing::warn!(error = %e, ip = %tailnet.ip, "couldn't serve on the tailnet address");
            }
        } else if !reported {
            reported = true;
            tracing::info!("Tailscale isn't up; serving on the LAN only (checking again every minute)");
        }
        tokio::time::sleep(TAILNET_CHECK).await;
    }
}

fn print_pairing(auth: &Auth, host: &str, port: u16) -> Result<()> {
    let root_ca = cert::root_ca().ok();
    let code = auth.new_pairing_code(None, root_ca.as_deref())?;
    let url = format!("https://{host}:{port}/pair#{code}");
    let qr = QrCode::new(url.as_bytes())?
        .render::<Dense1x2>()
        .quiet_zone(true)
        .build();
    println!("\n{qr}\nPair a phone: scan the code, or open {url}");
    println!("Pairing code {code} — works once, for 10 minutes.");
    // Linking another machine to this one takes the same code: its last
    // group tells that machine it reached this one.
    let fingerprint = root_ca.map(|ca| nebula_remote::peers::own_fingerprint(&ca)).unwrap_or_default();
    println!("To link another machine's nebula-remote to this one, enter this code and https://{host}:{port} in its Settings → Machines.");
    if !fingerprint.is_empty() {
        println!("This machine's fingerprint: {fingerprint}\n");
    } else {
        println!();
    }
    Ok(())
}
