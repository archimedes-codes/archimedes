import { create } from "zustand";
import {
  createStage,
  deleteStage,
  deleteWorkflowFile,
  getAutoGuards,
  getBoard,
  getBoardStrict,
  getWorkflowGraph,
  listWorkflowFiles,
  renameStage,
  reorderStages,
  replaceWorkflowGraph,
  saveWorkflowFile,
  setAutoGuards,
  setBoardStrict,
  setStageAuto,
  setStageNext,
  setStagePosition,
  setStagePromptPrefix,
  setStageSkill,
  type StageWithTasks,
  type WorkflowActionInput,
  type WorkflowEdgeInput,
  type WorkflowFileScope,
} from "../lib/tauri";
import {
  buildWorkflowDocument,
  normalizeWorkflowSlug,
  parseWorkflowDocument,
  serializeWorkflowDocument,
  WORKFLOW_FILE_VERSION_V2,
  type SavedWorkflowPreset,
  type WorkflowDocument,
} from "../lib/workflowFile";
import { useTasks } from "./tasks";
import { useWorkflowGraph } from "./workflowGraph";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "./targetGeneration";

export interface DiscoveredWorkflowFile {
  slug: string;
  scope: WorkflowFileScope;
  path: string;
  document: WorkflowDocument;
}

const STORAGE_KEY = "archimedes:saved-workflows:v1";

function readStoredPresets(): SavedWorkflowPreset[] {
  if (typeof window === "undefined" || !window.localStorage) return [];
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const presets: SavedWorkflowPreset[] = [];
    for (const item of parsed) {
      if (
        typeof item !== "object" ||
        item === null ||
        typeof item.id !== "string" ||
        typeof item.name !== "string" ||
        typeof item.savedAt !== "number"
      ) {
        continue;
      }
      const checked = parseWorkflowDocument(JSON.stringify(item.document));
      if (checked.ok) {
        presets.push({
          id: item.id,
          name: item.name,
          savedAt: item.savedAt,
          document: checked.document,
        });
      }
    }
    return presets;
  } catch {
    return [];
  }
}

function writeStoredPresets(presets: SavedWorkflowPreset[]): void {
  if (typeof window === "undefined" || !window.localStorage) return;
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(presets));
  } catch {
    // Storage quota / private mode — keep in-memory state working.
  }
}

function makePresetId(name: string): string {
  const slug = name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return `wf_${slug || "preset"}_${Date.now().toString(36)}`;
}

interface WorkflowsState {
  presets: SavedWorkflowPreset[];
  /** Workflows discovered from `<space>/.agents/workflows/` and `~/.agents/workflows/`. */
  fileWorkflowsBySpace: Record<string, DiscoveredWorkflowFile[]>;
  loadingFilesBySpace: Record<string, boolean>;
  /** Incrementing nonce bumped whenever a workflow is applied to a Space so
   *  workflow-level controls (`StrictWorkflowToggle`, `AutoChainGuards`) re-read
   *  fresh DB values cleanly. */
  appliedVersion: number;
  savePreset: (name: string, document: WorkflowDocument) => SavedWorkflowPreset;
  deletePreset: (id: string) => void;
  loadFileWorkflows: (spacePath: string) => Promise<DiscoveredWorkflowFile[]>;
  saveWorkflowToDisk: (params: {
    spacePath: string;
    scope: WorkflowFileScope;
    name: string;
    document: WorkflowDocument;
  }) => Promise<DiscoveredWorkflowFile>;
  deleteWorkflowFromDisk: (params: {
    spacePath: string;
    scope: WorkflowFileScope;
    slug: string;
  }) => Promise<void>;
  bumpAppliedVersion: () => void;
}

export const useWorkflows = create<WorkflowsState>((set, get) => ({
  presets: readStoredPresets(),
  fileWorkflowsBySpace: {},
  loadingFilesBySpace: {},
  appliedVersion: 0,

  savePreset: (name, document) => {
    const trimmed = name.trim() || document.name || "Untitled Workflow";
    const normalizedDoc: WorkflowDocument = { ...document, name: trimmed };
    const existing = get().presets.find(
      (p) => p.name.toLowerCase() === trimmed.toLowerCase(),
    );
    const entry: SavedWorkflowPreset = {
      id: existing ? existing.id : makePresetId(trimmed),
      name: trimmed,
      savedAt: Date.now(),
      document: normalizedDoc,
    };
    const next = existing
      ? get().presets.map((p) => (p.id === existing.id ? entry : p))
      : [entry, ...get().presets];
    writeStoredPresets(next);
    set({ presets: next });
    return entry;
  },

  deletePreset: (id) => {
    const next = get().presets.filter((p) => p.id !== id);
    writeStoredPresets(next);
    set({ presets: next });
  },

  loadFileWorkflows: async (spacePath) => {
    const generation = currentTargetGeneration();
    set((s) => ({
      loadingFilesBySpace: { ...s.loadingFilesBySpace, [spacePath]: true },
    }));
    try {
      const entries = await listWorkflowFiles(spacePath);
      if (!isCurrentTargetGeneration(generation)) return [];
      const discovered: DiscoveredWorkflowFile[] = [];
      for (const entry of entries) {
        const parsed = parseWorkflowDocument(entry.content);
        if (parsed.ok) {
          discovered.push({
            slug: entry.slug,
            scope: entry.scope,
            path: entry.path,
            document: parsed.document,
          });
        }
      }
      set((s) => ({
        fileWorkflowsBySpace: { ...s.fileWorkflowsBySpace, [spacePath]: discovered },
        loadingFilesBySpace: { ...s.loadingFilesBySpace, [spacePath]: false },
      }));
      return discovered;
    } catch {
      if (!isCurrentTargetGeneration(generation)) return [];
      set((s) => ({
        loadingFilesBySpace: { ...s.loadingFilesBySpace, [spacePath]: false },
      }));
      return get().fileWorkflowsBySpace[spacePath] ?? [];
    }
  },

  saveWorkflowToDisk: async ({ spacePath, scope, name, document }) => {
    const generation = currentTargetGeneration();
    const trimmed = name.trim() || document.name || "Untitled Workflow";
    const slug = normalizeWorkflowSlug(trimmed) || "workflow";
    const normalizedDoc: WorkflowDocument = { ...document, name: trimmed };
    const saved = await saveWorkflowFile({
      spacePath,
      scope,
      slug,
      content: serializeWorkflowDocument(normalizedDoc),
    });
    const discovered: DiscoveredWorkflowFile = {
      slug: saved.slug,
      scope: saved.scope,
      path: saved.path,
      document: normalizedDoc,
    };
    if (!isCurrentTargetGeneration(generation)) return discovered;
    set((s) => {
      const existing = s.fileWorkflowsBySpace[spacePath] ?? [];
      const filtered = existing.filter(
        (item) => !(item.scope === discovered.scope && item.slug === discovered.slug),
      );
      const next = [...filtered, discovered].sort((a, b) => {
        if (a.scope !== b.scope) return a.scope === "project" ? -1 : 1;
        return a.slug.localeCompare(b.slug);
      });
      return {
        fileWorkflowsBySpace: { ...s.fileWorkflowsBySpace, [spacePath]: next },
      };
    });
    return discovered;
  },

  deleteWorkflowFromDisk: async ({ spacePath, scope, slug }) => {
    const generation = currentTargetGeneration();
    await deleteWorkflowFile({ spacePath, scope, slug });
    if (!isCurrentTargetGeneration(generation)) return;
    set((s) => {
      const existing = s.fileWorkflowsBySpace[spacePath] ?? [];
      return {
        fileWorkflowsBySpace: {
          ...s.fileWorkflowsBySpace,
          [spacePath]: existing.filter(
            (item) => !(item.scope === scope && item.slug === slug),
          ),
        },
      };
    });
  },

  bumpAppliedVersion: () => {
    set((s) => ({ appliedVersion: s.appliedVersion + 1 }));
  },
}));

/**
 * Snapshot a Space's current workflow (stages + v2 actions/edges + strict flag +
 * auto-chain guards) into a portable `WorkflowDocument`.
 */
export async function snapshotSpaceWorkflow(
  spacePath: string,
  name: string,
  description?: string,
): Promise<WorkflowDocument> {
  const cached = useTasks.getState().boardsBySpace[spacePath];
  const cachedGraph = useWorkflowGraph.getState().graphBySpace[spacePath];
  const [columns, strict, guards, graph] = await Promise.all([
    cached ? Promise.resolve(cached) : getBoard(spacePath),
    getBoardStrict(spacePath),
    getAutoGuards(spacePath),
    // NO `.catch(() => null)`, and the three siblings above it are the reason: they all
    // propagate, and an unread graph was therefore the ONE failure this snapshot could
    // swallow. `null` made an unreadable graph indistinguishable from an EMPTY one, so
    // Save wrote and Export downloaded a document with no actions and no edge rules — a
    // file that looks complete and reproduces nothing. Both callers already catch and
    // render `describeIpcError` (`WorkflowFileActions.tsx`'s save and export handlers),
    // so the honest failure reaches a person instead of shipping a silent half-document.
    cachedGraph ? Promise.resolve(cachedGraph) : getWorkflowGraph(spacePath),
  ]);
  return buildWorkflowDocument({
    name,
    description,
    stages: columns.map((c) => c.stage),
    strict,
    guards,
    exportedAt: new Date().toISOString(),
    v2Actions: graph?.actions,
    v2Edges: graph?.edges,
  });
}

export interface ApplyWorkflowSummary {
  createdCount: number;
  updatedCount: number;
  removedCount: number;
  relocatedTasksCount: number;
  relocatedToLabel: string | null;
}

/**
 * Replace a Space's workflow with `document`:
 * 1. Create missing stages (locking in exact slugs, then applying labels).
 * 2. Update surviving stages' properties and canvas positions.
 * 3. Clear outgoing edges on stages to be removed and apply imported edges.
 * 4. Delete removed stages, relocating any cards they hold to the first imported stage.
 * 5. Reorder stages to match the imported node order.
 * 6. Write Space-level Strict and Auto-chain guard settings and refresh the board.
 */
export async function applyWorkflowToSpace(
  spacePath: string,
  document: WorkflowDocument,
): Promise<ApplyWorkflowSummary> {
  if (document.nodes.length === 0) {
    throw new Error("Cannot apply an empty workflow.");
  }
  const generation = currentTargetGeneration();

  const currentColumns: StageWithTasks[] = await getBoard(spacePath);
  const existingBySlug = new Map(
    currentColumns.map((col) => [col.stage.slug, col]),
  );

  const slugMap = new Map<string, string>();
  let createdCount = 0;
  let updatedCount = 0;
  const staleSummary = (): ApplyWorkflowSummary => ({
    createdCount,
    updatedCount,
    removedCount: 0,
    relocatedTasksCount: 0,
    relocatedToLabel: null,
  });
  if (!isCurrentTargetGeneration(generation)) return staleSummary();

  // 1. Create missing stages first so the board is never empty and the first
  //    imported stage exists as a relocation target.
  for (const node of document.nodes) {
    if (existingBySlug.has(node.id)) {
      slugMap.set(node.id, node.id);
      updatedCount += 1;
      continue;
    }
    if (!isCurrentTargetGeneration(generation)) return staleSummary();
    const created = await createStage(spacePath, node.id, node.skill);
    if (created.label !== node.label) {
      if (!isCurrentTargetGeneration(generation)) return staleSummary();
      await renameStage(spacePath, created.slug, node.label);
    }
    slugMap.set(node.id, created.slug);
    createdCount += 1;
  }

  // 2. Apply node properties (label, skill, auto, promptPrefix, position).
  for (const node of document.nodes) {
    const slug = slugMap.get(node.id)!;
    const prev = existingBySlug.get(slug)?.stage;
    if (prev) {
      if (prev.label !== node.label) {
        if (!isCurrentTargetGeneration(generation)) return staleSummary();
        await renameStage(spacePath, slug, node.label);
      }
      if ((prev.onEnterSkill ?? null) !== node.skill) {
        if (!isCurrentTargetGeneration(generation)) return staleSummary();
        await setStageSkill(spacePath, slug, node.skill);
      }
    }
    if (!isCurrentTargetGeneration(generation)) return staleSummary();
    await setStageAuto(spacePath, slug, node.auto);
    if (!isCurrentTargetGeneration(generation)) return staleSummary();
    await setStagePromptPrefix(spacePath, slug, node.promptPrefix);
    if (!isCurrentTargetGeneration(generation)) return staleSummary();
    await setStagePosition(
      spacePath,
      slug,
      node.position ? node.position.x : null,
      node.position ? node.position.y : null,
    );
  }

  const keptSlugs = new Set(document.nodes.map((n) => slugMap.get(n.id)!));
  const removedColumns = currentColumns.filter(
    (col) => !keptSlugs.has(col.stage.slug),
  );
  const removedSlugSet = new Set(removedColumns.map((col) => col.stage.slug));

  // 3. Clear edges on removed stages and write imported transitions so no
  //    remaining stage points at a column about to be deleted.
  for (const col of removedColumns) {
    if (col.stage.nextSlugs && col.stage.nextSlugs.length > 0) {
      if (!isCurrentTargetGeneration(generation)) return staleSummary();
      await setStageNext(spacePath, col.stage.slug, [], []);
    }
  }

  const edgesByFrom = new Map<string, Array<{ to: string; outcome: string | null }>>();
  for (const edge of document.edges) {
    if (
      (edge.sourceKind && edge.sourceKind !== "stage") ||
      (edge.targetKind && edge.targetKind !== "stage")
    ) {
      continue;
    }
    const fromSlug = slugMap.get(edge.from);
    const toSlug = slugMap.get(edge.to);
    if (!fromSlug || !toSlug || fromSlug === toSlug) continue;
    const list = edgesByFrom.get(fromSlug) ?? [];
    list.push({ to: toSlug, outcome: edge.outcome });
    edgesByFrom.set(fromSlug, list);
  }

  for (const node of document.nodes) {
    const slug = slugMap.get(node.id)!;
    const outgoing = edgesByFrom.get(slug) ?? [];
    const prevNext = existingBySlug.get(slug)?.stage.nextSlugs;
    const prevPointedToRemoved =
      Array.isArray(prevNext) && prevNext.some((s) => removedSlugSet.has(s));

    if (node.transitions === "explicit" || outgoing.length > 0 || prevPointedToRemoved) {
      if (!isCurrentTargetGeneration(generation)) return staleSummary();
      await setStageNext(
        spacePath,
        slug,
        outgoing.map((e) => e.to),
        outgoing.map((e) => e.outcome),
      );
    }
  }

  // 4. Delete removed stages, relocating any cards to the first imported stage.
  const firstNode = document.nodes[0]!;
  const firstImportedSlug = slugMap.get(firstNode.id)!;
  let relocatedTasksCount = 0;
  for (const col of removedColumns) {
    if (!isCurrentTargetGeneration(generation)) return staleSummary();
    relocatedTasksCount += col.tasks.length;
    await deleteStage(
      spacePath,
      col.stage.slug,
      col.tasks.length > 0 ? firstImportedSlug : null,
    );
  }

  // 5. Reorder stages to match the imported node order.
  const orderedSlugs = document.nodes.map((n) => slugMap.get(n.id)!);
  if (!isCurrentTargetGeneration(generation)) return staleSummary();
  await reorderStages(spacePath, orderedSlugs);

  // 6. Replace v2 workflow actions and edges when present (or clear stale ones).
  //
  // THE CLEAR IS UNCONDITIONAL, and the reason is the v1 half of the same defect: a
  // version-1 document carries no actions and its edges are Stage→Stage only, so
  // `isV2Doc` was false for it and the destination's EXISTING v2 graph survived the
  // import untouched. `advise.rs` prefers `workflow_edges` over the legacy
  // `stages.next_slugs` mirror whenever v2 edges exist, so tasks kept following the
  // workflow the user had just replaced while the board showed the new one. Replacing the
  // graph with the EMPTY set is what "this document has no v2 graph" means.
  const isV2Doc =
    document.version === WORKFLOW_FILE_VERSION_V2 ||
    (document.actions !== undefined && document.actions.length > 0) ||
    document.edges.some(
      (e) =>
        e.sourceKind !== undefined ||
        e.targetKind !== undefined ||
        e.auto !== undefined ||
        e.sessionMode !== undefined,
    );
  {
    const actionInputs: WorkflowActionInput[] = isV2Doc
      ? // FRESH IDS, AND THE EDGE REFERENCES REWRITTEN TO MATCH. `workflow_actions.id`
        // is the PRIMARY KEY **GLOBALLY** — `space_path` is an ordinary column and the
        // index on it is non-unique — so two Spaces CANNOT both own an action with the
        // same id, and copying a saved workflow's ids into a second Space made the
        // insert fail with `UNIQUE constraint failed` while the source Space still owned
        // those rows. The document's ids are therefore treated as LOCAL NAMES: each one
        // is mapped to a freshly generated id here, and every edge endpoint that names an
        // action is rewritten through the same map. `id: null` is what
        // `replace_workflow_graph` generates for, so the map is built before the call and
        // the generated ids are the ones the edges carry.
        (() => {
          const actions = document.actions ?? [];
          const idMap = new Map<string, string>();
          actions.forEach((a, index) => {
            idMap.set(a.id, `act_import_${index}_${Date.now().toString(36)}`);
          });
          return actions.map((a) => ({
            id: idMap.get(a.id) ?? null,
            kind: a.kind,
            label: a.label,
            configJson: a.configJson,
            positionX: a.position ? a.position.x : null,
            positionY: a.position ? a.position.y : null,
          }));
        })()
      : [];
    const stageBySlug = new Map(document.nodes.map((n) => [slugMap.get(n.id) ?? n.id, n]));
    // The action-id map, read back off the inputs this call will write. Built here rather
    // than inside the IIFE above so the edge loop below and the action list cannot drift.
    const actionIdMap = new Map<string, string>();
    if (isV2Doc) {
      (document.actions ?? []).forEach((a, index) => {
        const written = actionInputs[index];
        if (written?.id) actionIdMap.set(a.id, written.id);
      });
    }
    const edgeInputs: WorkflowEdgeInput[] = [];
    for (const edge of document.edges) {
      const sourceKind = edge.sourceKind ?? "stage";
      const targetKind = edge.targetKind ?? "stage";
      const sourceId =
        sourceKind === "stage"
          ? (slugMap.get(edge.from) ?? edge.from)
          : (actionIdMap.get(edge.from) ?? edge.from);
      const targetId =
        targetKind === "stage"
          ? (slugMap.get(edge.to) ?? edge.to)
          : (actionIdMap.get(edge.to) ?? edge.to);
      const fallbackAuto =
        sourceKind === "stage" ? Boolean(stageBySlug.get(sourceId)?.auto) : true;
      edgeInputs.push({
        sourceKind,
        sourceId,
        sourcePort: edge.fromPort ?? "out",
        targetKind,
        targetId,
        auto: edge.auto ?? fallbackAuto,
        outcome: edge.outcome,
        sessionMode: edge.sessionMode ?? "new",
        sortOrder: edgeInputs.length,
      });
    }
    // THE FAILURE REACHES THE DIALOG. `.catch(() => null)` swallowed a refused
    // replacement and reported success, so a shared workflow that could not be applied
    // left the destination's stages CHANGED and its graph untouched, and the summary
    // counted it as applied. A rejected graph replacement is now thrown: the caller
    // (`ApplyWorkflowDialog`) already surfaces a throw, which is the honest channel for
    // "the workflow you applied did not apply".
    if (!isCurrentTargetGeneration(generation)) return staleSummary();
    await replaceWorkflowGraph(spacePath, actionInputs, edgeInputs);
  }

  // 7. Apply Space-level settings and refresh the board & v2 graph slices.
  if (!isCurrentTargetGeneration(generation)) return staleSummary();
  await setBoardStrict(spacePath, document.settings.strict);
  if (!isCurrentTargetGeneration(generation)) return staleSummary();
  await setAutoGuards(
    spacePath,
    document.settings.autoMaxSteps,
    document.settings.autoCeilingUsd,
  );
  if (isCurrentTargetGeneration(generation)) {
    await useTasks.getState().load(spacePath);
    if (!isCurrentTargetGeneration(generation)) return staleSummary();
    await useWorkflowGraph.getState().load(spacePath).catch(() => null);
    if (isCurrentTargetGeneration(generation)) {
      useWorkflows.getState().bumpAppliedVersion();
    }
  }

  return {
    createdCount,
    updatedCount,
    removedCount: removedColumns.length,
    relocatedTasksCount,
    relocatedToLabel: relocatedTasksCount > 0 ? firstNode.label : null,
  };
}
