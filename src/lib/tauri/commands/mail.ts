/**
 * Typed Tauri IPC command wrappers for Mail Mode (Phase 1).
 *
 * Every registered `commands::mail::*` handler in `src-tauri/src/lib.rs` has a
 * matching literal `invoke("mail_...")` here so `scripts/check-commands.sh`
 * stays strictly balanced in both directions.
 */

import { invoke } from "@tauri-apps/api/core";
import type {
  DownloadedAttachment,
  DraftInput,
  MailAccount,
  MailIdentity,
  MailMutation,
  MailSettings,
  MailThreadDetail,
  MailThreadSummary,
  Mailbox,
  OutboxEntry,
  SavedDraft,
  SmartCategory,
} from "../mailTypes";

export async function mailListAccounts(): Promise<MailAccount[]> {
  return invoke<MailAccount[]>("mail_list_accounts");
}

export async function mailListIdentities(
  accountId: string,
): Promise<MailIdentity[]> {
  return invoke<MailIdentity[]>("mail_list_identities", { accountId });
}

export async function mailConnectFastmailOauth(): Promise<MailAccount> {
  return invoke<MailAccount>("mail_connect_fastmail_oauth");
}

export async function mailConnectApiToken(
  token: string,
  sessionUrl?: string | null,
): Promise<MailAccount> {
  return invoke<MailAccount>("mail_connect_api_token", {
    token,
    sessionUrl: sessionUrl ?? null,
  });
}

export async function mailDisconnectAccount(accountId: string): Promise<void> {
  return invoke("mail_disconnect_account", { accountId });
}

export async function mailSyncNow(accountId: string): Promise<void> {
  return invoke("mail_sync_now", { accountId });
}

export async function mailGetSettings(): Promise<MailSettings> {
  return invoke<MailSettings>("mail_get_settings");
}

export async function mailSaveSettings(settings: MailSettings): Promise<void> {
  return invoke("mail_save_settings", { settings });
}

export async function mailListMailboxes(accountId: string): Promise<Mailbox[]> {
  return invoke<Mailbox[]>("mail_list_mailboxes", { accountId });
}

export async function mailListThreads(params: {
  accountId: string;
  mailboxId?: string | null;
  smartCategory?: SmartCategory | null;
  linkedOnly?: boolean;
  limit?: number;
  offset?: number;
}): Promise<MailThreadSummary[]> {
  return invoke<MailThreadSummary[]>("mail_list_threads", {
    accountId: params.accountId,
    mailboxId: params.mailboxId ?? null,
    smartCategory: params.smartCategory ?? null,
    linkedOnly: params.linkedOnly ?? false,
    limit: params.limit ?? 50,
    offset: params.offset ?? 0,
  });
}

export async function mailGetThread(
  accountId: string,
  threadId: string,
): Promise<MailThreadDetail | null> {
  return invoke<MailThreadDetail | null>("mail_get_thread", {
    accountId,
    threadId,
  });
}

export async function mailSearch(params: {
  accountId: string;
  query: string;
  mailboxId?: string | null;
  remote?: boolean;
  limit?: number;
}): Promise<MailThreadSummary[]> {
  return invoke<MailThreadSummary[]>("mail_search", {
    accountId: params.accountId,
    query: params.query,
    mailboxId: params.mailboxId ?? null,
    remote: params.remote ?? false,
    limit: params.limit ?? 50,
  });
}

export async function mailMutateMessages(
  accountId: string,
  emailIds: string[],
  mutation: MailMutation,
): Promise<void> {
  return invoke("mail_mutate_messages", { accountId, emailIds, mutation });
}

export async function mailSaveDraft(draft: DraftInput): Promise<SavedDraft> {
  return invoke<SavedDraft>("mail_save_draft", { draft });
}

export async function mailQueueSend(params: {
  accountId: string;
  draftEmailId: string;
  identityId: string;
  subject: string;
  toSummary: string;
}): Promise<OutboxEntry> {
  return invoke<OutboxEntry>("mail_queue_send", {
    accountId: params.accountId,
    draftEmailId: params.draftEmailId,
    identityId: params.identityId,
    subject: params.subject,
    toSummary: params.toSummary,
  });
}

export async function mailCancelSend(outboxId: string): Promise<boolean> {
  return invoke<boolean>("mail_cancel_send", { outboxId });
}

export async function mailListOutbox(
  accountId?: string | null,
): Promise<OutboxEntry[]> {
  return invoke<OutboxEntry[]>("mail_list_outbox", {
    accountId: accountId ?? null,
  });
}

export async function mailDownloadAttachment(
  accountId: string,
  blobId: string,
  name: string,
): Promise<DownloadedAttachment> {
  return invoke<DownloadedAttachment>("mail_download_attachment", {
    accountId,
    blobId,
    name,
  });
}
