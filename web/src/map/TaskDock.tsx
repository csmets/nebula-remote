import type { Agent, Group, Tree } from "../api";
import { ColorDot } from "./colors";
import { Dot, HEAT_LOOK } from "./District";
import { orchestratorState } from "./GroupFrame";
import { heatOf } from "./model";

/** The task orchestrators, under the map's top bar: one chip each, in its
 * color, with how its orchestrator and workers are doing. Tasks draw no
 * frame on the map (they share projects), so this is where they're picked. */
export function TaskDock({
  tree,
  selected,
  onPick,
}: {
  tree: Tree;
  selected: string | null;
  onPick: (id: string) => void;
}) {
  const tasks = tree.groups.filter((g) => g.kind === "task");
  if (tasks.length === 0) return null;
  const agents = new Map(tree.agents.map((a) => [a.id, a]));
  return (
    <div className="absolute top-16 left-3 flex max-w-[calc(100vw-1.5rem)] items-center gap-1 overflow-x-auto rounded-2xl border border-line bg-surface/90 p-1 whitespace-nowrap shadow-lg backdrop-blur">
      <span className="px-2 text-[11px] font-semibold tracking-wide text-muted uppercase">Tasks</span>
      {tasks.map((t) => (
        <Chip key={t.id} task={t} agents={agents} selected={selected === t.id} onPick={onPick} />
      ))}
    </div>
  );
}

function Chip({ task, agents, selected, onPick }: { task: Group; agents: Map<string, Agent>; selected: boolean; onPick: (id: string) => void }) {
  const orchestrator = (task.orchestrator && agents.get(task.orchestrator)) || null;
  const workers = task.workers.map((id) => agents.get(id)).filter((a): a is Agent => Boolean(a));
  const state = orchestratorState(orchestrator);
  const needs = [orchestrator, ...workers].some((a) => a && heatOf(a) === "needs");
  return (
    <button
      onClick={() => onPick(task.id)}
      title={`${task.name}: orchestrator ${state.text}, ${workers.length} worker${workers.length === 1 ? "" : "s"}`}
      className={`flex items-center gap-1.5 rounded-lg px-2 py-1 text-sm hover:bg-surface-2 ${selected ? "bg-surface-2 ring-1 ring-line" : ""}`}
    >
      <ColorDot color={task.color} />
      <span className={`max-w-40 truncate font-medium ${needs ? HEAT_LOOK.needs.text : ""}`}>{task.name}</span>
      {orchestrator ? <Dot agent={orchestrator} /> : <span className="size-2.5 shrink-0 rounded-full border-2 border-muted/45" />}
      {workers.length > 0 && (
        <span className="flex items-center gap-0.5 text-xs text-muted">
          {workers.slice(0, 5).map((a) => (
            <Dot key={a.id} agent={a} />
          ))}
          {workers.length > 5 && <span className="ml-0.5">+{workers.length - 5}</span>}
        </span>
      )}
    </button>
  );
}
