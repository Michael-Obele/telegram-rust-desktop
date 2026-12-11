import * as v from "valibot";
import type { AuthState, DialogSummary, EngineEvent, EngineInfo, Message, Settings } from "./types";

export const authStateSchema = v.variant("kind", [
  v.object({ kind: v.literal("wait_credentials") }),
  v.object({ kind: v.literal("wait_phone") }),
  v.object({ kind: v.literal("wait_code"), phoneMasked: v.string(), resendInSec: v.number() }),
  v.object({ kind: v.literal("wait_password") }),
  v.object({ kind: v.literal("ready") }),
  v.object({ kind: v.literal("logging_out") }),
  v.object({ kind: v.literal("closed") }),
]);

export const dialogSummarySchema = v.object({
  chatId: v.string(), title: v.string(), kind: v.picklist(["user", "group", "channel"]),
  hue: v.number(), lastText: v.string(), lastAt: v.number(), lastFromMe: v.boolean(),
  lastRead: v.boolean(), unread: v.number(), pinned: v.boolean(), muted: v.boolean(),
  archived: v.boolean(), online: v.boolean(),
});

export const messageMediaSchema = v.object({
  kind: v.picklist(["none", "photo", "video", "voice", "file"]),
  label: v.nullable(v.string()), durationSec: v.nullable(v.number()),
});
export const reactionSchema = v.object({ emoji: v.string(), count: v.number(), mine: v.boolean() });
export const messageSchema = v.object({
  id: v.string(), chatId: v.string(), author: v.string(), fromMe: v.boolean(),
  text: v.string(), at: v.number(), replyToId: v.nullable(v.string()), edited: v.boolean(),
  reactions: v.array(reactionSchema), media: messageMediaSchema,
});

export const settingsSchema = v.object({
  theme: v.picklist(["system", "light", "dark"]), textSize: v.number(),
  enterToSend: v.boolean(), downloadsDir: v.string(),
});
export const engineInfoSchema = v.object({ kind: v.string(), label: v.string(), spike: v.boolean() });
export const credentialsResponseSchema = v.object({ hasCredentials: v.boolean() });
export const logoutResponseSchema = v.object({ wiped: v.boolean() });
export const deleteResponseSchema = v.object({ deletedId: v.string() });
export const downloadStartSchema = v.object({ transferId: v.string() });
export const okResponseSchema = v.object({ ok: v.boolean() });
export const accountSummarySchema = v.object({
  id: v.string(), displayName: v.string(), phoneMasked: v.nullable(v.string()), unread: v.number(),
});

export const engineEventSchema = v.object({
  seq: v.number(), accountId: v.string(),
  kind: v.picklist(["auth_state", "dialog_upsert", "message_upsert", "message_remove", "download_progress", "unread_totals", "connection"]),
  data: v.unknown(),
});

export function parseAuthState(input: unknown): AuthState { return v.parse(authStateSchema, input) as AuthState; }
export function parseDialogs(input: unknown): DialogSummary[] { return v.parse(v.array(dialogSummarySchema), input) as unknown as DialogSummary[]; }
export function parseDialog(input: unknown): DialogSummary { return v.parse(dialogSummarySchema, input) as unknown as DialogSummary; }
export function parseMessages(input: unknown): Message[] { return v.parse(v.array(messageSchema), input) as unknown as Message[]; }
export function parseMessage(input: unknown): Message { return v.parse(messageSchema, input) as unknown as Message; }
export function parseSettings(input: unknown): Settings { return v.parse(settingsSchema, input) as unknown as Settings; }
export function parseEngineInfo(input: unknown): EngineInfo { return v.parse(engineInfoSchema, input) as unknown as EngineInfo; }
export function parseAccounts(input: unknown): { id: string; displayName: string; phoneMasked: string | null; unread: number }[] {
  return v.parse(v.array(accountSummarySchema), input) as unknown as { id: string; displayName: string; phoneMasked: string | null; unread: number }[];
}
export function parseEngineEvent(input: unknown): EngineEvent {
  const e = v.parse(engineEventSchema, input);
  // Validate data payload per kind where a schema exists.
  if (e.kind === "auth_state") parseAuthState(e.data);
  else if (e.kind === "dialog_upsert") parseDialog(e.data);
  else if (e.kind === "message_upsert") parseMessage(e.data);
  else if (e.kind === "message_remove") v.parse(v.object({ chatId: v.string(), messageId: v.string() }), e.data);
  else if (e.kind === "download_progress") v.parse(v.object({ transferId: v.string(), messageId: v.string(), percent: v.number() }), e.data);
  else if (e.kind === "unread_totals") v.parse(v.object({ total: v.number() }), e.data);
  else if (e.kind === "connection") v.parse(v.object({ online: v.boolean() }), e.data);
  return e as unknown as EngineEvent;
}
export function parseCredentialsResponse(input: unknown): { hasCredentials: boolean } { return v.parse(credentialsResponseSchema, input); }
export function parseLogoutResponse(input: unknown): { wiped: boolean } { return v.parse(logoutResponseSchema, input); }
export function parseDeleteResponse(input: unknown): { deletedId: string } { return v.parse(deleteResponseSchema, input); }
export function parseDownloadStart(input: unknown): { transferId: string } { return v.parse(downloadStartSchema, input); }
export function parseOkResponse(input: unknown): { ok: boolean } { return v.parse(okResponseSchema, input); }
export function parseSearchHits(input: unknown) {
  return v.parse(v.array(v.object({ messageId: v.string(), chatId: v.string(), snippet: v.string() })), input);
}