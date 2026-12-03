/** Hosts `open_external` accepts (mirror of the backend allowlist). */
const ALLOWED_HOSTS = ['archlinux.org', 'wiki.archlinux.org', 'man.archlinux.org', 'cachyos.org', 'wiki.cachyos.org', 'github.com'];

/** Control, whitespace and invisible characters; the backend rejects the same set. */
const FORBIDDEN_CHARS = /[\u0000-\u001f\u007f-\u009f\s\u00ad\u200b-\u200f\u202a-\u202e\u2060-\u2064\u2066-\u2069\ufeff]/u;

/** `..`/`.` segments, also percent-encoded or with backslashes (browsers resolve them). */
function hasDotSegments(path: string): boolean {
  return path.includes('\\') || path.toLowerCase().includes('%2e') || path.split('/').some((segment) => segment === '.' || segment === '..');
}

/** Path of the project repository on GitHub (lower case). */
const PROJECT_REPO = '/spacy-cloud/cachyos-center';

/** `true` when the backend will open the URL; other links are only shown for copying. */
export function isOpenableUrl(url: string): boolean {
  if ([...url].length > 2048 || FORBIDDEN_CHARS.test(url)) return false;
  const match = /^https:\/\/([^/:@\s]+)(\/\S*)?$/.exec(url);
  const host = match?.[1]?.toLowerCase();
  if (!host || !ALLOWED_HOSTS.includes(host)) return false;
  if (host === 'github.com') {
    // Same rule as the backend: the repository itself or a path below it, not a longer name.
    const path = (match?.[2] ?? '').toLowerCase();
    if (hasDotSegments(path)) return false;
    return path === PROJECT_REPO || path.startsWith(`${PROJECT_REPO}/`);
  }
  return true;
}
