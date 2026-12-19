# Physna path resolution

## Why this changed

Folder traversal folded ASCII case and took the first sibling on a collision.
Asset names used exact equality. Exclusive searches compared a path prefix,
and batch imports and single-asset commands split names differently. A wrong
folder UUID can affect a write just as easily as a report.

## Resolution contract

- Compare remote names exactly on every OS, including Unicode and extensions.
  Only the leading /Home component is a root alias. /home and /HOME are names.
- Normalize repeated forward slashes and optional leading/trailing slashes.
  Reject blank input and dot components before a command can act on them.
  Keep local files, output paths and raw API URLs outside this resolver.
- Resolve each component under its parent. Zero matches means missing. More
  than one exact match means ambiguous and requires a UUID. Suggestions
  never substitute for input. A UUID must not be converted back into a name
  to select a target.
- Refresh the folder cache on a miss. Keep errors distinct from absence,
  particularly where upload can create a missing folder.
- Compare containment on component boundaries. /Parts excludes /Parts2.

## Implementation and verification plan

1. Reproduce wrong-case reads and ambiguous writes with a mock API. Record
   mutation requests and assert none reach the server on resolution failure.
2. Share remote parsing, hierarchy traversal and asset lookup across listing,
   matching, metadata and mutation paths. Keep UUID traversal independent.
3. Cover case-distinct siblings in both orders, duplicate names, wrong parent
   and leaf case, root aliases, separators, cache refresh and exclusive reports.
4. Run the full Rust suite, formatting and Clippy. Use read-only live checks
   of a known folder and a wrong-case spelling. Compare Excel with CSV and
   check that rejected searches leave no output file.
5. Run macOS, Windows and Linux CI before release. Use mocks for writes.

## Where UUIDs stop

The CLI resolves a folder path to a UUID once at the command boundary.
An explicit UUID skips name selection. Root has no UUID. Folder listing and
recursive traversal still need a tree to enumerate children. Read commands
can reuse a cached hierarchy and refresh on a miss. Mutation commands start
with a fresh tree and share it across lookups during the command.

The following request shapes were checked against Physna's
[public OpenAPI definition](https://app-api.physna.com/v3/docs/swagger-ui-init.js)
(revision `74b8c38`) and the code that builds each request.

| Operation | Request identity |
| --- | --- |
| Folder contents, moves, deletes and descriptions | Folder UUID. Root contents use the API's root endpoint. |
| Asset lookup by path | Parent folder UUID, then a unique exact filename in that folder. Asset operations use the returned asset UUID. |
| Folder searches | UUIDs for the contents requests and server filters. Exclusive reports test candidate asset UUIDs against the scan. |
| Duplication reports | `folderIds` and `excludedFolderIds`. Root uses `includeHomeFolderAssets`. |
| Upload and existing-file checks | The API requires `path` or `paths`. Build full paths from server names. A folder UUID cannot disambiguate a nonunique path on these endpoints. |
| Assets without metadata | The optional `folders` filter takes comma-separated stored paths. Reject unrepresentable filters rather than dropping them. |
| Dependency resolution | Send the assembly UUID, the resolved asset UUID and the exact missing `dependencyPath` from the assembly. The latter is an assembly reference, not a tenant folder. |

Raw `pcli2 api` requests remain caller-controlled. Local paths use the host
filesystem's semantics. A concurrent server-side rename between validation
and a path-only request is still possible because those requests cannot bind
the destination to a UUID.

## Verification record

- The original resolver failed the case-distinct sibling and wrong-case
  mutation regressions. The updated suite passed 528 tests locally.
- Live read-only checks found seven assets. Selecting the folder by path and
  UUID produced identical listings, CSV rows and Excel match data. The 80%
  threshold returned eight pairs and 0% returned 21. Wrong-case inputs
  returned exit 67 and the rejected export created no workbook.
- Exclusive metadata inference selected the same four candidate UUIDs by
  reference path and UUID in dry-run mode. No live updates were sent.
- The separately ignored live snapshot comparison reported 11 differences
  between fixture 1.0.40 and revision 74b8c38. All four offline contract
  checks passed against the downloaded schema as well as the fixture.
  The tracked fixture was left unchanged.
- Local formatting and Clippy passed. Cross-platform CI remains outstanding.
