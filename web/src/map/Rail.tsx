import type { Tree } from "../api";
import type { OpenMenu } from "./parts";
import type { Row } from "./rows";

/** The left list: every session that wants you, whatever the map shows. */
export function Rail(_: {
  tree: Tree;
  /** Every session, unfiltered: `buildRows(tree)`. */
  rows: Row[];
  now: number;
  /** The session open in the panel. */
  selected: string | null;
  /** Opens a session, or an orchestrator, in the panel. */
  onOpen: (agentId: string) => void;
  onMenu: OpenMenu;
  /** The session under the pointer, so the map can point it out. */
  onHover: (agentId: string | null) => void;
}) {
  return null;
}
