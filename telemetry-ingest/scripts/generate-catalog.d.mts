export interface CatalogSets {
  providers: string[];
  models: string[];
}
export function catalogSets(assets?: URL): CatalogSets;
export function renderCatalog(sets: CatalogSets): string;
