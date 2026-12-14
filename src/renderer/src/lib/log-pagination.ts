/** Select one bounded page, counting backwards from the newest items. */
export function pageFromEnd<T>(items: readonly T[], requestedPage: number, pageSize: number) {
  const pages = Math.max(1, Math.ceil(items.length / pageSize));
  const page = Math.max(0, Math.min(requestedPage, pages - 1));
  const end = Math.max(0, items.length - page * pageSize);
  const start = Math.max(0, end - pageSize);
  return { entries: items.slice(start, end), page, pages, total: items.length };
}
