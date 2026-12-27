export const UNCATALOGUED_MODEL = "other";

export const UNCATALOGUED_NOTE =
  "“Uncatalogued models” is every model outside the bundled public catalog reached through this provider or an OpenAI-compatible endpoint, including custom and self-hosted models. The row mixes many unknown models and describes no single one.";

export function isUncatalogued(model: string): boolean {
  return model === UNCATALOGUED_MODEL;
}

export const UNLISTED = "other";
export const UNLISTED_VERSION_LABEL = "other or unlisted version";

export function providerLabel(provider: string): string {
  return provider === UNLISTED ? "unlisted provider" : provider;
}

export function modelLabel(provider: string, model: string): string {
  if (!isUncatalogued(model)) return `${providerLabel(provider)} / ${model}`;
  return provider === UNLISTED ? "unlisted provider, uncatalogued models" : `${provider} or compatible endpoint, uncatalogued models`;
}

export function versionLabel(version: string): string {
  return version === UNLISTED || version === "unknown" ? UNLISTED_VERSION_LABEL : version;
}
