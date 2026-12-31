//! HTTP surface: the JSON API under `/api`, the live tree as server-sent
//! events, and the built web app for everything else.

use crate::effort::EffortView;
use crate::auth::{Auth, Device, COOKIE};
use crate::changes::{self, Scope};
use crate::discussion::{self, Author, Discussion, Opening, Thread};
use crate::hub::Hub;
use crate::notes;
use crate::notify::{Notifier, Payload, Subscription};
use crate::peers::Peers;
use crate::prefs::Prefs;
use crate::presence::Desk;
use crate::screen::{self, Conflict, Dialog};
use crate::transcript::Item;
use axum::extract::ws::WebSocketUpgrade;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use crate::launch;
use nebula_core::{
    AgentId, AgentKind, ClientRequest, EntityId, ProjectId, ServerEvent, SessionRef, TerminalId, WorktreeCheck, WorktreeId,
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_stream::wrappers::WatchStream;
use tokio_stream::{Stream, StreamExt};
use tower_http::services::{ServeDir, ServeFile};

#[derive(Clone)]
pub struct AppState {
    pub hub: Arc<Hub>,
    pub auth: Arc<Auth>,
    pub notifier: Arc<Notifier>,
    pub root_ca: Arc<Vec<u8>>,
    /// Where repos that could become projects live, and new ones are made.
    pub projects_dir: Arc<PathBuf>,
    /// This server's address on the tailnet (`https://pc.tailnet.ts.net:8443`),
    /// once Tailscale is up.
    pub tailnet_url: Arc<RwLock<Option<String>>>,
    /// Other machines linked to this one: their sessions show here too.
    pub peers: Arc<Peers>,
    /// Other machines running nebula-remote, found on the LAN and tailnet.
    pub discovery: Arc<crate::discover::Discovery>,
}

pub fn router(state: AppState, web_dir: PathBuf) -> Router {
    // What lets another device in, or a linked machine do more: for
    // people's devices only.
    let people = Router::new()
        .route("/pair/code", post(pairing_code))
        .route("/handoff", post(handoff))
        .route("/machines/linked", get(linked_machines))
        .route("/machines/linked/{id}/project", post(open_project))
        .route_layer(middleware::from_fn_with_state(state.clone(), refuse_machines));
    let private = Router::new()
        .route("/me", get(me))
        .route("/me/unpair", post(unpair_me))
        .route("/machines", post(link_machine))
        .route("/machines/nearby", get(nearby_machines))
        .route("/machines/{id}/unlink", post(unlink_machine))
        .route("/machines/{id}/relay", post(relay_machine))
        .route("/machines/{id}/rules", post(share_rules))
        .route("/machines/{id}/color", post(color_machine))
        .route("/state", get(tree))
        .route("/events", get(events))
        .route("/agents/{id}/transcript", get(transcript))
        .route("/agents/{id}/seen", post(seen))
        .route("/agents/{id}/screen", get(screen_view))
        .route("/agents/{id}/choose", post(choose))
        .route("/agents/{id}/send", post(send))
        .route("/agents/{id}/keys", post(keys))
        .route("/agents/{id}/effort", get(effort).post(set_effort))
        .route("/agents/{id}/archive", post(archive))
        .route("/agents/{id}/restart", post(restart))
        .route("/agents/{id}/unarchive", post(unarchive))
        .route("/agents/{id}/delete", post(delete_agent))
        .route("/agents/{id}/rename", post(rename_agent))
        .route("/agents/{id}/take-back", post(take_back))
        .route("/agents/{id}/lead", post(lead_task))
        .route("/agents/{id}/terminal", get(terminal))
        .route("/agents/{id}/shells", get(background_shells))
        .route("/agents/{id}/shells/{shell}/output", get(background_shell_output))
        .route("/worktrees/{id}/terminals", post(new_shell))
        .route("/terminals/{id}/terminal", get(shell_terminal))
        .route("/terminals/{id}/rename", post(rename_shell))
        .route("/terminals/{id}/close", post(close_shell))
        .route("/launch", get(launch_options))
        .route("/sessions", post(new_session))
        .route("/projects", post(add_project))
        .route("/projects/candidates", get(project_candidates))
        .route("/projects/{id}/rename", post(rename_project))
        .route("/projects/{id}/remove", post(remove_project))
        .route("/projects/{id}/notes", get(project_notes).post(add_note))
        .route("/projects/{id}/notes/{note}", post(edit_note))
        .route("/projects/{id}/notes/{note}/delete", post(delete_note))
        .route("/projects/{id}/rules", get(project_rules).post(add_rule))
        .route("/projects/{id}/rules/{rule}", post(edit_rule))
        .route("/projects/{id}/rules/{rule}/delete", post(delete_rule))
        .route("/projects/{id}/rule-sets", post(new_rule_set))
        .route("/projects/{id}/rule-sets/{set}", post(use_rule_set))
        .route("/rule-sets/{set}", post(rename_rule_set))
        .route("/rule-sets/{set}/delete", post(delete_rule_set))
        .route("/rule-sets/{set}/rules", post(add_shared_rule))
        .route("/rule-sets/{set}/rules/{rule}", post(edit_shared_rule))
        .route("/rule-sets/{set}/rules/{rule}/delete", post(delete_shared_rule))
        .route("/rule-sync", post(sync_rule_sets).layer(DefaultBodyLimit::max(16 * 1024 * 1024)))
        .route("/rules/hooks", post(install_rule_hooks))
        .route("/projects/{id}/issues", get(project_issues))
        .route("/projects/{id}/issues/{number}", get(project_issue))
        .route("/projects/{id}/issues/{number}/image", get(project_issue_image))
        .route("/projects/{id}/prs", get(project_prs))
        .route("/projects/{id}/prs/{number}", get(project_pr))
        .route("/projects/{id}/prs/{number}/diff", get(project_pr_diff))
        .route("/projects/{id}/prs/{number}/image", get(project_pr_image))
        .route("/projects/{id}/prs/{number}/session", post(new_pr_session))
        .route("/worktrees", post(new_worktree))
        .route("/worktrees/{id}/check", get(check_worktree))
        .route("/worktrees/{id}/delete", post(delete_worktree))
        .route("/worktrees/{id}/changes", get(worktree_changes))
        .route("/worktrees/{id}/diagram", get(worktree_diagram).post(draw_worktree_diagram))
        .route("/worktrees/{id}/pr", get(worktree_pr))
        .route("/worktrees/{id}/open", post(open_worktree))
        .route("/worktrees/{id}/color", post(color_worktree))
        .route("/worktrees/{id}/files", get(worktree_files))
        .route(
            "/worktrees/{id}/file",
            get(worktree_file)
                .put(save_worktree_file)
                .layer(DefaultBodyLimit::max(crate::files::MAX_FILE_BYTES + 64 * 1024)),
        )
        .route("/worktrees/{id}/review", get(worktree_review).put(save_worktree_review))
        .route("/worktrees/{id}/discussion", get(worktree_discussion).post(ask_in_worktree))
        .route("/worktrees/{id}/discussion/clear", post(clear_discussion))
        .route("/worktrees/{id}/discussion/{thread}/reply", post(reply_in_thread))
        .route("/worktrees/{id}/discussion/{thread}/resolve", post(resolve_thread))
        .route("/worktrees/{id}/discussion/{thread}/delete", post(delete_thread))
        .route("/worktrees/{id}/discussion/{thread}/fix", post(fix_thread))
        .route("/map/layout", get(map_layout).post(save_map_layout))
        .route("/groups", post(new_group))
        .route("/groups/{id}", post(edit_group))
        .route("/groups/{id}/orchestrator", post(start_group_orchestrator))
        .route("/groups/{id}/workers", post(group_worker))
        .route("/groups/{id}/delete", post(delete_group))
        .route("/prefs", get(get_prefs).post(set_prefs))
        .route("/push/subscribe", post(subscribe))
        .route("/push/unsubscribe", post(unsubscribe))
        .route("/push/test", post(test_push))
        .merge(people)
        .merge(crate::workers::routes(state.clone()))
        .merge(crate::outcome::routes())
        .merge(crate::tidy::routes())
        .merge(crate::decisions::routes())
        // Paired first, then sent on if it's about another machine.
        .route_layer(middleware::from_fn_with_state(state.clone(), to_machine))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_device));
    let api = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/hello", get(hello))
        .route("/pair", post(pair))
        .route("/push/key", get(push_key))
        .merge(private)
        .fallback(|| async { StatusCode::NOT_FOUND });

    let app = ServeDir::new(&web_dir).fallback(ServeFile::new(web_dir.join("index.html")));
    Router::new()
        .nest("/api", api)
        .route("/ca.crt", get(ca_cert))
        .fallback_service(app)
        .layer(middleware::from_fn(same_origin_writes))
        .layer(middleware::from_fn(cache_policy))
        .with_state(state)
}

// -- middleware --

async fn require_device(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let device = cookie(req.headers(), COOKIE).and_then(|token| state.auth.device_for_token(&token));
    match device {
        Some(device) => {
            // Only another machine's server sends this, on all it sends:
            // its event stream is open whenever it's linked and running.
            if req.headers().contains_key(crate::peers::FORWARDED) {
                if let Err(e) = state.auth.mark_machine(&device) {
                    tracing::warn!(device = %device.id, error = %e, "couldn't note that a device is a linked machine");
                }
            }
            req.extensions_mut().insert(device);
            next.run(req).await
        }
        None => (StatusCode::UNAUTHORIZED, "not paired").into_response(),
    }
}

/// Refuses a linked machine's server. A pairing code made with its token
/// would pair a device that outlives the link, and what its orchestrators
/// may do here isn't its to say.
async fn refuse_machines(State(state): State<AppState>, Extension(device): Extension<Device>, req: Request, next: Next) -> Response {
    if req.headers().contains_key(crate::peers::FORWARDED) || state.auth.is_machine(&device.id) {
        tracing::warn!(device = %device.id, name = %device.name, path = %req.uri().path(), "refused a linked machine");
        return (StatusCode::FORBIDDEN, "a linked machine can't do that here: do it on this machine's own page").into_response();
    }
    next.run(req).await
}

/// The request is about a linked machine's session, worktree, project or
/// group (by the id in its path or body, or `?machine=`): it goes there.
async fn to_machine(State(state): State<AppState>, req: Request, next: Next) -> Response {
    if state.peers.is_empty() || req.headers().contains_key(crate::peers::FORWARDED) {
        return next.run(req).await;
    }
    let matched = req.extensions().get::<axum::extract::MatchedPath>().map(|m| m.as_str().to_string());
    let ours = |id: &str| state.hub.owns(id);
    let target = match state.peers.target(req.uri().path(), req.uri().query(), matched.as_deref(), ours) {
        Ok(target) => target,
        Err(e) => return e.into_response(),
    };
    if let Some(machine) = target {
        // A terminal is a GET, so the write check above it doesn't cover
        // it: checked here, as this machine's own terminals check it.
        let upgrade = req.headers().get(header::UPGRADE).is_some();
        if upgrade && !same_origin(req.uri(), req.headers()) {
            return (StatusCode::FORBIDDEN, "cross-origin terminal refused").into_response();
        }
        return state.peers.forward(&machine, req).await;
    }
    // A new session, worktree or group names its project in the body.
    if req.method() != Method::POST || !matches!(req.uri().path(), "/sessions" | "/worktrees" | "/groups") {
        return next.run(req).await;
    }
    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 1024 * 1024).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, "too big").into_response();
    };
    let target = match serde_json::from_slice::<serde_json::Value>(&bytes) {
        Ok(json) => state.peers.target_of_body(&json, |id: &str| state.hub.owns(id)),
        Err(_) => Ok(None),
    };
    let req = Request::from_parts(parts, axum::body::Body::from(bytes));
    match target {
        Ok(Some(machine)) => state.peers.forward(&machine, req).await,
        Ok(None) => next.run(req).await,
        Err(e) => e.into_response(),
    }
}

/// Writes must come from a page on this origin (the cookie is SameSite
/// Strict as well; this is the belt to its braces).
async fn same_origin_writes(req: Request, next: Next) -> Response {
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return next.run(req).await;
    }
    if !same_origin(req.uri(), req.headers()) {
        return (StatusCode::FORBIDDEN, "cross-origin write refused").into_response();
    }
    next.run(req).await
}

fn same_origin(uri: &Uri, headers: &HeaderMap) -> bool {
    // HTTP/2 carries the host as the URI's authority, HTTP/1.1 as a header.
    let host = uri
        .authority()
        .map(|a| a.as_str())
        .or_else(|| headers.get(header::HOST).and_then(|h| h.to_str().ok()));
    let origin = headers.get(header::ORIGIN).and_then(|h| h.to_str().ok());
    match (host, origin) {
        (Some(host), Some(origin)) => origin.strip_prefix("https://") == Some(host),
        _ => false,
    }
}

/// Hashed build assets are immutable; everything else (the HTML shell, the
/// service worker, the manifest) is revalidated so a rebuild shows at once.
async fn cache_policy(req: Request, next: Next) -> Response {
    let immutable = req.uri().path().starts_with("/assets/");
    let mut res = next.run(req).await;
    let value = if immutable { "public, max-age=31536000, immutable" } else { "no-cache" };
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    res
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| {
            let (k, v) = pair.trim().split_once('=')?;
            (k == name).then(|| v.to_string())
        })
}

// -- handlers --

pub(crate) type ApiResult<T> = Result<T, (StatusCode, String)>;

pub(crate) fn bad(e: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, e.to_string())
}

pub(crate) fn failed(e: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::BAD_GATEWAY, e.to_string())
}

#[derive(Deserialize)]
struct PairRequest {
    code: String,
    name: String,
}

async fn pair(State(state): State<AppState>, Json(body): Json<PairRequest>) -> ApiResult<Response> {
    let (device, token, replaced) = state.auth.pair(&body.code, &body.name).map_err(bad)?;
    tracing::info!(device = %device.id, name = %device.name, "paired a device");
    if let Some(old) = replaced {
        tracing::info!(device = %old.id, name = %old.name, "unpaired the device it replaces");
        state.notifier.forget_device(&old.id).map_err(failed)?;
    }
    let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=315360000");
    Ok(([(header::SET_COOKIE, cookie)], Json(DeviceView::from(&device))).into_response())
}

#[derive(Serialize)]
struct DeviceView {
    id: String,
    name: String,
}

impl From<&Device> for DeviceView {
    fn from(d: &Device) -> Self {
        Self { id: d.id.clone(), name: d.name.clone() }
    }
}

#[derive(Serialize)]
struct Me {
    #[serde(flatten)]
    device: DeviceView,
    tailnet_url: Option<String>,
    machine: MachineInfo,
}

/// This machine, as another one linking to it sees it.
#[derive(Serialize)]
struct MachineInfo {
    name: String,
    /// This server's own id: a machine can't link to itself, or twice.
    instance: String,
    /// Its CA's fingerprint, to compare with what a linked machine shows.
    fingerprint: String,
}

async fn me(State(state): State<AppState>, Extension(device): Extension<Device>) -> Json<Me> {
    Json(Me {
        device: DeviceView::from(&device),
        tailnet_url: state.tailnet_url.read().clone(),
        machine: MachineInfo {
            name: crate::config::machine_name(),
            instance: crate::config::instance_id(),
            fingerprint: crate::peers::own_fingerprint(&state.root_ca),
        },
    })
}

/// Unpairs the device asking: a machine linked to this one, unlinking.
async fn unpair_me(State(state): State<AppState>, Extension(device): Extension<Device>) -> ApiResult<StatusCode> {
    state.auth.revoke(&device.id).map_err(failed)?;
    state.notifier.forget_device(&device.id).map_err(failed)?;
    tracing::info!(device = %device.id, name = %device.name, "a device unpaired itself");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct LinkMachine {
    address: String,
    code: String,
}

/// Links another machine's nebula-remote, with a code from `nebula-remote
/// pair` there.
async fn link_machine(State(state): State<AppState>, Json(body): Json<LinkMachine>) -> ApiResult<Json<crate::peers::MachineView>> {
    let machine = state.peers.link_machine(&body.address, &body.code).await.map_err(|e| bad(format!("{e:#}")))?;
    Ok(Json(machine))
}

/// What this server is, to anyone who asks: how another machine looking
/// for nebula-remote on the tailnet tells it's one, and which.
async fn hello(State(state): State<AppState>) -> Json<crate::discover::Hello> {
    Json(crate::discover::Hello::of_this_machine(&state.root_ca))
}

#[derive(Deserialize, Default)]
struct NearbyQuery {
    /// Ask the tailnet again now, instead of using its last answers.
    fresh: Option<String>,
}

async fn nearby_machines(State(state): State<AppState>, Query(q): Query<NearbyQuery>) -> Json<serde_json::Value> {
    let found = state.discovery.nearby(q.fresh.is_some()).await;
    Json(serde_json::json!({ "machines": found }))
}

#[derive(Serialize)]
struct PairingCode {
    code: String,
    expires_at: i64,
    /// Where this machine is reached: its LAN address, and its tailnet one
    /// while Tailscale is up.
    urls: Vec<String>,
}

/// A pairing code, made from the page: what another machine links this one
/// with (or a phone pairs with), without a terminal here.
async fn pairing_code(State(state): State<AppState>, Extension(device): Extension<Device>) -> ApiResult<Json<PairingCode>> {
    let code = state.auth.new_pairing_code(None, Some(&state.root_ca)).map_err(failed)?;
    tracing::info!(device = %device.name, "made a pairing code from the page");
    let mut urls = vec![state.discovery.url.clone()];
    urls.extend(state.tailnet_url.read().clone());
    Ok(Json(PairingCode { code, expires_at: crate::config::now_ms() + crate::auth::CODE_TTL_MS, urls }))
}

async fn unlink_machine(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    state.peers.unlink(&id).await.map_err(|e| (StatusCode::NOT_FOUND, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct RelayMachine {
    on: bool,
}

/// Whether a linked machine's notifications are sent to this one's phones.
async fn relay_machine(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<RelayMachine>) -> ApiResult<StatusCode> {
    if !state.peers.set_relay(&id, body.on).map_err(failed)? {
        return Err((StatusCode::NOT_FOUND, "no such machine".into()));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Keeps the shared rule sets the same on a linked machine and here, or stops.
async fn share_rules(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<RelayMachine>) -> ApiResult<StatusCode> {
    if !state.peers.set_rules(&id, body.on).map_err(failed)? {
        return Err((StatusCode::NOT_FOUND, "no such machine".into()));
    }
    crate::rules::shared::touch();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct MachineColor {
    /// A palette name or a hex color.
    color: String,
}

/// Changes what a linked machine's projects are outlined in.
async fn color_machine(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<MachineColor>) -> ApiResult<StatusCode> {
    let color = crate::colors::parse(&body.color).map_err(bad)?;
    if !state.peers.set_color(&id, color).map_err(failed)? {
        return Err((StatusCode::NOT_FOUND, "no such machine".into()));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The machines linked to this one, and the projects open to each one's
/// orchestrators.
async fn linked_machines(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "machines": crate::workers::linked(&state) }))
}

#[derive(Deserialize)]
struct OpenProject {
    project: String,
    open: bool,
}

/// Opens one of this machine's projects to a linked machine's
/// orchestrators, or closes it.
async fn open_project(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<OpenProject>) -> ApiResult<StatusCode> {
    let Some(machine) = state.auth.machines().into_iter().find(|d| d.id == id) else {
        return Err((StatusCode::NOT_FOUND, "no such linked machine: it may have been unpaired".into()));
    };
    // One that's gone can still be closed.
    if body.open && !state.hub.work_projects().iter().any(|(p, _)| p.as_str() == body.project) {
        return Err((StatusCode::NOT_FOUND, "no such project".into()));
    }
    state.auth.open_project(&machine.id, &body.project, body.open).map_err(bad)?;
    tracing::info!(machine = %machine.name, project = %body.project, open = body.open, "changed where a linked machine's orchestrators may work");
    // It's told on the stream it follows.
    state.hub.groups_changed();
    Ok(StatusCode::NO_CONTENT)
}

/// Moves this device to the tailnet address: a pairing code that unpairs
/// this device once the phone has paired there.
async fn handoff(State(state): State<AppState>, Extension(device): Extension<Device>) -> ApiResult<Json<serde_json::Value>> {
    let base = state.tailnet_url.read().clone().ok_or_else(|| bad("Tailscale isn't running on your PC"))?;
    let code = state.auth.new_pairing_code(Some(&device.id), None).map_err(failed)?;
    Ok(Json(serde_json::json!({ "url": format!("{base}/pair#{code}") })))
}

#[derive(Serialize)]
struct PrefsView {
    #[serde(flatten)]
    prefs: Prefs,
    desk: Desk,
}

async fn get_prefs(State(state): State<AppState>) -> Json<PrefsView> {
    Json(PrefsView { prefs: state.hub.prefs(), desk: state.hub.desk().await })
}

async fn set_prefs(State(state): State<AppState>, Json(prefs): Json<Prefs>) -> ApiResult<Json<PrefsView>> {
    state.hub.set_prefs(prefs).map_err(bad)?;
    Ok(get_prefs(State(state)).await)
}

#[derive(Deserialize, Default)]
struct TreeQuery {
    /// This machine's own sessions only, without its linked machines': what
    /// a machine linked to this one follows, so two linked both ways don't
    /// echo each other's.
    local: Option<String>,
}

/// The tree: this machine's, with its linked machines' folded in. A linked
/// machine asks for the first alone, and gets what's its own here with it.
fn full_view(state: &AppState, local: bool, device: &Device) -> serde_json::Value {
    let mut view = serde_json::to_value(state.hub.view()).unwrap_or_default();
    if local {
        if state.auth.is_machine(&device.id) {
            view["link"] = serde_json::to_value(crate::workers::for_link(&state.hub, &state.auth, device)).unwrap_or_default();
        }
        return view;
    }
    if let Some(fields) = view.as_object_mut() {
        fields.remove("notices");
    }
    if state.peers.is_empty() {
        view
    } else {
        state.peers.merge(view)
    }
}

async fn tree(State(state): State<AppState>, Extension(device): Extension<Device>, Query(q): Query<TreeQuery>) -> Json<serde_json::Value> {
    Json(full_view(&state, q.local.is_some(), &device))
}

/// The whole tree on connect and again after every change. It is a few KB,
/// and a phone that slept just takes the next one instead of replaying
/// deltas. It ends once its device is unpaired (checked at every change, and
/// every 30 s), so a revoked phone or linked machine stops seeing it.
async fn events(
    State(state): State<AppState>,
    Extension(device): Extension<Device>,
    Query(q): Query<TreeQuery>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let local = q.local.is_some();
    // true: something changed; false: only time to check the device.
    let ours = WatchStream::new(state.hub.changes()).map(|_| true);
    let changes: std::pin::Pin<Box<dyn Stream<Item = bool> + std::marker::Send>> = if local {
        Box::pin(ours)
    } else {
        Box::pin(ours.merge(WatchStream::new(state.peers.changes()).map(|_| true)))
    };
    let checks = tokio_stream::wrappers::IntervalStream::new(tokio::time::interval(std::time::Duration::from_secs(30))).map(|_| false);
    let auth = state.auth.clone();
    let id = device.id.clone();
    let stream = changes
        .merge(checks)
        .take_while(move |_| auth.devices().iter().any(|d| d.id == id))
        .filter(|changed| *changed)
        .map(move |_| {
            let json = serde_json::to_string(&full_view(&state, local, &device)).unwrap_or_default();
            Ok(Event::default().event("state").data(json))
        });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum TranscriptView {
    Chat { items: Vec<Item>, truncated: bool },
    Text { text: String },
}

pub(crate) async fn transcript(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<TranscriptView>> {
    let id = AgentId::from(id);
    let agent = state.hub.agent(&id).ok_or((StatusCode::NOT_FOUND, "no such session".into()))?;
    if agent.kind == AgentKind::Claude {
        if let Some(sid) = state.hub.fresh_session_id(&id).await {
            let transcripts = state.hub.transcripts.clone();
            let conversation = tokio::task::spawn_blocking(move || transcripts.read(&sid))
                .await
                .map_err(failed)?;
            if let Some(c) = conversation {
                return Ok(Json(TranscriptView::Chat { items: c.items, truncated: c.truncated }));
            }
        }
    }
    // Other harnesses, or a session that hasn't written a transcript yet:
    // the daemon's own read of it (ANSI-stripped scrollback).
    let req = ClientRequest::ReadSession { req_id: 1, target: id.to_string(), max_lines: 400 };
    let text = crate::daemon::rpc(req, Some(1), |event| match event {
        ServerEvent::SessionText { text, .. } => Some(text),
        _ => None,
    })
    .await
    .map_err(failed)?;
    Ok(Json(TranscriptView::Text { text }))
}

/// The shells a Claude session has running in the background.
async fn background_shells(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Vec<crate::shells::ShellView>>> {
    let id = AgentId::from(id);
    let agent = state.hub.agent(&id).ok_or((StatusCode::NOT_FOUND, "no such session".into()))?;
    if agent.kind != AgentKind::Claude {
        return Ok(Json(Vec::new()));
    }
    let Some(sid) = agent.session_id.clone() else { return Ok(Json(Vec::new())) };
    let transcripts = state.hub.transcripts.clone();
    let running = tokio::task::spawn_blocking(move || {
        transcripts.shells(&sid).map(|shells| crate::shells::running(&sid, shells)).unwrap_or_default()
    })
    .await
    .map_err(failed)?;
    Ok(Json(running))
}

#[derive(Deserialize)]
struct OutputQuery {
    from: Option<u64>,
}

#[derive(Serialize)]
struct ShellOutput {
    #[serde(flatten)]
    output: crate::shells::Output,
    running: bool,
}

/// What a background shell has printed: its tail, then what follows `from`.
async fn background_shell_output(
    State(state): State<AppState>,
    Path((id, shell)): Path<(String, String)>,
    Query(q): Query<OutputQuery>,
) -> ApiResult<Json<ShellOutput>> {
    let id = AgentId::from(id);
    let agent = state.hub.agent(&id).ok_or((StatusCode::NOT_FOUND, "no such session".into()))?;
    let gone = || (StatusCode::NOT_FOUND, "no such shell".to_string());
    let sid = agent.session_id.clone().filter(|_| agent.kind == AgentKind::Claude).ok_or_else(gone)?;
    let transcripts = state.hub.transcripts.clone();
    let read = tokio::task::spawn_blocking(move || {
        // Only a shell this session's transcript started; never a path from the request.
        let found = transcripts.shells(&sid)?.into_iter().rev().find(|s| s.task_id == shell)?;
        let output = crate::shells::read_output(&sid, &found, q.from).ok()?;
        Some(ShellOutput { output, running: crate::shells::is_running(&sid, &found) })
    })
    .await
    .map_err(failed)?;
    read.map(Json).ok_or_else(gone)
}

async fn seen(Path(id): Path<String>) -> ApiResult<StatusCode> {
    crate::daemon::send_only(ClientRequest::MarkAgentSeen { id: AgentId::from(id) })
        .await
        .map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

/// An action's failure: a refusal the phone can show (409), or a fault.
pub(crate) fn action_failed(e: anyhow::Error) -> (StatusCode, String) {
    match e.downcast_ref::<Conflict>() {
        Some(conflict) => (StatusCode::CONFLICT, conflict.to_string()),
        None => failed(e),
    }
}

/// The agent behind a path id, when the tree knows it.
fn known(state: &AppState, id: String) -> ApiResult<AgentId> {
    let id = AgentId::from(id);
    match state.hub.agent(&id) {
        Some(_) => Ok(id),
        None => Err((StatusCode::NOT_FOUND, "no such session".into())),
    }
}

#[derive(Serialize)]
struct ScreenView {
    alive: bool,
    lines: Vec<String>,
    dialog: Option<Dialog>,
}

async fn screen_view(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<ScreenView>> {
    let id = known(&state, id)?;
    let view = match screen::read(&id).await.map_err(failed)? {
        Some((lines, dialog)) => ScreenView { alive: true, lines, dialog },
        None => ScreenView { alive: false, lines: Vec::new(), dialog: None },
    };
    Ok(Json(view))
}

#[derive(Deserialize)]
struct Choose {
    index: usize,
    /// The label the phone showed for that option.
    label: String,
    text: Option<String>,
}

async fn choose(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<Choose>) -> ApiResult<StatusCode> {
    let id = known(&state, id)?;
    screen::choose(&id, body.index, &body.label, body.text.as_deref())
        .await
        .map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Send {
    text: String,
    #[serde(default)]
    dismiss: bool,
}

async fn send(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<Send>) -> ApiResult<StatusCode> {
    let id = known(&state, id)?;
    let text = body.text.trim_end();
    if text.trim().is_empty() {
        return Err(bad("empty message"));
    }
    screen::send_message(&id, text, body.dismiss).await.map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Keys {
    data: String,
}

async fn keys(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<Keys>) -> ApiResult<StatusCode> {
    let id = known(&state, id)?;
    screen::keys(&id, body.data.as_bytes()).await.map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The effort level a session is on, and those it can switch to: none when
/// it can't be switched from here.
async fn effort(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<EffortView>> {
    let id = known(&state, id)?;
    Ok(Json(EffortView::of(&state, &id).await.map_err(failed)?))
}

#[derive(Deserialize)]
struct SetEffort {
    level: String,
}

async fn set_effort(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<SetEffort>) -> ApiResult<StatusCode> {
    let id = known(&state, id)?;
    if !state.hub.agent(&id).is_some_and(|a| crate::effort::levels(&a).contains(&body.level)) {
        return Err(bad("this session has no such effort level"));
    }
    tracing::info!(agent = %id, level = %body.level, "switching effort");
    // On a task of its own: a phone that goes away halfway would otherwise
    // leave Claude's picker open over the prompt.
    tokio::spawn(async move { crate::effort::switch(&id, &body.level).await })
        .await
        .map_err(failed)?
        .map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn archive(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let id = known(&state, id)?;
    crate::daemon::acked(ClientRequest::ArchiveAgent { req_id: 1, id }, 1).await.map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Takes a session back from the linked machine whose orchestrator leads
/// it: it carries on, as this machine's own.
async fn take_back(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let id = known(&state, id)?;
    crate::workers::let_go(id.as_str()).map_err(failed)?;
    state.hub.groups_changed();
    Ok(StatusCode::NO_CONTENT)
}

async fn unarchive(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let id = known(&state, id)?;
    crate::daemon::acked(ClientRequest::UnarchiveAgent { req_id: 1, id }, 1).await.map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes a session for good. Only an archived one, as nebula offers it:
/// a live session is archived first.
async fn delete_agent(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let id = known(&state, id)?;
    if !state.hub.agent(&id).is_some_and(|a| a.archived) {
        return Err((StatusCode::CONFLICT, "archive the session before deleting it".into()));
    }
    crate::daemon::acked(ClientRequest::DeleteAgent { req_id: 1, id }, 1).await.map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn restart(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let id = known(&state, id)?;
    crate::daemon::acked(ClientRequest::RestartAgent { req_id: 1, id }, 1).await.map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Rename {
    name: String,
}

/// A name as typed: trimmed, on one line, of sane length.
fn clean_name(name: &str) -> ApiResult<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() > 100 {
        return Err(bad("that name is too long"));
    }
    Ok(name)
}

async fn rename_agent(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<Rename>) -> ApiResult<StatusCode> {
    let id = known(&state, id)?;
    let name = clean_name(&body.name)?;
    if name.is_empty() {
        return Err(bad("a session needs a name"));
    }
    crate::daemon::acked(ClientRequest::RenameAgent { req_id: 1, id, name }, 1).await.map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

fn known_project(state: &AppState, id: String) -> ApiResult<ProjectId> {
    let id = ProjectId::from(id);
    if !state.hub.has_project(&id) {
        return Err((StatusCode::NOT_FOUND, "no such project".into()));
    }
    Ok(id)
}

/// Retitles a project; an empty name goes back to its folder's name. The
/// folder itself is never touched.
async fn rename_project(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<Rename>) -> ApiResult<StatusCode> {
    let id = known_project(&state, id)?;
    let name = clean_name(&body.name)?;
    crate::daemon::acked(ClientRequest::RenameProject { req_id: 1, id, name }, 1).await.map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Forgets a project in nebula: its sessions stop and go, its folder and
/// worktrees stay on disk.
async fn remove_project(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let id = known_project(&state, id)?;
    crate::daemon::acked(ClientRequest::RemoveProject { req_id: 1, id: id.clone() }, 1).await.map_err(failed)?;
    tracing::info!(project = %id, "removed a project from nebula");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct TerminalQuery {
    #[serde(default)]
    start: bool,
    /// `COLSxROWS`: borrow the PTY at the phone's size.
    fit: Option<String>,
}

/// The `fit` a terminal asked for, checked.
fn fit_of(query: &TerminalQuery) -> ApiResult<Option<(u16, u16)>> {
    let Some(fit) = query.fit.as_deref() else { return Ok(None) };
    let parsed = fit
        .split_once('x')
        .and_then(|(c, r)| Some((c.parse::<u16>().ok()?, r.parse::<u16>().ok()?)))
        .filter(|&(c, r)| crate::terminal::sane_size(c, r));
    Ok(Some(parsed.ok_or_else(|| bad("fit must be COLSxROWS"))?))
}

/// A session's live terminal.
async fn terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TerminalQuery>,
    uri: Uri,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> ApiResult<Response> {
    if !same_origin(&uri, &headers) {
        return Err((StatusCode::FORBIDDEN, "cross-origin terminal refused".into()));
    }
    let id = known(&state, id)?;
    let options = crate::terminal::Options { start: query.start, fit: fit_of(&query)? };
    Ok(ws.on_upgrade(move |socket| crate::terminal::bridge(socket, SessionRef::Agent(id), options)))
}

// -- shells: the terminals nebula keeps open in a checkout --

fn known_shell(state: &AppState, id: String) -> ApiResult<TerminalId> {
    let id = TerminalId::from(id);
    match state.hub.terminal(&id) {
        Some(_) => Ok(id),
        None => Err((StatusCode::NOT_FOUND, "no such terminal".into())),
    }
}

#[derive(Deserialize, Default)]
struct NewShell {
    name: Option<String>,
}

#[derive(Serialize)]
struct ShellMade {
    id: String,
}

/// Opens a shell in a checkout, as nebula's `t` does: it shows in nebula too.
async fn new_shell(State(state): State<AppState>, Path(id): Path<String>, body: Option<Json<NewShell>>) -> ApiResult<Json<ShellMade>> {
    let worktree = WorktreeId::from(id);
    if state.hub.worktree(&worktree).is_none() {
        return Err((StatusCode::NOT_FOUND, "no such worktree".into()));
    }
    let name = match body.and_then(|Json(b)| b.name) {
        Some(name) => Some(clean_name(&name)?).filter(|n| !n.is_empty()),
        None => None,
    };
    let req = ClientRequest::CreateTerminal { req_id: 1, worktree: worktree.clone(), name };
    let made = crate::daemon::rpc(req, Some(1), |event| match event {
        ServerEvent::Ack { req_id: 1, created } => Some(created),
        _ => None,
    })
    .await
    .map_err(failed)?;
    let Some(EntityId::Terminal(id)) = made else {
        return Err(failed("nebula made no terminal"));
    };
    tracing::info!(worktree = %worktree, terminal = %id, "opened a shell");
    Ok(Json(ShellMade { id: id.to_string() }))
}

/// A shell's live terminal. Attaching starts one whose shell has exited.
async fn shell_terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TerminalQuery>,
    uri: Uri,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> ApiResult<Response> {
    if !same_origin(&uri, &headers) {
        return Err((StatusCode::FORBIDDEN, "cross-origin terminal refused".into()));
    }
    let id = known_shell(&state, id)?;
    let options = crate::terminal::Options { start: true, fit: fit_of(&query)? };
    Ok(ws.on_upgrade(move |socket| crate::terminal::bridge(socket, SessionRef::Terminal(id), options)))
}

async fn rename_shell(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<Rename>) -> ApiResult<StatusCode> {
    let id = known_shell(&state, id)?;
    let name = clean_name(&body.name)?;
    if name.is_empty() {
        return Err(bad("a terminal needs a name"));
    }
    crate::daemon::acked(ClientRequest::RenameTerminal { req_id: 1, id, name }, 1).await.map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Closes a shell, killing whatever it runs, in nebula too.
async fn close_shell(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let id = known_shell(&state, id)?;
    crate::daemon::acked(ClientRequest::CloseTerminal { req_id: 1, id: id.clone() }, 1).await.map_err(failed)?;
    tracing::info!(terminal = %id, "closed a shell");
    Ok(StatusCode::NO_CONTENT)
}

async fn launch_options() -> Json<launch::Options> {
    Json(launch::options())
}

#[derive(Deserialize)]
struct NewSessionBody {
    #[serde(flatten)]
    session: launch::NewSession,
    /// The project's note it was started from, to keep on that note.
    #[serde(default)]
    note: Option<String>,
    /// The GitHub issue it's for: nebula's ISSUE SESSION, told which issue
    /// it is fixing on every spawn.
    #[serde(default)]
    issue: Option<u64>,
    /// The task orchestrator it works for: it's one of the task's workers
    /// (its orchestrator hears when it finishes), and its worktree gets the
    /// task's color.
    #[serde(default)]
    task: Option<String>,
}

async fn new_session(
    State(state): State<AppState>,
    Json(NewSessionBody { session: body, note, issue, task }): Json<NewSessionBody>,
) -> ApiResult<Json<launch::Started>> {
    if !state.hub.has_project(&ProjectId::from(body.project_id.clone())) {
        return Err((StatusCode::NOT_FOUND, "no such project".into()));
    }
    // Checked before starting, as `task spawn` keeps to the task's projects.
    let task = match task {
        Some(id) => {
            let task = known_group(&state, &id)?;
            if !task.is_task() {
                return Err(bad("that's a group, not a task"));
            }
            if !state.hub.members(&task).iter().any(|m| m.id == body.project_id) {
                return Err(bad(format!("the task “{}” doesn't work in that project", task.name)));
            }
            Some(task)
        }
        None => None,
    };
    // Asked of GitHub before anything starts, so a closed or mistyped issue
    // doesn't leave a worktree behind.
    let issue_url = match issue {
        Some(number) => {
            let (_, repo) = project_repo(&state, body.project_id.clone())?;
            Some(crate::issues::url(&repo, number).await.map_err(github_failed)?)
        }
        None => None,
    };
    // Checked before starting, so a stale note doesn't leave a session that
    // looks like it failed.
    if let Some(note) = &note {
        if !notes::exists(&body.project_id, note) {
            return Err((StatusCode::CONFLICT, "that note was deleted".into()));
        }
    }
    let project = body.project_id.clone();
    if let launch::Place::Worktree { id } = &body.place {
        let worktree = state.hub.worktree(&WorktreeId::from(id.clone()));
        if worktree.is_none_or(|w| w.project_id.as_str() != body.project_id) {
            return Err((StatusCode::NOT_FOUND, "no such worktree in that project".into()));
        }
    }
    let hub = state.hub.clone();
    let started = launch::start(body, issue_url, |w| hub.names_in(w)).await.map_err(action_failed)?;
    tracing::info!(agent = %started.agent_id, issue, "started a session");
    if let Some(note) = note {
        // The session is running either way; a note deleted meanwhile only
        // misses the link.
        if let Err(e) = notes::link(&project, &note, &started.agent_id) {
            tracing::warn!(%note, "couldn't keep the session on its note: {e:#}");
        }
    }
    if let Some(task) = task {
        // Running either way: a failure here leaves an ordinary session.
        if let Err(e) = crate::groups::track(&task.id, &started.agent_id) {
            tracing::warn!(task = %task.id, "couldn't make the session one of the task's workers: {e:#}");
        }
        // The root checkout is everyone's: only a branch takes the color.
        let worktree = WorktreeId::from(started.worktree_id.clone());
        let main = state.hub.worktree(&worktree).is_some_and(|w| w.is_main);
        if let (Some(color), false) = (task.color.clone(), main) {
            if let Err(e) = state.hub.set_color(&worktree, Some(color)) {
                tracing::warn!(task = %task.id, "couldn't color the session's worktree: {e:#}");
            }
        }
        state.hub.groups_changed();
    }
    Ok(Json(started))
}

#[derive(Deserialize)]
struct NewWorktree {
    project_id: String,
    branch: String,
    base: Option<String>,
}

async fn new_worktree(State(state): State<AppState>, Json(body): Json<NewWorktree>) -> ApiResult<Json<serde_json::Value>> {
    let project = ProjectId::from(body.project_id);
    if !state.hub.has_project(&project) {
        return Err((StatusCode::NOT_FOUND, "no such project".into()));
    }
    let id = launch::create_worktree(&project, &body.branch, body.base.as_deref())
        .await
        .map_err(action_failed)?;
    Ok(Json(serde_json::json!({ "worktree_id": id.to_string() })))
}

async fn check_worktree(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<WorktreeCheck>> {
    let id = WorktreeId::from(id);
    if state.hub.worktree(&id).is_none() {
        return Err((StatusCode::NOT_FOUND, "no such worktree".into()));
    }
    Ok(Json(launch::check_worktree(&id).await.map_err(failed)?))
}

#[derive(Deserialize)]
struct DeleteWorktree {
    #[serde(default)]
    force: bool,
}

async fn delete_worktree(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DeleteWorktree>,
) -> ApiResult<StatusCode> {
    let id = WorktreeId::from(id);
    match state.hub.worktree(&id) {
        None => return Err((StatusCode::NOT_FOUND, "no such worktree".into())),
        Some(w) if w.is_main => return Err(bad("the main checkout can't be deleted")),
        Some(_) => {}
    }
    launch::delete_worktree(&id, body.force).await.map_err(action_failed)?;
    crate::diagram::forget(&id.to_string());
    tracing::info!(worktree = %id, force = body.force, "deleted a worktree");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ChangesQuery {
    scope: Scope,
    /// The branch to measure the branch against, in place of nebula's
    /// base: a pull request's own.
    base: Option<String>,
}

/// A worktree's checkout, and its project's main one.
fn checkouts(state: &AppState, id: String) -> ApiResult<(PathBuf, PathBuf)> {
    let worktree = state.hub.worktree(&WorktreeId::from(id)).ok_or((StatusCode::NOT_FOUND, "no such worktree".into()))?;
    let repo = state.hub.project_path(&worktree.project_id).unwrap_or_else(|| worktree.path.clone());
    Ok((worktree.path, repo))
}

/// A worktree's changes as the query asks for them.
async fn read_changes(state: &AppState, id: String, query: ChangesQuery) -> ApiResult<(PathBuf, changes::Changes)> {
    let (worktree, repo) = checkouts(state, id)?;
    let base = match query.base.filter(|b| !b.is_empty()) {
        Some(b) if b.starts_with('-') || b.chars().any(char::is_whitespace) => return Err(bad("that's not a branch name")),
        Some(b) => Some(b),
        None => launch::base_branch(),
    };
    let changes = changes::read(&worktree, &repo, query.scope, base.as_deref()).await.map_err(|e| failed(format!("{e:#}")))?;
    Ok((worktree, changes))
}

async fn worktree_changes(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ChangesQuery>,
) -> ApiResult<Json<changes::Changes>> {
    Ok(Json(read_changes(&state, id, query).await?.1))
}

#[derive(Deserialize)]
struct DiagramQuery {
    scope: Scope,
}

/// The diagram drawn, or being drawn, of a worktree's changes in a scope.
async fn worktree_diagram(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DiagramQuery>,
) -> ApiResult<Json<Option<crate::diagram::Diagram>>> {
    checkouts(&state, id.clone())?;
    Ok(Json(crate::diagram::get(&id, query.scope.as_str())))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct DrawDiagram {
    /// Draw again even when the diagram of these changes is done.
    redraw: bool,
}

/// Starts drawing a diagram of a worktree's changes, as they are now.
async fn draw_worktree_diagram(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ChangesQuery>,
    Json(body): Json<DrawDiagram>,
) -> ApiResult<Json<crate::diagram::Diagram>> {
    let scope = query.scope.as_str();
    let (worktree, changes) = read_changes(&state, id.clone(), query).await?;
    if changes.files.is_empty() {
        return Err(bad("there are no changes to draw"));
    }
    let diagram = crate::diagram::start(&id, scope, worktree, changes, body.redraw);
    tracing::info!(worktree = %id, scope, state = diagram.state, "diagram asked for");
    Ok(Json(diagram))
}

#[derive(Deserialize)]
struct ColorBody {
    /// A palette name or a hex color; none takes the color off.
    color: Option<String>,
}

/// Colors a worktree on the map, or takes its color off.
async fn color_worktree(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<ColorBody>) -> ApiResult<StatusCode> {
    let id = WorktreeId::from(id);
    if state.hub.worktree(&id).is_none() {
        return Err((StatusCode::NOT_FOUND, "no such worktree".into()));
    }
    let color = body.color.as_deref().filter(|c| !c.trim().is_empty()).map(crate::colors::parse).transpose().map_err(bad)?;
    state.hub.set_color(&id, color).map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Open {
    /// A file in the worktree, relative to it; none opens the worktree.
    path: Option<String>,
    line: Option<u32>,
}

/// Opens the worktree, or a file in it, in the editor on the PC.
async fn open_worktree(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<Open>) -> ApiResult<StatusCode> {
    let (worktree, _) = checkouts(&state, id)?;
    crate::map::open_in_editor(&worktree, body.path.as_deref(), body.line)
        .await
        .map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn worktree_files(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<crate::files::Listing>> {
    let (worktree, _) = checkouts(&state, id)?;
    Ok(Json(crate::files::list(&worktree).await.map_err(|e| failed(format!("{e:#}")))?))
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
    /// A commit to read the file from; none reads it from disk.
    rev: Option<String>,
}

fn file_failed(e: anyhow::Error) -> (StatusCode, String) {
    match e.downcast_ref::<crate::files::Missing>() {
        Some(missing) => (StatusCode::NOT_FOUND, missing.to_string()),
        None => action_failed(e),
    }
}

fn unquote(tag: &str) -> &str {
    tag.trim().trim_start_matches("W/").trim_matches('"')
}

/// One file's bytes, tagged so a reload that finds it unchanged costs
/// nothing. Never run as a page: an SVG opened on its own is sandboxed.
async fn worktree_file(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<FileQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let (worktree, _) = checkouts(&state, id)?;
    let blob = crate::files::read(&worktree, &query.path, query.rev.as_deref().filter(|r| !r.is_empty()))
        .await
        .map_err(file_failed)?;
    let etag = HeaderValue::from_str(&format!("\"{}\"", blob.etag)).map_err(failed)?;
    let unchanged = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| unquote(v) == blob.etag);
    let mut res = if unchanged {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        ([(header::CONTENT_TYPE, crate::files::content_type(&query.path))], blob.bytes).into_response()
    };
    let h = res.headers_mut();
    h.insert(header::ETAG, etag);
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'; img-src data:; style-src 'unsafe-inline'"),
    );
    Ok(res)
}

/// Saves an edit made in the browser, if the file still holds what was
/// opened (`If-Match`).
async fn save_worktree_file(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<FileQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<serde_json::Value>> {
    let (worktree, _) = checkouts(&state, id)?;
    let if_match = headers
        .get(header::IF_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(unquote)
        .ok_or_else(|| bad("If-Match is required"))?;
    let etag = crate::files::save(&worktree, &query.path, &body, if_match).await.map_err(file_failed)?;
    Ok(Json(serde_json::json!({ "etag": etag })))
}

/// A worktree id the tree knows.
fn known_worktree(state: &AppState, id: &str) -> ApiResult<()> {
    match state.hub.worktree(&WorktreeId::from(id.to_string())) {
        Some(_) => Ok(()),
        None => Err((StatusCode::NOT_FOUND, "no such worktree".into())),
    }
}

async fn worktree_review(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<serde_json::Value>> {
    known_worktree(&state, &id)?;
    Ok(Json(crate::files::review(&id).map_err(action_failed)?))
}

async fn save_worktree_review(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(review): Json<serde_json::Value>,
) -> ApiResult<StatusCode> {
    known_worktree(&state, &id)?;
    crate::files::save_review(&id, &review).map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

// -- review threads --

async fn worktree_discussion(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Discussion>> {
    known_worktree(&state, &id)?;
    Ok(Json(discussion::load(&id).map_err(failed)?))
}

/// The session a thread's messages go to, or why there's none.
fn thread_recipient(state: &AppState, worktree: &str, thread: Option<&Thread>, preferred: Option<&str>) -> ApiResult<AgentId> {
    let agents = state.hub.agents_in(&WorktreeId::from(worktree.to_string()));
    discussion::recipient(thread, preferred, &agents)
        .map(|a| a.id.clone())
        .ok_or_else(|| (StatusCode::CONFLICT, "No session in this worktree to answer: start one first.".into()))
}

/// Takes a message to the agent; when it can't go, it's taken back out of
/// the thread, so what the thread shows is what the agent got.
async fn deliver(worktree: &str, thread: &str, message: &str, to: &AgentId, text: &str, dismiss: bool) -> ApiResult<()> {
    if let Err(e) = screen::send_message(to, text, dismiss).await {
        if let Err(undo) = discussion::unsend(worktree, thread, message) {
            tracing::warn!(error = %format!("{undo:#}"), "couldn't take back an undelivered reply");
        }
        return Err(action_failed(e));
    }
    Ok(())
}

#[derive(Deserialize)]
struct Ask {
    path: String,
    #[serde(default)]
    start: u32,
    #[serde(default)]
    end: u32,
    #[serde(default)]
    quote: String,
    body: String,
    /// The session to ask, else the worktree's latest.
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    dismiss: bool,
}

/// The user's question about some lines: a thread of its own, sent to
/// a session in the worktree.
async fn ask_in_worktree(State(state): State<AppState>, Path(id): Path<String>, Json(ask): Json<Ask>) -> ApiResult<Json<Thread>> {
    known_worktree(&state, &id)?;
    let to = thread_recipient(&state, &id, None, ask.agent.as_deref())?;
    let opening = Opening {
        path: ask.path,
        start: ask.start,
        end: ask.end,
        quote: ask.quote,
        severity: None,
        title: None,
        from: Author::You,
        agent: Some(to.to_string()),
        body: ask.body,
    };
    let thread = discussion::open(&id, opening).map_err(action_failed)?;
    let first = thread.messages[0].id.clone();
    deliver(&id, &thread.id, &first, &to, &discussion::question_message(&thread), ask.dismiss).await?;
    Ok(Json(thread))
}

#[derive(Deserialize)]
struct Reply {
    body: String,
    /// The session to send it to when the thread's own is gone.
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    dismiss: bool,
}

async fn reply_in_thread(
    State(state): State<AppState>,
    Path((id, thread)): Path<(String, String)>,
    Json(reply): Json<Reply>,
) -> ApiResult<Json<Thread>> {
    known_worktree(&state, &id)?;
    let existing = discussion::load(&id).map_err(failed)?;
    let current = existing.threads.iter().find(|t| t.id == thread).ok_or((StatusCode::NOT_FOUND, "no such thread".into()))?;
    let to = thread_recipient(&state, &id, Some(current), reply.agent.as_deref())?;
    let updated = discussion::reply(&id, &thread, Author::You, None, &reply.body).map_err(action_failed)?;
    if updated.agent.as_deref() != Some(to.as_str()) {
        discussion::assign(&id, &thread, to.as_str()).map_err(action_failed)?;
    }
    let mine = updated.messages.last().map(|m| m.id.clone()).unwrap_or_default();
    deliver(&id, &thread, &mine, &to, &discussion::reply_message(&updated, &reply.body), reply.dismiss).await?;
    Ok(Json(updated))
}

#[derive(Deserialize)]
struct Fix {
    /// What the user adds for the fix, if anything.
    #[serde(default)]
    note: String,
}

/// Starts a session in the worktree to fix what a thread is about, and
/// hands the thread to it: it reports back and resolves it there.
async fn fix_thread(
    State(state): State<AppState>,
    Path((id, thread)): Path<(String, String)>,
    Json(fix): Json<Fix>,
) -> ApiResult<Json<launch::Started>> {
    known_worktree(&state, &id)?;
    let existing = discussion::load(&id).map_err(failed)?;
    let current = existing.threads.iter().find(|t| t.id == thread).ok_or((StatusCode::NOT_FOUND, "no such thread".into()))?;
    if current.resolved {
        return Err((StatusCode::CONFLICT, "That thread is resolved: reopen it first.".into()));
    }
    let note = Some(fix.note.trim()).filter(|n| !n.is_empty());
    let prompt = discussion::fix_message(current, note);
    // What the thread shows of it, taken back out if the session can't start.
    let asked = discussion::reply(&id, &thread, Author::You, None, note.unwrap_or("Fix this in a new session."))
        .map_err(action_failed)?;
    let mine = asked.messages.last().map(|m| m.id.clone()).unwrap_or_default();
    let worktree = WorktreeId::from(id.clone());
    let agent = match launch::start_in(worktree.clone(), &prompt, &state.hub.names_in(&worktree)).await {
        Ok(agent) => agent,
        Err(e) => {
            if let Err(undo) = discussion::unsend(&id, &thread, &mine) {
                tracing::warn!(error = %format!("{undo:#}"), "couldn't take back a fix that didn't start");
            }
            return Err(action_failed(e));
        }
    };
    discussion::hand_to_fixer(&id, &thread, &agent).map_err(action_failed)?;
    tracing::info!(%agent, worktree = %id, %thread, "started a session to fix a review thread");
    Ok(Json(launch::Started { agent_id: agent, worktree_id: id }))
}

#[derive(Deserialize)]
struct Resolve {
    resolved: bool,
}

async fn resolve_thread(
    State(state): State<AppState>,
    Path((id, thread)): Path<(String, String)>,
    Json(body): Json<Resolve>,
) -> ApiResult<StatusCode> {
    known_worktree(&state, &id)?;
    discussion::resolve(&id, &thread, body.resolved).map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_thread(State(state): State<AppState>, Path((id, thread)): Path<(String, String)>) -> ApiResult<StatusCode> {
    known_worktree(&state, &id)?;
    discussion::remove(&id, &thread).map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Clear {
    #[serde(default)]
    resolved_only: bool,
}

async fn clear_discussion(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<Clear>) -> ApiResult<StatusCode> {
    known_worktree(&state, &id)?;
    discussion::clear(&id, body.resolved_only).map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn map_layout() -> Json<serde_json::Value> {
    Json(crate::map::layout())
}

async fn save_map_layout(Json(layout): Json<serde_json::Value>) -> ApiResult<StatusCode> {
    crate::map::save_layout(&layout).map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

// -- notes --

async fn project_notes(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<notes::Notes>> {
    let id = known_project(&state, id)?;
    Ok(Json(notes::load(id.as_str()).map_err(action_failed)?))
}

#[derive(Deserialize)]
struct NewNote {
    text: String,
}

async fn add_note(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<NewNote>) -> ApiResult<Json<notes::Note>> {
    let id = known_project(&state, id)?;
    Ok(Json(notes::add(id.as_str(), &body.text).map_err(action_failed)?))
}

async fn edit_note(
    State(state): State<AppState>,
    Path((id, note)): Path<(String, String)>,
    Json(edit): Json<notes::Edit>,
) -> ApiResult<Json<notes::Note>> {
    let id = known_project(&state, id)?;
    Ok(Json(notes::edit(id.as_str(), &note, edit).map_err(action_failed)?))
}

async fn delete_note(State(state): State<AppState>, Path((id, note)): Path<(String, String)>) -> ApiResult<StatusCode> {
    let id = known_project(&state, id)?;
    notes::remove(id.as_str(), &note).map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

// -- rules --

#[derive(Serialize)]
struct RulesView {
    #[serde(flatten)]
    rules: crate::rules::Rules,
    /// Every shared set on this machine; `sets` has the ids of the ones it uses.
    shared: Vec<crate::rules::shared::Used>,
    /// Whether Claude Code's settings run the hooks that hold agents to them.
    hooks: crate::rules::install::Status,
}

/// The project and its checkout, which the rules file keeps for the hooks.
fn rules_project(state: &AppState, id: String) -> ApiResult<(ProjectId, PathBuf)> {
    let id = known_project(state, id)?;
    let root = state.hub.project_path(&id).ok_or((StatusCode::NOT_FOUND, "no such project".to_string()))?;
    Ok((id, root))
}

async fn rules_view(project: ProjectId) -> ApiResult<Json<RulesView>> {
    let view = tokio::task::spawn_blocking(move || -> anyhow::Result<RulesView> {
        Ok(RulesView {
            rules: crate::rules::load(project.as_str())?,
            shared: crate::rules::shared::list()?,
            hooks: crate::rules::install::status(),
        })
    })
    .await
    .map_err(failed)?
    .map_err(action_failed)?;
    Ok(Json(view))
}

async fn project_rules(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<RulesView>> {
    let (id, _) = rules_project(&state, id)?;
    rules_view(id).await
}

#[derive(Deserialize)]
struct NewRule {
    text: String,
}

async fn add_rule(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<NewRule>) -> ApiResult<Json<crate::rules::Rule>> {
    let (id, root) = rules_project(&state, id)?;
    let rule = crate::rules::add(id.as_str(), &root, &body.text).map_err(action_failed)?;
    tokio::task::spawn_blocking(crate::rules::install::ensure_if_needed);
    Ok(Json(rule))
}

async fn edit_rule(
    State(state): State<AppState>,
    Path((id, rule)): Path<(String, String)>,
    Json(edit): Json<crate::rules::Edit>,
) -> ApiResult<Json<crate::rules::Rule>> {
    let (id, root) = rules_project(&state, id)?;
    let rule = crate::rules::edit(id.as_str(), &root, &rule, edit).map_err(action_failed)?;
    tokio::task::spawn_blocking(crate::rules::install::ensure_if_needed);
    Ok(Json(rule))
}

async fn delete_rule(State(state): State<AppState>, Path((id, rule)): Path<(String, String)>) -> ApiResult<StatusCode> {
    let (id, root) = rules_project(&state, id)?;
    crate::rules::remove(id.as_str(), &root, &rule).map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

// Shared sets are this machine's own: for a linked machine's project, the
// page asks that machine with `?machine=`.

#[derive(Deserialize)]
struct SetName {
    name: String,
}

/// A new shared set, used by the project it's made from.
async fn new_rule_set(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<SetName>) -> ApiResult<Json<crate::rules::shared::Set>> {
    let (id, root) = rules_project(&state, id)?;
    Ok(Json(crate::rules::shared::create(id.as_str(), &root, &body.name).map_err(action_failed)?))
}

#[derive(Deserialize)]
struct UseSet {
    on: bool,
}

async fn use_rule_set(State(state): State<AppState>, Path((id, set)): Path<(String, String)>, Json(body): Json<UseSet>) -> ApiResult<StatusCode> {
    let (id, root) = rules_project(&state, id)?;
    crate::rules::shared::attach(id.as_str(), &root, &set, body.on).map_err(action_failed)?;
    tokio::task::spawn_blocking(crate::rules::install::ensure_if_needed);
    Ok(StatusCode::NO_CONTENT)
}

async fn rename_rule_set(Path(set): Path<String>, Json(body): Json<SetName>) -> ApiResult<StatusCode> {
    crate::rules::shared::rename(&set, &body.name).map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_rule_set(Path(set): Path<String>) -> ApiResult<StatusCode> {
    crate::rules::shared::delete(&set).map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_shared_rule(Path(set): Path<String>, Json(body): Json<NewRule>) -> ApiResult<Json<crate::rules::Rule>> {
    let rule = crate::rules::shared::add(&set, &body.text).map_err(action_failed)?;
    tokio::task::spawn_blocking(crate::rules::install::ensure_if_needed);
    Ok(Json(rule))
}

async fn edit_shared_rule(Path((set, rule)): Path<(String, String)>, Json(edit): Json<crate::rules::Edit>) -> ApiResult<Json<crate::rules::Rule>> {
    let rule = crate::rules::shared::edit(&set, &rule, edit).map_err(action_failed)?;
    tokio::task::spawn_blocking(crate::rules::install::ensure_if_needed);
    Ok(Json(rule))
}

async fn delete_shared_rule(Path((set, rule)): Path<(String, String)>) -> ApiResult<StatusCode> {
    crate::rules::shared::remove(&set, &rule).map_err(action_failed)?;
    Ok(StatusCode::NO_CONTENT)
}

/// A machine this one is linked to by sends its sets; it gets back both
/// machines' folded together.
async fn sync_rule_sets(Json(theirs): Json<crate::rules::shared::Sets>) -> ApiResult<Json<crate::rules::shared::Sets>> {
    Ok(Json(crate::rules::sync::take(theirs).await.map_err(action_failed)?))
}

/// Puts the hooks into Claude Code's settings now: for when they were
/// taken out, or couldn't be put in on their own.
async fn install_rule_hooks() -> ApiResult<Json<crate::rules::install::Status>> {
    let status = tokio::task::spawn_blocking(|| crate::rules::install::ensure().map(|_| crate::rules::install::status()))
        .await
        .map_err(failed)?
        .map_err(|e| (StatusCode::CONFLICT, format!("{e:#}")))?;
    Ok(Json(status))
}

// -- groups --

#[derive(Deserialize)]
struct NewGroup {
    name: String,
    projects: Vec<String>,
    /// "task" for a task orchestrator: projects may be none (any), and
    /// shared with other tasks and groups.
    #[serde(default)]
    kind: crate::groups::Kind,
    /// A task's color; one nobody uses when left out.
    color: Option<String>,
    /// What a task is for: its orchestrator's first prompt.
    brief: Option<String>,
    /// A task's projects on linked machines.
    #[serde(default)]
    remote: Vec<RemotePick>,
}

#[derive(Deserialize)]
struct RemotePick {
    machine: String,
    project: String,
}

/// Projects on linked machines a task may have: ones open to this machine's
/// orchestrators, or that it has already.
fn remote_projects(state: &AppState, picks: Vec<RemotePick>, had: &[crate::groups::Remote]) -> ApiResult<Vec<crate::groups::Remote>> {
    picks
        .into_iter()
        .map(|p| {
            if let Some(same) = had.iter().find(|h| h.machine == p.machine && h.project == p.project) {
                return Ok(same.clone());
            }
            let name = state.peers.open_project(&p.machine, &p.project).map_err(|e| (StatusCode::CONFLICT, e.to_string()))?;
            Ok(crate::groups::Remote { machine: p.machine, project: p.project, name: crate::transcript::clip(&screen::typable_line(&name), 60) })
        })
        .collect()
}

/// Projects a group may hold: ones nebula has, and no orchestrator's folder.
fn group_projects(state: &AppState, projects: Vec<String>) -> ApiResult<Vec<String>> {
    for p in &projects {
        let id = ProjectId::from(p.clone());
        if !state.hub.has_project(&id) {
            return Err((StatusCode::NOT_FOUND, "no such project".into()));
        }
        if state.hub.hosts_orchestrator(&id) {
            return Err((StatusCode::CONFLICT, "an orchestrator's folder can't join a group".into()));
        }
    }
    Ok(projects)
}

fn known_group(state: &AppState, id: &str) -> ApiResult<crate::groups::Group> {
    state.hub.groups.get(id).ok_or((StatusCode::NOT_FOUND, "no such group".into()))
}

#[derive(Serialize)]
struct GroupMade {
    group_id: String,
    /// Why its orchestrator didn't start, when it didn't.
    error: Option<String>,
}

/// Makes a group or a task orchestrator, and starts its orchestrator.
async fn new_group(State(state): State<AppState>, Json(body): Json<NewGroup>) -> ApiResult<Json<GroupMade>> {
    let projects = group_projects(&state, body.projects)?;
    let remote = remote_projects(&state, body.remote, &[])?;
    if !remote.is_empty() && body.kind == crate::groups::Kind::Group {
        return Err(bad("a group's projects are all on one machine: a task orchestrator can work across machines"));
    }
    let group = match body.kind {
        crate::groups::Kind::Group => state.hub.groups.create(&body.name, projects),
        crate::groups::Kind::Task => {
            state.hub.groups.create_task(&body.name, projects, remote, body.color.as_deref(), body.brief.as_deref(), None)
        }
    }
    .map_err(action_failed)?;
    tracing::info!(group = %group.id, kind = group.noun(), name = %group.name, "made a group");
    state.hub.groups_changed();
    let error = start_orchestrator(&state, &group.id).await.err().map(|(_, e)| e);
    Ok(Json(GroupMade { group_id: group.id, error }))
}

#[derive(Deserialize)]
struct LeadTask {
    name: String,
    /// None: any project on this machine.
    #[serde(default)]
    projects: Vec<String>,
    #[serde(default)]
    remote: Vec<RemotePick>,
    color: Option<String>,
    brief: Option<String>,
}

/// Makes an ordinary session a new task's leader, and tells it so. A route
/// of its own, so it goes to the machine the session is on, and an older
/// server there refuses it instead of starting an orchestrator.
async fn lead_task(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<LeadTask>) -> ApiResult<Json<GroupMade>> {
    let id = known(&state, id)?;
    let agent = state.hub.agent(&id).ok_or((StatusCode::NOT_FOUND, "no such session".to_string()))?;
    let checkout = state.hub.worktree(&agent.worktree_id).and_then(|w| state.hub.project_path(&w.project_id));
    let checkout = checkout.ok_or((StatusCode::NOT_FOUND, "that session is in no project".to_string()))?;
    // One the CLI just made counts too.
    state.hub.groups.reload_tasks();
    crate::groups::may_lead(&state.hub.groups.list(), &agent, &checkout).map_err(action_failed)?;
    let projects = group_projects(&state, body.projects)?;
    let remote = remote_projects(&state, body.remote, &[])?;
    let task = state
        .hub
        .groups
        .create_task(&body.name, projects, remote, body.color.as_deref(), body.brief.as_deref(), Some(id.as_str()))
        .map_err(action_failed)?;
    // It leads nothing it wasn't told about, such as while a dialog is open.
    if let Err(e) = screen::send_message(&id, &crate::groups::lead_message(&task), false).await {
        state.hub.groups.remove(&task.id).map_err(failed)?;
        return Err(action_failed(e.context("couldn't tell the session")));
    }
    tracing::info!(group = %task.id, agent = %id, name = %task.name, "a session leads a new task");
    state.hub.groups_changed();
    Ok(Json(GroupMade { group_id: task.id, error: None }))
}

async fn start_orchestrator(state: &AppState, id: &str) -> ApiResult<String> {
    let group = known_group(state, id)?;
    if let Some(agent) = state.hub.orchestrator_of(&group) {
        return Ok(agent.id.to_string());
    }
    let members = state.hub.members(&group);
    let agent = crate::groups::start_orchestrator(&state.hub.groups, id, &members)
        .await
        .map_err(|e| action_failed(e.context(format!("starting the {}'s orchestrator", group.noun()))))?;
    tracing::info!(group = %id, agent = %agent, "started a group's orchestrator");
    state.hub.groups_changed();
    Ok(agent.to_string())
}

async fn start_group_orchestrator(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<serde_json::Value>> {
    let agent = start_orchestrator(&state, &id).await?;
    Ok(Json(serde_json::json!({ "agent_id": agent })))
}

#[derive(Deserialize)]
struct EditGroup {
    name: Option<String>,
    projects: Option<Vec<String>>,
    remote: Option<Vec<RemotePick>>,
}

/// Renames a group or sets its projects, and tells its orchestrator's
/// folder (its read access and `group.md`).
async fn edit_group(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<EditGroup>) -> ApiResult<StatusCode> {
    let before = known_group(&state, &id)?;
    let projects = body.projects.map(|p| group_projects(&state, p)).transpose()?;
    let remote = body.remote.map(|r| remote_projects(&state, r, &before.remote)).transpose()?;
    let group = state.hub.groups.edit(&id, body.name.as_deref(), projects, remote).map_err(action_failed)?;
    state.hub.groups_changed();
    if crate::groups::folder(&id).exists() {
        crate::groups::write_folder(&group, &state.hub.members(&group)).map_err(failed)?;
    }
    if group.name != before.name {
        if let Some(project) = state.hub.group_project(&id) {
            let name = crate::groups::project_name(&group);
            let _ = crate::daemon::acked(ClientRequest::RenameProject { req_id: 1, id: project, name }, 1).await;
        }
        // A session that leads keeps the name it has.
        if let Some(agent) = state.hub.orchestrator_of(&group).filter(|_| !group.lead) {
            let name = crate::groups::orchestrator_name(&group);
            let _ = crate::daemon::acked(ClientRequest::RenameAgent { req_id: 1, id: agent.id, name }, 1).await;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct GroupWorker {
    session: String,
    /// Coordinate it (true) or stop (false).
    track: bool,
}

/// From the map: hand a session to the group's orchestrator, or take it back.
async fn group_worker(State(state): State<AppState>, Path(id): Path<String>, Json(body): Json<GroupWorker>) -> ApiResult<StatusCode> {
    let group = known_group(&state, &id)?;
    if body.track {
        let agent = known(&state, body.session)?;
        let project = state.hub.agent(&agent).and_then(|a| state.hub.worktree(&a.worktree_id)).map(|w| w.project_id);
        let members = state.hub.members(&group);
        if !project.is_some_and(|p| members.iter().any(|m| m.id == p.as_str())) {
            return Err(bad(format!("that session isn't in one of the {}'s projects", group.noun())));
        }
        if state.hub.agent(&agent).is_some_and(|a| a.role == nebula_core::AgentRole::Orchestrator) {
            return Err(bad("that session is an orchestrator, not a worker"));
        }
        if let Some(led) = crate::groups::led_from(&state.hub.groups.list(), agent.as_str()) {
            return Err(bad(format!("that session leads the task “{}”: it isn't a worker", led.name)));
        }
        crate::groups::track(&id, agent.as_str()).map_err(failed)?;
    } else if let Some(there) = crate::groups::remote_workers(&id).into_iter().find(|w| w.session == body.session) {
        crate::remote::release(&state.peers, &id, &there).await.map_err(failed)?;
    } else {
        crate::groups::release(&id, &body.session).map_err(failed)?;
    }
    state.hub.groups_changed();
    Ok(StatusCode::NO_CONTENT)
}

/// Ungroups the projects. The orchestrator's folder leaves nebula (its
/// session stops); the projects and their sessions stay as they are. So does
/// an ordinary session that led a task: it has no folder to take away.
async fn delete_group(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let group = known_group(&state, &id)?;
    tracing::info!(group = %id, "deleting a group");
    if let Some(project) = state.hub.group_project(&id).filter(|_| !group.lead) {
        crate::daemon::acked(ClientRequest::RemoveProject { req_id: 1, id: project }, 1).await.map_err(failed)?;
    }
    let there = crate::groups::remote_workers(&id);
    state.hub.groups.remove(&id).map_err(failed)?;
    crate::groups::forget(&id);
    // Its workers on other machines are ordinary sessions there now. One that
    // can't be reached keeps them as led, by a task that never asks again.
    tokio::spawn({
        let peers = state.peers.clone();
        async move {
            for w in there {
                if let Err(e) = crate::remote::release(&peers, &id, &w).await {
                    tracing::warn!(agent = %w.session, "couldn't let go of an ended task's worker: {e:#}");
                }
            }
        }
    });
    state.hub.groups_changed();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct PrView {
    pr: Option<changes::PullRequest>,
    error: Option<String>,
}

async fn worktree_pr(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<PrView>> {
    let (worktree, _) = checkouts(&state, id)?;
    Ok(Json(match changes::pull_request(&worktree).await {
        Ok(pr) => PrView { pr, error: None },
        Err(e) => PrView { pr: None, error: Some(format!("{e:#}")) },
    }))
}

/// A project's main checkout, where `gh` finds its GitHub repo.
fn project_repo(state: &AppState, id: String) -> ApiResult<(ProjectId, PathBuf)> {
    let id = known_project(state, id)?;
    let repo = state.hub.project_path(&id).ok_or((StatusCode::NOT_FOUND, "no such project".into()))?;
    Ok((id, repo))
}

fn github_failed(e: anyhow::Error) -> (StatusCode, String) {
    match e.downcast_ref::<Conflict>() {
        Some(conflict) => (StatusCode::CONFLICT, conflict.to_string()),
        None => failed(format!("{e:#}")),
    }
}

async fn project_issues(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<crate::issues::IssueList>> {
    let (_, repo) = project_repo(&state, id)?;
    Ok(Json(crate::issues::list(&repo).await.map_err(github_failed)?))
}

async fn project_issue(State(state): State<AppState>, Path((id, number)): Path<(String, u64)>) -> ApiResult<Json<crate::issues::IssueDetail>> {
    let (_, repo) = project_repo(&state, id)?;
    Ok(Json(crate::issues::detail(&repo, number).await.map_err(github_failed)?))
}

async fn project_prs(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<crate::prs::PrList>> {
    let (_, repo) = project_repo(&state, id)?;
    Ok(Json(crate::prs::list(&repo).await.map_err(github_failed)?))
}

async fn project_pr(State(state): State<AppState>, Path((id, number)): Path<(String, u64)>) -> ApiResult<Json<crate::prs::PrDetail>> {
    let (_, repo) = project_repo(&state, id)?;
    Ok(Json(crate::prs::detail(&repo, number).await.map_err(github_failed)?))
}

async fn project_pr_diff(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
) -> ApiResult<Json<Vec<changes::FileDiff>>> {
    let (_, repo) = project_repo(&state, id)?;
    Ok(Json(crate::prs::diff(&repo, number).await.map_err(github_failed)?))
}

#[derive(Deserialize)]
struct ImageQuery {
    /// The image's address, as the description has it.
    src: String,
}

/// An image in a pull request's description or an issue, fetched with the
/// PC's GitHub login since the phone has none. Never run as a page: an SVG opened on
/// its own is sandboxed.
async fn project_pr_image(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<ImageQuery>,
) -> ApiResult<Response> {
    github_image(&state, id, crate::prs::Shown::PullRequest(number), &query.src).await
}

async fn project_issue_image(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<ImageQuery>,
) -> ApiResult<Response> {
    github_image(&state, id, crate::prs::Shown::Issue(number), &query.src).await
}

async fn github_image(state: &AppState, id: String, shown: crate::prs::Shown, src: &str) -> ApiResult<Response> {
    let (_, repo) = project_repo(state, id)?;
    let image = crate::prs::image(&repo, shown, src).await.map_err(github_failed)?;
    let content_type = HeaderValue::from_str(&image.content_type).map_err(failed)?;
    let mut res = ([(header::CONTENT_TYPE, content_type)], image.bytes).into_response();
    let h = res.headers_mut();
    // A file at a commit, or an upload, never changes under its address.
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'; img-src data:; style-src 'unsafe-inline'"),
    );
    Ok(res)
}

/// A session reviewing a pull request, in the worktree nebula keeps on its
/// branch. The URL and branch are GitHub's, never the phone's.
async fn new_pr_session(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Json(body): Json<launch::PrSession>,
) -> ApiResult<Json<serde_json::Value>> {
    let (project, repo) = project_repo(&state, id)?;
    let target = crate::prs::target(&repo, number).await.map_err(github_failed)?;
    if let Some(expected) = body.expect_url.as_deref().filter(|u| !crate::prs::same_pr(u, &target.url)) {
        return Err((
            StatusCode::CONFLICT,
            format!("#{number} here is {}, not {expected}: this checkout is of another repo", target.url),
        ));
    }
    let taken = state
        .hub
        .worktree_on(&project, &target.head)
        .map(|w| state.hub.names_in(&w))
        .unwrap_or_default();
    let fetch = crate::prs::fetch_base(&repo, &target.base);
    let start = launch::start_pr(project, target.url, target.head, body, &taken);
    let (fetched, started) = tokio::join!(fetch, start);
    if let Err(e) = fetched {
        tracing::warn!(error = %format!("{e:#}"), base = %target.base, "couldn't fetch the pull request's base");
    }
    let agent = started.map_err(action_failed)?;
    tracing::info!(agent = %agent, pr = number, "started a PR session");
    Ok(Json(serde_json::json!({ "agent_id": agent })))
}

#[derive(Serialize)]
struct Candidates {
    dir: String,
    repos: Vec<Candidate>,
}

#[derive(Serialize)]
struct Candidate {
    name: String,
    path: String,
}

async fn project_candidates(State(state): State<AppState>) -> Json<Candidates> {
    let repos = launch::candidates(&state.projects_dir, &state.hub.project_paths())
        .into_iter()
        .map(|(name, path)| Candidate { name, path: path.display().to_string() })
        .collect();
    Json(Candidates { dir: state.projects_dir.display().to_string(), repos })
}

/// `path`: register one of the candidate checkouts. `name`: make a new
/// empty project of that name in the projects folder.
#[derive(Deserialize)]
struct AddProject {
    path: Option<String>,
    name: Option<String>,
}

async fn add_project(State(state): State<AppState>, Json(body): Json<AddProject>) -> ApiResult<Json<serde_json::Value>> {
    let (path, create) = match (body.path, body.name) {
        (Some(path), None) => {
            let path = PathBuf::from(path);
            let listed = launch::candidates(&state.projects_dir, &state.hub.project_paths())
                .into_iter()
                .any(|(_, candidate)| candidate == path);
            if !listed {
                return Err(bad("that folder isn't one of the repos on offer"));
            }
            (path, false)
        }
        (None, Some(name)) => (launch::project_dir(&state.projects_dir, &name).map_err(action_failed)?, true),
        _ => return Err(bad("send a path or a name")),
    };
    let id = launch::add_project(path.clone(), create).await.map_err(action_failed)?;
    tracing::info!(project = %id, path = %path.display(), "added a project");
    Ok(Json(serde_json::json!({ "project_id": id.to_string() })))
}

async fn push_key(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "public_key": state.notifier.public_key }))
}

#[derive(Deserialize)]
struct PushSubscription {
    endpoint: String,
    keys: PushKeys,
}

#[derive(Deserialize)]
struct PushKeys {
    p256dh: String,
    auth: String,
}

async fn subscribe(
    State(state): State<AppState>,
    Extension(device): Extension<Device>,
    Json(body): Json<PushSubscription>,
) -> ApiResult<StatusCode> {
    if !body.endpoint.starts_with("https://") {
        return Err(bad("push endpoint must be https"));
    }
    state
        .notifier
        .subscribe(Subscription {
            device_id: device.id,
            endpoint: body.endpoint,
            p256dh: body.keys.p256dh,
            auth: body.keys.auth,
        })
        .map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Unsubscribe {
    endpoint: String,
}

async fn unsubscribe(State(state): State<AppState>, Json(body): Json<Unsubscribe>) -> ApiResult<StatusCode> {
    state.notifier.unsubscribe(&body.endpoint).map_err(failed)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn test_push(State(state): State<AppState>, Extension(device): Extension<Device>) -> StatusCode {
    let payload = Payload {
        title: "nebula-remote".into(),
        body: "Notifications are working.".into(),
        url: "/".into(),
        tag: "test".into(),
        urgent: false,
    };
    state.notifier.send(&payload, &[device.id.clone()], Some(&device.id)).await;
    StatusCode::NO_CONTENT
}

async fn ca_cert(State(state): State<AppState>) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "application/x-x509-ca-cert"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"nebula-remote-ca.crt\""),
        ],
        state.root_ca.as_ref().clone(),
    )
}
