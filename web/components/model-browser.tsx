"use client";

import { useState } from "react";
import { Icon } from "./icon";
import { fill } from "@/lib/i18n/template";
import { formatModelDate, type DirectoryCopy } from "@/lib/content/models";
import { filterDirectory, type ModelDirectory } from "@/lib/model-directory";

const PAGE_SIZE = 8;

export function ModelBrowser({ directory, copy, dateLocale, checked }: {
  directory: ModelDirectory;
  copy: DirectoryCopy;
  dateLocale: string;
  checked: string;
}) {
  const [query, setQuery] = useState("");
  const [provider, setProvider] = useState("");
  const [limit, setLimit] = useState(PAGE_SIZE);
  const matches = filterDirectory(directory, query, provider);
  const visible = matches.slice(0, limit);
  const labels = new Map(directory.providers.map((p) => [p.id, p.label]));
  const number = new Intl.NumberFormat(dateLocale);
  const tokens = (value: number | null) => value === null ? copy.unknown : number.format(value);

  return (
    <div className="model-browser">
      <div className="model-filters">
        <div className="search-field">
          <Icon name="search" className="search-field-icon" />
          <input type="search" value={query} className="search-input" aria-label={copy.search}
            placeholder={copy.search} onChange={(event) => { setQuery(event.target.value); setLimit(PAGE_SIZE); }} />
        </div>
        <select className="search-input" value={provider} aria-label={copy.filter}
          onChange={(event) => { setProvider(event.target.value); setLimit(PAGE_SIZE); }}>
          <option value="">{copy.all}</option>
          {directory.providers.map((p) => <option key={p.id} value={p.id}>{p.label}</option>)}
        </select>
      </div>
      <div className="model-summary models-meta">
        <span role="status">{matches.length === 0 ? copy.empty :
          fill(matches.length === 1 ? copy.single : copy.count, {
            shown: number.format(visible.length), total: number.format(matches.length),
          })}</span>
        <time dateTime={directory.updated}>{checked}</time>
      </div>
      {!matches.length ? (
        <button type="button" className="btn btn-secondary" onClick={() => { setQuery(""); setProvider(""); setLimit(PAGE_SIZE); }}>
          {copy.reset}
        </button>
      ) : (
        <div className="group-card">
          {visible.map((model) => {
            const ids = [...new Set(model.routes.map((route) => route.provider))];
            return (
              <details key={model.key} className="disclosure-row">
                <summary>
                  <span className="model-description">
                    <bdi>{model.name}</bdi>
                    <span className="models-meta">
                      {ids.slice(0, 3).map((id) => labels.get(id)).join(" · ")}
                      {ids.length > 3 ? ` +${ids.length - 3}` : ""}
                    </span>
                  </span>
                  {model.date && <time className="models-meta tabular" dateTime={model.date}>
                    <span className="sr-only">{copy.released} </span>{formatModelDate(model.date, dateLocale)}
                  </time>}
                  <Icon name="chevron-down" className="disclosure-chevron" />
                </summary>
                <div className="disclosure-body">
                  <ul className="model-offerings">
                    {model.routes.map((route) => (
                      <li key={JSON.stringify([route.provider, route.id])}>
                        <div>
                          <span className="sr-only">{copy.provider} </span>
                          <span>{labels.get(route.provider)}</span>
                          {route.name && route.name !== model.name && <bdi className="models-meta">{route.name}</bdi>}
                          <span className="sr-only">{copy.id} </span>
                          <code dir="ltr">{route.id}</code>
                        </div>
                        <div><span className="models-meta">{copy.context}</span><span className="tabular">{tokens(route.context)}</span></div>
                        <div><span className="models-meta">{copy.output}</span><span className="tabular">{tokens(route.output)}</span></div>
                      </li>
                    ))}
                  </ul>
                </div>
              </details>
            );
          })}
        </div>
      )}
      {matches.length > visible.length && (
        <button className="btn btn-secondary" type="button" onClick={() => setLimit(limit + 20)}>{copy.more}</button>
      )}
    </div>
  );
}
