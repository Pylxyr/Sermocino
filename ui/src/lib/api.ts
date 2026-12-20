// Typed wrappers around the Tauri commands in src-tauri/src/commands.rs,
// setup.rs and bot.rs, and the events they send.

import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Profile = "real" | "test";

/** Counts from the open database (`DbStats` in sermocino-core). */
export interface DbStats {
  viewers: number;
  totalPoints: number;
  timers: number;
  schemaVersion: number;
}

/** What `get_status` reports (`StatusDto`). */
export interface Status {
  profile: Profile;
  dataDir: string;
  dbPath: string;
  logsDir: string;
  /** Where a database that won't open is moved to. */
  backupsDir: string;
  /** `null` while the database is not open. */
  stats: DbStats | null;
  /** Why there are no stats, in plain language. */
  error: string | null;
}

export function getStatus(): Promise<Status> {
  return invoke<Status>("get_status");
}

export function openDataFolder(): Promise<void> {
  return invoke<void>("open_data_folder");
}

/**
 * Moves a database that won't open into the backups folder and starts a fresh
 * one. Resolves to the moved file's new path.
 */
export function recoverDatabase(): Promise<string> {
  return invoke<string>("recover_database");
}

/**
 * Switches to `profile`: Sermocino closes the current database, opens that
 * profile's own and remembers the choice for the next start. Resolves to the
 * new status; a database that won't open is reported there, not rejected.
 */
export function switchProfile(profile: Profile): Promise<Status> {
  return invoke<Status>("switch_profile", { profile });
}

/** The two Twitch accounts: the one that writes in chat, and the channel's. */
export type Account = "bot" | "broadcaster";

/** A Twitch account that is signed in (`SignedInDto`). */
export interface SignedIn {
  login: string;
}

/** What `get_setup` reports (`SetupDto`). The client secret never comes back. */
export interface Setup {
  /** The saved client ID, or `null` before the app is set up. */
  clientId: string | null;
  /** Who is signed in as the bot under the current profile. */
  bot: SignedIn | null;
  /** Who is signed in as the channel under the current profile. */
  broadcaster: SignedIn | null;
  /** To list as the OAuth redirect URL in the Twitch developer console. */
  redirectUrl: string;
  /** The app and both sign-ins are saved, so the bot can start. */
  complete: boolean;
}

export function getSetup(): Promise<Setup> {
  return invoke<Setup>("get_setup");
}

/**
 * Saves the Twitch app's client ID and secret in Windows Credential Manager.
 * Rejects with what to fix when either is empty, has spaces or is too long.
 */
export function saveAppCredentials(clientId: string, clientSecret: string): Promise<void> {
  return invoke<void>("save_app_credentials", { clientId, clientSecret });
}

/**
 * Signs in `account` under the current profile. No browser opens: `onLink`
 * gets the link to Twitch's sign-in page, for the owner to copy into the
 * browser where that account is signed in, and this resolves once the browser
 * comes back. Rejects with what to do when the sign-in is cancelled, times out
 * after 5 minutes, or uses the Twitch account already signed in as the other
 * account. Starting another sign-in stops this one.
 */
export function signIn(account: Account, onLink: (url: string) => void): Promise<SignedIn> {
  const link = new Channel<string>();
  link.onmessage = onLink;
  return invoke<SignedIn>("sign_in", { account, link });
}

/** Stops the sign-in in progress; its `signIn` call rejects. */
export function cancelSignIn(): Promise<void> {
  return invoke<void>("cancel_sign_in");
}

/** Forgets the sign-in of `account` under the current profile. */
export function signOut(account: Account): Promise<void> {
  return invoke<void>("sign_out", { account });
}

/** Where the bot is (`BotState` in sermocino-core). */
export type BotState =
  | { kind: "stopped" }
  | { kind: "starting" }
  /** Reading chat in `channel` as `bot` (both are Twitch logins). */
  | { kind: "connected"; channel: string; bot: string }
  /** The connection dropped; the next try starts in `retryInSecs` seconds. */
  | { kind: "reconnecting"; attempt: number; retryInSecs: number }
  /**
   * Stopped on its own. `reason` is plain-language text in the style of a
   * command rejection (show it with `reasonOf`); `signInAgain` names the
   * account to sign in again in Setup, when that is the way out.
   */
  | { kind: "failed"; reason: string; signInAgain: Account | null };

/** Starting, connected or reconnecting: there is a bot to stop. */
export function isRunning(state: BotState | null): boolean {
  return state?.kind === "starting" || state?.kind === "connected" || state?.kind === "reconnecting";
}

/**
 * Starts the bot for the current profile; does nothing while it runs. How it
 * goes arrives as `bot-state` events, ending in `failed` if it can't run.
 */
export function startBot(): Promise<void> {
  return invoke<void>("start_bot");
}

/** Stops the bot and resolves once its connection to Twitch has closed. */
export function stopBot(): Promise<void> {
  return invoke<void>("stop_bot");
}

export function getBotState(): Promise<BotState> {
  return invoke<BotState>("get_bot_state");
}

/** Calls `handler` with every change of the bot's state. */
export function onBotState(handler: (state: BotState) => void): Promise<UnlistenFn> {
  return listen<BotState>("bot-state", (event) => handler(event.payload));
}

/**
 * A rejected command's reason, as a sentence to show. Commands reject with
 * plain-language text that starts in lower case and has no full stop.
 */
export function reasonOf(err: unknown): string {
  const text = (typeof err === "string" ? err : err instanceof Error ? err.message : String(err)).trim();
  const sentence = text.charAt(0).toUpperCase() + text.slice(1);
  return /[.!?…]$/.test(sentence) ? sentence : `${sentence}.`;
}
