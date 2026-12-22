/** Hosts `open_external` accepts (mirror of the backend allowlist). */
const ALLOWED_HOSTS = ['archlinux.org', 'wiki.archlinux.org', 'man.archlinux.org', 'cachyos.org', 'wiki.cachyos.org', 'github.com'];

/** Control, whitespace and invisible characters; the backend rejects the same set. */
const FORBIDDEN_CHARS = /[\u0000-\u001f\u007f-\u009f\s\u00ad\u200b-\u200f\u202a-\u202e\u2060-\u2064\u2066-\u2069\ufeff]/u;


/** Path of the project repository on GitHub (lower case). */
const PROJECT_REPO = '/spacy-cloud/cachyos-center';

/** Allowed characters of a path segment below the repository (same rule as the backend). */
const SEGMENT = /^[\p{Alphabetic}\p{N}\-_.+~@=,]+$/u;

/**
 * Whether a GitHub path stays inside the project repository: the repository or a path below it,
 * segments from a positive list and never `.` or `..`. Browsers and GitHub resolve many spellings
 * of `..` (`%2e%2e`, `..\`, `..;`), so no list of forbidden spellings is enough.
 */
function insideProjectRepo(rawPath: string): boolean {
  const path = rawPath.toLowerCase().split(/[?#]/)[0] ?? '';
  if (!path.startsWith(PROJECT_REPO)) return false;
  const rest = path.slice(PROJECT_REPO.length);
  if (rest !== '' && !rest.startsWith('/')) return false;
  return rest
    .split('/')
    .filter((segment) => segment !== '')
    .every((segment) => segment !== '.' && segment !== '..' && SEGMENT.test(segment));
}

/** `true` when the backend will open the URL; other links are only shown for copying. */
export function isOpenableUrl(url: string): boolean {
  if ([...url].length > 2048 || FORBIDDEN_CHARS.test(url)) return false;
  const match = /^https:\/\/([^/:@\s]+)(\/\S*)?$/.exec(url);
  const host = match?.[1]?.toLowerCase();
  if (!host || !ALLOWED_HOSTS.includes(host)) return false;
  if (host === 'github.com') return insideProjectRepo(match?.[2] ?? '');
  return true;
}
