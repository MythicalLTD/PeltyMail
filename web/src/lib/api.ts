export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

async function request<T>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const res = await fetch(`/api${path}`, {
    method,
    signal,
    credentials: 'same-origin',
    headers: body !== undefined ? { 'content-type': 'application/json' } : undefined,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  let data: any = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = null;
  }
  if (!res.ok) {
    throw new ApiError(res.status, data?.error || `Request failed (${res.status})`);
  }
  return data as T;
}

export const api = {
  get: <T>(p: string) => request<T>('GET', p),
  post: <T>(p: string, b?: unknown, signal?: AbortSignal) => request<T>('POST', p, b ?? {}, signal),
  put: <T>(p: string, b?: unknown) => request<T>('PUT', p, b ?? {}),
  patch: <T>(p: string, b?: unknown) => request<T>('PATCH', p, b ?? {}),
  del: <T>(p: string) => request<T>('DELETE', p),
  /** Sends a file as the raw request body (images: avatars, backgrounds). */
  upload: async <T>(p: string, file: Blob): Promise<T> => {
    const res = await fetch(`/api${p}`, { method: 'PUT', credentials: 'same-origin', headers: { 'content-type': file.type || 'application/octet-stream' }, body: file });
    const data = await res.json().catch(() => null);
    if (!res.ok) throw new ApiError(res.status, data?.error || `Upload failed (${res.status})`);
    return data as T;
  },
};

// ------------------------------------------------------------------- types

export interface Me {
  id: number;
  email: string;
  name: string;
  is_admin: boolean;
  admin_role?: string;
  permissions?: string[];
  has_password: boolean;
  passkeys: number;
  totp_enabled: boolean;
  requires_2fa_setup: boolean;
  email_verified: boolean;
  avatar: number | null;
  background: number | null;
}

export interface BrandAssets {
  logo_light: number | null;
  logo_dark: number | null;
  favicon: number | null;
  icon: number | null;
}

export interface SetupStatus {
  needs_setup: boolean;
  allow_registration: boolean;
  invite_only?: boolean;
  require_2fa?: boolean;
  app_name: string;
  short_name?: string;
  description?: string;
  accent?: string;
  assets?: BrandAssets;
  secure_context: boolean;
  version: string;
}

export interface AdminUser {
  id: number;
  email: string;
  name: string;
  is_admin: boolean;
  admin_role?: string;
  avatar?: number | null;
  accounts: number;
  email_verified: boolean;
  created_at: string;
}

export interface AdminUserDetail {
  id: number;
  email: string;
  name: string;
  is_admin: boolean;
  admin_role?: string;
  avatar?: number | null;
  accounts: number;
  email_verified: boolean;
  created_at: string;
  accounts_list: { id: number; name: string; email: string }[];
  passkeys: number;
  sessions: { id: number; device: string; ip: string | null; created_at: string; last_seen_at: string | null }[];
  push_devices: { id: number; device_name: string; created_at: string }[];
}

export interface AdminInvite {
  id: number;
  email: string;
  name: string;
  kind: string;
  is_admin: boolean;
  created_by: number | null;
  expires_at: string;
  accepted_at: string | null;
  last_sent_at: string | null;
  created_at: string;
}

export interface AdminOverview {
  users: number;
  admins: number;
  waiting_for_mailbox: number;
  unverified: number;
  pending_invites: number;
  accounts: number;
  idle_running: number;
}

export interface AdminSyncRow {
  account_id: number;
  user_id: number;
  name: string;
  email: string;
  idle: boolean;
  folder: string | null;
  done: number;
  total: number;
}

export interface AdminSettings {
  allow_registration: boolean;
  invite_only: boolean;
  require_2fa: boolean;
  feature_calendar?: boolean;
  feature_ai?: boolean;
  feature_pgp?: boolean;
  feature_shared_mail?: boolean;
  feature_public_notes?: boolean;
  system_mail_account_id: number | null;
  my_accounts: { id: number; name: string; email: string }[];
  app_name: string;
  short_name: string;
  description: string;
  accent: string;
  assets: BrandAssets;
}

export interface AuthSession {
  id: number;
  device: string;
  ip: string | null;
  created_at: string;
  last_seen_at: string | null;
  current: boolean;
}

export interface LoginResult extends Me {
  needs_2fa?: never;
  ceremony?: never;
}

export interface LoginNeeds2fa {
  needs_2fa: true;
  ceremony: string;
}

export type Security = 'tls' | 'starttls' | 'none';

export interface Account {
  id: number;
  webmail_url: string | null;
  name: string;
  email: string;
  color: string;
  imap_host: string;
  imap_port: number;
  imap_security: Security;
  imap_username: string;
  smtp_host: string;
  smtp_port: number;
  smtp_security: Security;
  smtp_username: string;
  accept_invalid_certs: boolean;
  notify: boolean;
  auth_type: 'password' | 'google' | 'microsoft' | 'jmap' | 'ews';
  position: number;
  /** Shared to the current user (not owned). */
  shared?: boolean;
  can_write?: boolean;
  can_send?: boolean;
}

export interface OAuthProviders {
  link: ('google' | 'microsoft')[];
  login: { id: string; name: string }[];
}

export interface ConnectedLogin {
  id: number;
  provider: string;
  email: string | null;
  created_at: string;
}

export function oauthStart(provider: string, purpose: 'link' | 'login' | 'connect', returnTo?: string) {
  const q = new URLSearchParams({ purpose });
  if (returnTo) q.set('return', returnTo);
  window.location.assign(`/api/oauth/${provider}/start?${q}`);
}

export interface EwsAccountInput {
  /** Defaults to the email address. */
  username: string;
  password: string;
  /** Left empty, the server finds it with Autodiscover. */
  host_url: string;
  oab_url?: string;
  webmail_url?: string | null;
  email?: string;
}

export interface AccountInput {
  name: string;
  email: string;
  color?: string;
  imap_host: string;
  imap_port: number;
  imap_security: Security;
  imap_username: string;
  imap_password?: string;
  smtp_host: string;
  smtp_port: number;
  smtp_security: Security;
  smtp_username?: string;
  smtp_password?: string;
  accept_invalid_certs: boolean;
  notify?: boolean;
  skip_test?: boolean;
}

export interface Identity {
  id: number;
  account_id: number;
  name: string;
  email: string;
  wildcard: boolean;
  reply_to: string | null;
  signature: string | null;
  color: string;
  is_default: boolean;
  notify: boolean;
  can_send: boolean;
  avatar: number | null;
}

export interface Folder {
  path: string;
  name: string;
  delimiter: string | null;
  special: 'inbox' | 'sent' | 'drafts' | 'trash' | 'junk' | 'archive' | null;
  selectable: boolean;
  unread: number | null;
  total: number | null;
  /** Parent folder path, sent by servers without path delimiters (Exchange). */
  parent?: string | null;
}

export interface Addr {
  name: string | null;
  address: string;
}

export interface IdentityMatch {
  identity_id: number;
  address: string;
}

export interface Summary {
  uid: number;
  subject: string;
  from: Addr | null;
  to: Addr[];
  cc: Addr[];
  date: number;
  seen: boolean;
  flagged: boolean;
  answered: boolean;
  draft: boolean;
  size: number;
  has_attachments: boolean;
  identity: IdentityMatch | null;
  preview: string;
  message_id: string | null;
  thread_root: string | null;
  thread_count?: number;
  account_id?: number;
  /** inbox tab, where it is known */
  category?: string;
  folder?: string;
  list_id?: string | null;
}

export interface MessagePage {
  folder: string;
  total: number;
  page: number;
  page_size: number;
  has_more: boolean;
  /** page to ask for next, when it is not simply the following one */
  next?: number | null;
  /** total only counts what was looked at */
  partial?: boolean;
  messages: Summary[];
}

export interface AttachmentInfo {
  index: number;
  filename: string;
  content_type: string;
  size: number;
  inline: boolean;
}

export interface SenderCheck {
  verdict: 'verified' | 'failed' | 'unknown';
  by: string;
  /** a provider known to remove results that a sender wrote into the mail */
  reliable: boolean;
  dkim?: { result: string; domain?: string };
  spf?: { result: string; domain?: string };
  dmarc?: { result: string; domain?: string };
  /** encrypted on its way to that server */
  tls?: boolean;
}

export interface Detail extends Summary {
  reply_to: Addr[];
  message_id: string | null;
  in_reply_to: string | null;
  references: string[];
  text: string | null;
  html: string | null;
  remote_images: number;
  attachments: AttachmentInfo[];
  list_unsubscribe: string | null;
  /** the sender takes a one-click request (RFC 8058) */
  list_unsubscribe_post?: boolean;
  bcc: Addr[];
  draft_id: string | null;
  invite?: Invite;
  invite_status?: string | null;
  disposition_notification_to?: string | null;
  mdn_status?: string | null;
  is_read_receipt?: boolean;
  /** what the receiving server found out about the sender */
  sender_check?: SenderCheck;
  /** signed or encrypted with S/MIME; the rest is already decrypted */
  smime?: SmimeInfo;
}

export interface InviteAttendee {
  email: string;
  name: string | null;
  status: string;
}

export interface Invite {
  method: string;
  uid: string;
  sequence: number;
  summary: string;
  location: string | null;
  description: string | null;
  start: number | null;
  end: number | null;
  all_day: boolean;
  tzid: string | null;
  organizer: InviteAttendee | null;
  attendees: InviteAttendee[];
}

export interface OutboxItem {
  id: number;
  account_id: number;
  subject: string;
  recipients: string;
  send_at: number;
  status: 'pending' | 'sending' | 'failed';
  error: string | null;
}

export interface SnoozedItem {
  id: number;
  account_id: number;
  folder: string;
  subject: string;
  sender: string;
  wake_at: number;
}

/** A sent message still waiting for an answer. */
export interface Followup {
  id: number;
  account_id: number;
  message_id: string;
  subject: string;
  recipients: string;
  sent_at: number;
  due_at: number;
  reminded: boolean;
}

export interface ContactInfo {
  id: number;
  email: string;
  name: string | null;
  times: number;
}

export type LookStyle = 'glass' | 'solid' | 'simple' | 'float';

export type Background = 'none' | 'mesh' | 'aurora' | 'grain' | 'dots' | 'custom';

export interface Prefs {
  undo_seconds: number;
  background: Background;
  glass: boolean;
  style: LookStyle;
  /** 0 = tint only, 100 = heavy frost. only applies when style is glass */
  glass_amount: number;
  /** 0 = vivid backdrop, 100 = quiet / heavily dimmed */
  bg_dim: number;
  remote_avatars: boolean;
  /** ask before deleting mail */
  confirm_delete: boolean;
  theme: 'dark' | 'light' | 'auto';
  /** accent color slug (blue, teal, green, …) */
  accent: string;
  /** desktop sidebar width in px */
  sidebar_width: number;
  /** accounts folded shut in the sidebar */
  collapsed_accounts: number[];
  /** mailbox opened last */
  last_account: number | null;
  /** hints the user closed ("promo", "push-sidebar") */
  dismissed: string[];
  /** opt-in Disposition-Notification-To on send */
  request_read_receipt?: boolean;
  /** take out hidden images that report an opened mail; on unless false */
  block_trackers?: boolean;
  /** take tracking labels out of links; on unless false */
  clean_links?: boolean;
  /** sort the inbox into tabs; on unless false */
  inbox_tabs?: boolean;
  /** theme, letters and width of notes, such as "paper-serif-wide" */
  notes_look?: string;
  /** languages of the spelling checker, such as "en,de"; '' = those of the browser, 'off' = none */
  spell_langs?: string;
  /** words it accepts */
  spell_words?: string[];
}

export interface PasskeyInfo {
  id: number;
  name: string;
  created_at: string;
  last_used_at: string | null;
}

export interface Device {
  id: number;
  device_name: string;
  created_at: string;
  current: boolean;
}

export interface SendInput {
  identity_id: number;
  from_address?: string;
  to: string[];
  cc: string[];
  bcc: string[];
  subject: string;
  text: string;
  html?: string;
  in_reply_to?: string;
  references?: string[];
  reply?: { account_id: number; folder: string; uid: number };
  attachments: { filename: string; content_type: string; data: string }[];
  send_at?: number;
  draft_id?: string;
  /** PGP/MIME Content-Type (incl. boundary) */
  mime_content_type?: string;
  /** PGP/MIME body matching mime_content_type */
  mime_body?: string;
  /** remind me when nobody answered after this many days */
  remind_days?: number;
  smime_sign?: boolean;
  smime_encrypt?: boolean;
}

export interface SmimeCert {
  id: number;
  /** we have the private key */
  own: boolean;
  name: string;
  emails: string[];
  issuer: string;
  not_after: number;
  expired: boolean;
  can_encrypt: boolean;
  fingerprint: string;
}

export interface SmimeInfo {
  encrypted: boolean;
  /** why it could not be decrypted */
  error: string | null;
  signature: {
    verdict: 'valid' | 'unknown_issuer' | 'other_signer' | 'changed' | 'unsupported';
    name: string;
    email: string;
    issuer: string;
    fingerprint: string;
    expired: boolean;
  } | null;
}

export type MailAction = 'read' | 'unread' | 'flag' | 'unflag' | 'move' | 'delete' | 'archive' | 'spam';

// ------------------------------------------------------ automation

export interface RuleConditions {
  match_all: boolean;
  from?: string | null;
  to?: string | null;
  subject?: string | null;
  has_attachment?: boolean | null;
  body?: string | null;
  list_id?: string | null;
  header_name?: string | null;
  header_contains?: string | null;
  size_gt?: number | null;
  to_me_only?: boolean | null;
  regex?: string | null;
  /** subject | body | from | any */
  regex_field?: string | null;
}

export interface RuleActions {
  move_to?: string | null;
  mark_read: boolean;
  star: boolean;
  notify?: 'never' | 'always' | null;
  webhook_id?: number | null;
  /** PeltyMail label ids to apply (add-only). */
  label_ids?: number[];
}

export interface Rule {
  id: number;
  name: string;
  enabled: boolean;
  position: number;
  account_id: number | null;
  conditions: RuleConditions;
  actions: RuleActions;
}

export interface Template {
  id: number;
  name: string;
  subject: string;
  body: string;
}

export interface Webhook {
  id: number;
  name: string;
  kind: 'discord' | 'json';
  url_hint: string;
  has_secret: boolean;
  filter_to: string | null;
  account_id: number | null;
  enabled: boolean;
  last_status: string | null;
}
