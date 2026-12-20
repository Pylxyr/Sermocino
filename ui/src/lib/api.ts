// Typed wrappers around the Tauri commands in src-tauri/src/commands.rs.

import { invoke } from "@tauri-apps/api/core";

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

/**
 * A rejected command's reason, as a sentence to show. Commands reject with
 * plain-language text that starts in lower case and has no full stop.
 */
export function reasonOf(err: unknown): string {
  const text = (typeof err === "string" ? err : err instanceof Error ? err.message : String(err)).trim();
  const sentence = text.charAt(0).toUpperCase() + text.slice(1);
  return /[.!?…]$/.test(sentence) ? sentence : `${sentence}.`;
}
