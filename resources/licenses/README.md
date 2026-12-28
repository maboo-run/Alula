# Third-party notices

Run `python3 scripts/collect-licenses.py --target aarch64-apple-darwin --output DIRECTORY`
from the Rust workspace to write the notice bundle. Cargo's locked, platform-filtered
metadata determines the dependency inventory, including build and procedural macro
dependencies. Each inventory entry records the license expression declared by the
package and the SHA-256 references to its notice texts. The text bundle deduplicates
identical notices while retaining each package's references.

The `upstream` directory provides supplemental texts for packages that omit them
from their published Cargo archives. Each supplement records its source URL.
The inventory identifies dependencies for which no standalone notice was located.
