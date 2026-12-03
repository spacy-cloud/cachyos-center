/** Hosts `open_external` accepts (mirror of the backend allowlist). */
const ALLOWED_HOSTS = ['archlinux.org', 'wiki.archlinux.org', 'man.archlinux.org', 'cachyos.org', 'wiki.cachyos.org', 'github.com'];

/** Path of the project repository on GitHub (lower case). */
const PROJECT_REPO = '/spacy-cloud/cachyos-center';

/** `true` when the backend will open the URL; other links are only shown for copying. */
export function isOpenableUrl(url: string): boolean {
  const match = /^https:\/\/([^/:@\s]+)(\/\S*)?$/.exec(url);
  const host = match?.[1]?.toLowerCase();
  if (!host || !ALLOWED_HOSTS.includes(host)) return false;
  if (host === 'github.com') {
    // Same rule as the backend: the repository itself or a path below it, not a longer name.
    const path = (match?.[2] ?? '').toLowerCase();
    return path === PROJECT_REPO || path.startsWith(`${PROJECT_REPO}/`);
  }
  return true;
}
