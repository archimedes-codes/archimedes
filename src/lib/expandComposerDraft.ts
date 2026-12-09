import { expandMentions, taskMentionsNeedCatalog } from "./skills";
import type {
  AgentDefinitionDto,
  SkillInfo,
  TaskMentionEntry,
} from "./tauri";

export interface ExpandDraftMentionsArgs {
  rawText: string;
  skills: SkillInfo[];
  agents: AgentDefinitionDto[];
  tasks: TaskMentionEntry[];
  catalogIsCold?: () => boolean;
  ensureTaskCatalog?: () => Promise<TaskMentionEntry[] | null>;
}

/**
 * Expand `$skill` / `@agent` / `#task` mentions while masking RETIRED
 * `[image #N]` attachment markers so their `#` is never mistaken for a `#` task
 * mention.
 *
 * ONLY THE RETIRED SPELLING NEEDS THE MASK. The marker `imageMarker()` writes
 * today is `[image-N]` — no `$`, no `@`, no `#` — so it passes through expansion
 * untouched (measured, not assumed). The mask is here for text written by
 * v0.19.0 and earlier, which still carries `[image #N]` and whose `#` WOULD
 * expand as a task mention if it reached `expandMentions` unmasked.
 */
export async function expandDraftMentions({
  rawText,
  skills,
  agents,
  tasks,
  catalogIsCold,
  ensureTaskCatalog,
}: ExpandDraftMentionsArgs): Promise<string> {
  const marks: string[] = [];
  const masked = rawText.replace(/\[image #(\d+)\]/g, (marker) => {
    marks.push(marker);
    return "\uE000";
  });
  if (marks.length > 0 && rawText.includes("\uE000")) {
    return rawText;
  }
  let tasksForSend = tasks;
  if (
    catalogIsCold &&
    ensureTaskCatalog &&
    taskMentionsNeedCatalog(masked, tasks) &&
    catalogIsCold()
  ) {
    const loaded = await ensureTaskCatalog();
    if (loaded !== null) tasksForSend = loaded;
  }
  const expanded = expandMentions(masked, {
    skills,
    agents,
    tasks: tasksForSend,
  });
  let markIndex = 0;
  return expanded.replace(/\uE000/g, () =>
    markIndex < marks.length ? marks[markIndex++] : "\uE000",
  );
}
