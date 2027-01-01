/**
 * release-credits.ts — community credit data for the website.
 *
 * CANONICAL SOURCE: docs/CONTRIBUTORS.md
 *   That file is the full per-PR contributor record in chronological order.
 *   This module is a snapshot of the latest release's merged/harvested
 *   contributors and issue helpers, kept in sync by the release process.
 *   When cutting a release, update both docs/CONTRIBUTORS.md AND this file.
 *
 * EXTENSION PATH FOR NEW LOCALES:
 *   The arrays below are locale-agnostic (GitHub handles). Locale-specific
 *   section labels and descriptions live in the page component. To add a
 *   new locale, update the page copy — no data changes needed here.
 *
 * See also:
 *   - .github/AUTHOR_MAP for identity mapping
 *   - CHANGELOG.md for the full release narrative
 *   - https://github.com/codewhale-hq/Codewhale/graphs/contributors for the live list
 */

/** Contributors whose PRs were merged or harvested into this release. */
export const RELEASE_CONTRIBUTORS: string[] = [
  "@1RB",
  "@abdelrahmanwesamgad",
  "@AdityaVG13",
  "@akzarma",
  "@Anirban-Majumder",
  "@asto18089",
  "@axobase001",
  "@azharpratama",
  "@BaoBaoGitHub",
  "@BX166",
  "@Ciastekbatak",
  "@Cowboy9110",
  "@drdixit",
  "@founden-bot",
  "@gaord",
  "@KeithZhai",
  "@ksuvar",
  "@kwy404",
  "@laozidabo",
  "@lisniuse",
  "@NginxL",
  "@NieZhuZhu",
  "@nurlanmnn",
  "@SparkofSpike",
  "@Specstreamai",
  "@ThomShark",
  "@toarchkumar",
  "@twohappy",
  "@Walternater",
  "@yunshu0909",
  "@Zechariah-0703",
];

export const RELEASE_UNLINKED_CONTRIBUTORS: string[] = ["Inanna Malick"];

/**
 * Contributors whose work landed after the latest release and before the next
 * one. scripts/check-contributor-credit.py requires them here now; the release
 * cut moves them into RELEASE_CONTRIBUTORS with that release's changelog block.
 */
export const UNRELEASED_CONTRIBUTORS: string[] = [
  "@10n6z",
  "@7jrxt42BxFZo4iAnN4CX",
  "@aakashpadhiyar",
  "@ahad-hossin",
  "@atbe",
  "@Bleach4Ever",
  "@chronostrophe",
  "@Cowboy9110",
  "@EvanProgramming",
  "@fireheartjerry",
  "@gaord",
  "@ICEQ-JO",
  "@ilyazub",
  "@IvanWng97",
  "@Jairam479",
  "@k00ki",
  "@maralski",
  "@mariuszwsh-alt",
  "@MASHHOOD2019",
  "@NieZhuZhu",
  "@problemsolver-web",
  "@ShikiSuen",
  "@SparkofSpike",
  "@tony-aikit",
  "@tumbledseea",
  "@twohappy",
  "@ulises-jeremias",
  "@Walternater",
  "@wufei-png",
  "@yhdhaidong",
  "@yunshu0909",
  "@Zack-evo",
];

/**
 * Contributors who helped with reports, reproductions, and verification.
 * Credit covers the 0.10.6 reports recorded in docs/CONTRIBUTORS.md.
 */
export const RELEASE_HELPERS: string[] = [
  "@7jrxt42BxFZo4iAnN4CX",
  "@Android-Login-Analysis",
  "@bevis-wong",
  "@catompiler",
  "@harryvizcaino-oss",
  "@jdstark4",
  "@l1lk",
  "@LmeSzinc",
  "@luochen211",
  "@manus-pi",
  "@NarenAdithya14",
  "@onicli",
  "@plasticmemories-0823",
  "@Root-Shashank",
  "@SergiuSSoluS",
  "@thejayjetson",
  "@wjq2026",
  "@wlon",
  "@yjhannis",
  "@zachary-satterly",
  "@zt2misay2",
];
