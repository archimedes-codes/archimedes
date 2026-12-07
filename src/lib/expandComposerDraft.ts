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
 * Expand `$skill` / `@agent` / `#task` mentions while masking `[image #N]`
 * attachment markers so they are never mistaken for `#` task mentions.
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
