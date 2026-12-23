export interface SnapshotPull {
  number: number;
  title: string;
  url: string;
  login: string;
  avatar: string;
  mergedAt: string;
  firstTime: boolean;
}
export interface SnapshotMilestone {
  title: string;
  url: string;
  open: number;
  closed: number;
}
export interface SnapshotContributor {
  login: string;
  avatar: string;
  at: string;
}
export const ACTIVITY_WINDOW_DAYS: number;
export const CONTRIBUTOR_WINDOW_DAYS: number;
export const COMMIT_PAGE_CAP: number;
export const SEARCH_RESULT_CAP: number;
export const READ_DEADLINE_MS: number;
export const READ_MAX_BYTES: number;
export const DEFAULT_REPO: string;
export function readCappedJson(
  url: string,
  options?: { headers?: Record<string, string>; fetchImpl?: typeof fetch; deadlineMs?: number; maxBytes?: number },
): Promise<unknown>;
export function windowStart(readAtIso: string, days?: number): string;
export function mergedPullFromSearchItem(item: unknown): SnapshotPull | null;
export function contributorFromUser(user: unknown, at: unknown): SnapshotContributor | null;
export function contributorsFromCommit(row: unknown): SnapshotContributor[];
export function latestContributors(entries: SnapshotContributor[]): SnapshotContributor[];
export function versionedMilestones(rows: unknown): SnapshotMilestone[];
export interface RepoSnapshot {
  stars: number;
  forks: number;
  openIssues: number;
  openPulls: number;
  readAt: string;
  activity: { windowDays: number; merged: SnapshotPull[]; contributors?: SnapshotContributor[]; milestones: SnapshotMilestone[] };
}
export function collectRepoSnapshot(options?: {
  repo?: string;
  token?: string;
  fetchImpl?: typeof fetch;
  now?: () => number;
  sleep?: (ms: number) => Promise<unknown>;
}): Promise<RepoSnapshot>;
