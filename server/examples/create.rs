//! Dev tool: start a Claude session in a project's main worktree.
//! `create <project name> <model> <prompt…>` against whichever daemon
//! `NEBULA_RUNTIME_DIR` points at.
use nebula_core::{AgentKind, AgentRole, ClientRequest, ServerEvent};
use nebula_remote::daemon::rpc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (project, model, prompt) = (&args[0], &args[1], args[2..].join(" "));
    let (projects, worktrees) = rpc(ClientRequest::Subscribe, None, |e| match e {
        ServerEvent::Snapshot { projects, worktrees, .. } => Some((projects, worktrees)),
        _ => None,
    })
    .await?;
    let project = projects.iter().find(|p| &p.name == project).expect("no such project");
    let worktree = worktrees.iter().find(|w| w.project_id == project.id && w.is_main).expect("no main worktree");
    let req = ClientRequest::CreateAgent {
        req_id: 7,
        worktree: worktree.id.clone(),
        name: "test".into(),
        kind: AgentKind::Claude,
        custom_harness: None,
        model: Some(model.clone()),
        effort: None,
        auto_title: false,
        cloud_prompt: None,
        starting_prompt: Some(prompt),
        issue_url: None,
        role: AgentRole::Worker,
    };
    let created = rpc(req, Some(7), |e| match e {
        ServerEvent::Ack { req_id: 7, created } => Some(created),
        _ => None,
    })
    .await?;
    println!("{created:?}");
    Ok(())
}
