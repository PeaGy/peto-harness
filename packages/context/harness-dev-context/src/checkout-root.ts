/** Locate the source checkout that serves this process. */

import { fileURLToPath } from 'node:url'

/**
 * Resolve the checkout root, four directories above this package's source or built entry.
 * @param entryUrl - `import.meta.url` of the package entry.
 * @returns the root, or undefined in a packaged installation: its files are inside an `.asar` archive, which
 * shell commands and search tools cannot open.
 */
export function checkoutRoot(entryUrl: string): string | undefined {
  const root = fileURLToPath(new URL('../../../..', entryUrl))
  return /\.asar(?=[\\/]|$)/u.test(root) ? undefined : root
}
