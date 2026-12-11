export type AuthState =
  | { kind: "wait_credentials" }
  | { kind: "wait_phone" }
  | { kind: "wait_code"; phoneMasked: string; resendInSec: number }
  | { kind: "wait_password" }
  | { kind: "ready" }
  | { kind: "logging_out" }
  | { kind: "closed" };

export type DialogKind = "user" | "group" | "channel";
export type Folder = "all" | "pinned" | "archive" | "unread";

export interface DialogSummary {
  chatId: string;
  title: string;
  kind: DialogKind;
  hue: number;
  lastText: string;
  lastAt: number;
  lastFromMe: boolean;
  lastRead: boolean;
  unread: number;
  pinned: boolean;
  muted: boolean;
  archived: boolean;
  online: boolean;
}

export type MediaKind = "none" | "photo" | "video" | "voice" | "file";
export interface MessageMedia {
  kind: MediaKind;
  label: string | null;
  durationSec: number | null;
}
export interface Reaction {
  emoji: string;
  count: number;
  mine: boolean;
}
export interface Message {
  id: string;
  chatId: string;
  author: string;
  fromMe: boolean;
  text: string;
  at: number;
  replyToId: string | null;
  edited: boolean;
  reactions: Reaction[];
  media: MessageMedia;
}

export type ThemeName = "system" | "light" | "dark";
export interface Settings {
  theme: ThemeName;
  textSize: number;
  enterToSend: boolean;
  downloadsDir: string;
}

export interface EngineInfo {
  kind: string;
  label: string;
  spike: boolean;
}
export interface AccountSummary {
  id: string;
  displayName: string;
  phoneMasked: string | null;
  unread: number;
}
export interface IpcErrorShape {
  code: string;
  message: string;
}
export type EngineEventKind =
  | "auth_state"
  | "dialog_upsert"
  | "message_upsert"
  | "message_remove"
  | "download_progress"
  | "unread_totals"
  | "connection";

export interface EngineEvent {
  seq: number;
  accountId: string;
  kind: EngineEventKind;
  data: unknown;
}
export interface MessageRemoveData { chatId: string; messageId: string }
export interface DownloadProgressData { transferId: string; messageId: string; percent: number }
export interface UnreadTotalsData { total: number }
export interface ConnectionData { online: boolean }
export interface SearchHit { messageId: string; chatId: string; snippet: string }

export interface EngineClient {
  readonly transport: "tauri" | "browser-mock";
  engineInfo(): Promise<EngineInfo>;
  credentialsSet(args: { apiId: string; apiHash: string }): Promise<{ hasCredentials: boolean }>;
  authStateGet(): Promise<AuthState>;
  authSubmit(args: { field: "phone" | "code" | "password"; value: string }): Promise<AuthState>;
  accountsList(): Promise<AccountSummary[]>;
  accountsLogout(): Promise<{ wiped: boolean }>;
  dialogsLoad(args: { folder: Folder }): Promise<DialogSummary[]>;
  chatHistoryLoad(args: { chatId: string; beforeId: string | null; limit: number }): Promise<Message[]>;
  messageSend(args: { chatId: string; text: string; replyToId: string | null; media?: MessageMedia }): Promise<Message>;
  messageEdit(args: { messageId: string; text: string }): Promise<Message>;
  messageDelete(args: { messageId: string; forEveryone: boolean }): Promise<{ deletedId: string }>;
  messageForward(args: { messageId: string; toChatId: string }): Promise<Message>;
  messageToggleReaction(args: { messageId: string; emoji: string }): Promise<Message>;
  mediaDownload(args: { messageId: string }): Promise<{ transferId: string }>;
  mediaCancel(args: { transferId: string }): Promise<{ ok: boolean }>;
  searchMessages(args: { query: string; chatId: string | null }): Promise<SearchHit[]>;
  settingsGet(): Promise<Settings>;
  settingsSet(args: { patch: Partial<Settings> }): Promise<Settings>;
  onEvent(handler: (event: EngineEvent) => void): Promise<() => void>;
}