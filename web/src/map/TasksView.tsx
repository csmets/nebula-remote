import type { Tree } from "../api";
import type { OpenMenu, Place, Selection } from "./parts";
import type { Row } from "./rows";

/** The map arranged by task: a lane for each, with its workers by project. */
export function TasksView(_: {
  tree: Tree;
  /** The sessions that pass the filter and the search. */
  rows: Row[];
  /** Every session, unfiltered: a lane's progress counts these. */
  all: Row[];
  /** Something is filtered out: lanes with nothing left step back. */
  filtering: boolean;
  now: number;
  selection: Selection;
  onSelect: (sel: Selection) => void;
  /** `task`: a session for that task, as one of its workers. */
  onNew: (place: Place & { task?: string }) => void;
  onMenu: OpenMenu;
  onHover: (agentId: string | null) => void;
}) {
  return null;
}
