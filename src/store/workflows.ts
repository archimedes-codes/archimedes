import { create } from "zustand";
import {
  createStage,
  deleteStage,
  getAutoGuards,
  getBoard,
  getBoardStrict,
  renameStage,
  reorderStages,
  setAutoGuards,
  setBoardStrict,
  setStageAuto,
  setStageNext,
  setStagePosition,
  setStagePromptPrefix,
  setStageSkill,
  type StageWithTasks,
} from "../lib/tauri";
import {
  buildWorkflowDocument,
  parseWorkflowDocument,
  type SavedWorkflowPreset,
  type WorkflowDocument,
} from "../lib/workflowFile";
import { useTasks } from "./tasks";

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
  /** Incrementing nonce bumped whenever a workflow is applied to a Space so
   *  workflow-level controls (`StrictWorkflowToggle`, `AutoChainGuards`) re-read
   *  fresh DB values cleanly. */
  appliedVersion: number;
  savePreset: (name: string, document: WorkflowDocument) => SavedWorkflowPreset;
  deletePreset: (id: string) => void;
  bumpAppliedVersion: () => void;
}

export const useWorkflows = create<WorkflowsState>((set, get) => ({
  presets: readStoredPresets(),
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

  bumpAppliedVersion: () => {
    set((s) => ({ appliedVersion: s.appliedVersion + 1 }));
  },
}));

/**
 * Snapshot a Space's current workflow (stages + strict flag + auto-chain guards)
 * into a portable `WorkflowDocument`.
 */
export async function snapshotSpaceWorkflow(
  spacePath: string,
  name: string,
  description?: string,
): Promise<WorkflowDocument> {
  const cached = useTasks.getState().boardsBySpace[spacePath];
  const [columns, strict, guards] = await Promise.all([
    cached ? Promise.resolve(cached) : getBoard(spacePath),
    getBoardStrict(spacePath),
    getAutoGuards(spacePath),
  ]);
  return buildWorkflowDocument({
    name,
    description,
    stages: columns.map((c) => c.stage),
    strict,
    guards,
    exportedAt: new Date().toISOString(),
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

  const currentColumns: StageWithTasks[] = await getBoard(spacePath);
  const existingBySlug = new Map(
    currentColumns.map((col) => [col.stage.slug, col]),
  );

  const slugMap = new Map<string, string>();
  let createdCount = 0;
  let updatedCount = 0;

  // 1. Create missing stages first so the board is never empty and the first
  //    imported stage exists as a relocation target.
  for (const node of document.nodes) {
    if (existingBySlug.has(node.id)) {
      slugMap.set(node.id, node.id);
      updatedCount += 1;
      continue;
    }
    const created = await createStage(spacePath, node.id, node.skill);
    if (created.label !== node.label) {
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
        await renameStage(spacePath, slug, node.label);
      }
      if ((prev.onEnterSkill ?? null) !== node.skill) {
        await setStageSkill(spacePath, slug, node.skill);
      }
    }
    await setStageAuto(spacePath, slug, node.auto);
    await setStagePromptPrefix(spacePath, slug, node.promptPrefix);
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
      await setStageNext(spacePath, col.stage.slug, [], []);
    }
  }

  const edgesByFrom = new Map<string, Array<{ to: string; outcome: string | null }>>();
  for (const edge of document.edges) {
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
    relocatedTasksCount += col.tasks.length;
    await deleteStage(
      spacePath,
      col.stage.slug,
      col.tasks.length > 0 ? firstImportedSlug : null,
    );
  }

  // 5. Reorder stages to match the imported node order.
  const orderedSlugs = document.nodes.map((n) => slugMap.get(n.id)!);
  await reorderStages(spacePath, orderedSlugs);

  // 6. Apply Space-level settings and refresh the board slice.
  await setBoardStrict(spacePath, document.settings.strict);
  await setAutoGuards(
    spacePath,
    document.settings.autoMaxSteps,
    document.settings.autoCeilingUsd,
  );
  await useTasks.getState().load(spacePath);
  useWorkflows.getState().bumpAppliedVersion();

  return {
    createdCount,
    updatedCount,
    removedCount: removedColumns.length,
    relocatedTasksCount,
    relocatedToLabel: relocatedTasksCount > 0 ? firstNode.label : null,
  };
}
