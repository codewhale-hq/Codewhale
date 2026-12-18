import type { ChangelogRelease } from "./changelog.generated";
import type { PublishedReleaseFact } from "./facts";
import { compareVersions } from "./features";

export function changelogStatus(
  release: Pick<ChangelogRelease, "version" | "date" | "unreleased" | "sourceCandidate">,
  published: PublishedReleaseFact | null,
  workspaceVersion: string | null,
) {
  if (published && published.version === release.version) {
    return { candidate: false, date: published.publishedAt, publishedUrl: published.url };
  }
  const comparison = published && compareVersions(release.version, published.version);
  const candidate = !release.unreleased && (
    comparison === null ? release.sourceCandidate || release.version === workspaceVersion : comparison > 0
  );
  return { candidate, date: candidate ? null : release.date, publishedUrl: null };
}
