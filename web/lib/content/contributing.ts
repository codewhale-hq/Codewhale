import type { IconName } from "@/components/icon";
import { FACTS } from "../facts.generated";
import type { LocalizedText } from "./vocabulary";

export interface ContributionPath {
  title: LocalizedText;
  body: LocalizedText;
  href: string;
  icon: IconName;
}

export const SKILL_CONTRIBUTION: ContributionPath = {
  title: { en: "Share a skill", zh: "分享技能" },
  body: {
    en: "Package a checklist or report format with the two-file plugin tutorial.",
    zh: "用两文件插件教程，将清单或报告格式打包为可分享的技能。",
  },
  href: `https://github.com/codewhale-hq/Codewhale/blob/${FACTS.latestPublishedRelease?.tag ?? "main"}/docs/PLUGIN_AUTHORING.md`,
  icon: "layers",
};
