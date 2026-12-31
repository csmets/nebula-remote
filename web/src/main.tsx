import { lazy, StrictMode, Suspense, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter, Navigate, Route, Routes, useNavigate } from "react-router";
import { api, ApiError } from "./api";
import { Button } from "./components/ui";
import { ChangesPage } from "./pages/Changes";
import { DecisionsPage } from "./decisions/Decisions";
import { MapPage } from "./map/MapPage";
import { Inbox } from "./pages/Inbox";
import { IssuePage, IssuesPage } from "./issues/Issues";
import { NotesHome, NotesPage } from "./notes/Notes";
import { RulesPage } from "./rules/Rules";
import { NewSession } from "./pages/NewSession";
import { TriagePage } from "./outcome/Triage";
import { AddProject, ProjectPage, Projects } from "./pages/Projects";
import { Pair } from "./pages/Pair";
import { PullRequestPage, PullRequests } from "./pages/PullRequests";
import { Session } from "./pages/Session";
import { Settings } from "./pages/Settings";
import { TidyPage } from "./tidy/Tidy";
import { refreshPush, serviceWorker } from "./push";
import { TreeProvider } from "./tree";
import "./index.css";

const TerminalPage = lazy(() => import("./pages/Terminal"));
const CodePage = lazy(() => import("./code/CodePage"));
const KitchenPage = lazy(() => import("./kitchen/KitchenPage"));

type Auth = "checking" | "paired" | "unpaired" | "unreachable";

function App() {
  const [auth, setAuth] = useState<Auth>("checking");
  const navigate = useNavigate();

  const check = () =>
    api("/api/me")
      .then(() => setAuth("paired"))
      .catch((e) => setAuth(e instanceof ApiError && e.status === 401 ? "unpaired" : "unreachable"));

  useEffect(() => {
    serviceWorker();
    check();
    // A tapped notification, with the app already open, routes here.
    const onMessage = (e: MessageEvent) => {
      if (e.data?.type === "open") navigate(e.data.url);
    };
    navigator.serviceWorker?.addEventListener("message", onMessage);
    return () => navigator.serviceWorker?.removeEventListener("message", onMessage);
  }, [navigate]);

  useEffect(() => {
    if (auth === "paired") refreshPush();
  }, [auth]);

  if (auth === "checking") return null;
  if (auth === "unreachable")
    return (
      <main className="mx-auto max-w-md space-y-4 px-4 py-16 text-center">
        <p className="text-muted">Can't reach your PC. Is nebula-remote running, and is this phone on the same Wi-Fi?</p>
        <Button onClick={check}>Try again</Button>
      </main>
    );
  if (auth === "unpaired")
    return (
      <Routes>
        <Route path="/pair" element={<Pair />} />
        <Route path="*" element={<Navigate to="/pair" replace />} />
      </Routes>
    );
  return (
    <TreeProvider>
      <Routes>
        <Route path="/" element={<Inbox />} />
        <Route path="/s/:id" element={<Session />} />
        <Route path="/s/:id/changes" element={<ChangesPage />} />
        <Route
          path="/s/:id/terminal"
          element={
            <Suspense fallback={null}>
              <TerminalPage />
            </Suspense>
          }
        />
        <Route path="/map" element={<MapPage />} />
        <Route
          path="/kitchen"
          element={
            <Suspense fallback={null}>
              <KitchenPage />
            </Suspense>
          }
        />
        <Route
          path="/code/:worktreeId"
          element={
            <Suspense fallback={null}>
              <CodePage />
            </Suspense>
          }
        />
        <Route path="/triage" element={<TriagePage />} />
        <Route path="/settings" element={<Settings />} />
        <Route path="/tidy" element={<TidyPage />} />
        <Route path="/new" element={<NewSession />} />
        <Route path="/projects" element={<Projects />} />
        <Route path="/projects/add" element={<AddProject />} />
        <Route path="/p/:id" element={<ProjectPage />} />
        <Route path="/p/:id/notes" element={<NotesPage />} />
        <Route path="/p/:id/rules" element={<RulesPage />} />
        <Route path="/notes" element={<NotesHome />} />
        <Route path="/issues" element={<IssuesPage />} />
        <Route path="/issues/:projectId/:number" element={<IssuePage />} />
        <Route path="/prs" element={<PullRequests />} />
        <Route path="/prs/:projectId/:number" element={<PullRequestPage />} />
        <Route path="/decisions" element={<DecisionsPage />} />
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
    </TreeProvider>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <BrowserRouter>
      <App />
    </BrowserRouter>
  </StrictMode>,
);
