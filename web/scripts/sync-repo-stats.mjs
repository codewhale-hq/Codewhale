#!/usr/bin/env node
import { renameSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { collectRepoSnapshot } from "./repo-activity-lib.mjs";

const target = resolve(dirname(fileURLToPath(import.meta.url)), "..", "data", "repo-stats-snapshot.json");

try {
  const snapshot = await collectRepoSnapshot({ token: process.env.GITHUB_TOKEN });
  const temporary = `${target}.${process.pid}.tmp`;
  writeFileSync(temporary, `${JSON.stringify(snapshot, null, 2)}\n`);
  renameSync(temporary, target);
  const { stars, readAt, activity } = snapshot;
  console.log(`[sync-repo-stats] wrote ${stars} stars, ${activity.merged.length} merged pull requests, next milestone ${activity.milestones[0]?.title ?? "none"}, read ${readAt}`);
} catch (error) {
  console.error(`[sync-repo-stats] could not read repository numbers (${error.message}); leaving the snapshot alone.`);
  process.exit(1);
}
