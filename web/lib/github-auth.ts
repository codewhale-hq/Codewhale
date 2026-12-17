const rejected = new Set<string>();

export async function withPublicFallback<T extends { status: number }>(
  token: string | undefined,
  send: (auth: Record<string, string>) => Promise<T>,
): Promise<T> {
  if (!token || rejected.has(token)) return send({});
  const response = await send({ Authorization: `Bearer ${token}` });
  if (response.status !== 401 && response.status !== 403) return response;
  if (response.status === 401) rejected.add(token);
  console.warn(`[github] GITHUB_TOKEN got ${response.status}; reading public data without it`);
  return send({});
}
