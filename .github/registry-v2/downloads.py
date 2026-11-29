#!/usr/bin/env python3
"""How often each listed project and collection was downloaded, for the index's `downloads`.

A project's count is the sum of GitHub's `download_count` for the `.smod` asset of every one of
its release rows, read from each repository's release list (one listing per repository, not one
call per release). A collection's count is the `download_count` of its counter asset in this
repository's `collection-installs` release (collection-counters.yml uploads one per collection):
the launcher downloads that asset once when a player installs the collection, so installing its
members one by one never counts towards it.

Usage: downloads.py <checkout> <out.json>

Writes {"projects": {id: count}, "collections": {id: {"installs": count, "counter": url}}}.
Anything GitHub can't answer is left out, so the index omits that count for this publish; the
script never fails a publish over a count.
"""
import json
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

COUNTER_TAG = "collection-installs"
ID = re.compile(r"[0-9A-Za-z]{8}", re.ASCII)
# Owner and repository names as GitHub allows them; the rest of the URL is the tag and asset.
ASSET = re.compile(
    r"https://github\.com/([A-Za-z0-9](?:[A-Za-z0-9-]{0,38}))/([A-Za-z0-9._-]{1,100})"
    r"/releases/download/([^/\s]{1,255})/([^/\s]{1,255})",
    re.ASCII,
)


def releases(repository):
    """Every release of `owner/name` with its assets, or None when GitHub can't list them."""
    try:
        listing = subprocess.run(
            ["gh", "api", "--paginate", "--slurp", f"repos/{repository}/releases?per_page=100"],
            check=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            timeout=120,
        ).stdout
        pages = json.loads(listing)
    except (subprocess.SubprocessError, OSError, ValueError):
        return None
    return [release for page in pages for release in page]


def asset_counts(listed):
    """`browser_download_url` to `download_count`, for one repository's releases."""
    counts = {}
    for release in listed:
        for asset in release.get("assets") or []:
            url, count = asset.get("browser_download_url"), asset.get("download_count")
            if isinstance(url, str) and isinstance(count, int) and count >= 0:
                counts[url] = count
    return counts


def project_rows(checkout):
    """Each project's id and the `.smod` URLs of its release rows."""
    rows = {}
    for project in sorted((checkout / "registry/projects").iterdir()):
        if not ID.fullmatch(project.name):
            continue
        urls = []
        for row in sorted((project / "releases").glob("*.toml")):
            try:
                url = tomllib.loads(row.read_text())["file"]["url"]
            except (OSError, ValueError, KeyError, TypeError):
                continue
            if isinstance(url, str) and ASSET.fullmatch(url):
                urls.append(url)
        if urls:
            rows[project.name] = urls
    return rows


def project_downloads(rows, listing):
    """Each project's total, from `listing` (repository to its counts, None when unlisted). A
    project whose repository couldn't be listed is left out rather than counted short."""
    totals = {}
    for project, urls in rows.items():
        total = 0
        for url in urls:
            owner, name = ASSET.fullmatch(url).group(1, 2)
            counts = listing.get(f"{owner}/{name}".lower())
            if counts is None:
                break
            total += counts.get(url, 0)
        else:
            totals[project] = total
    return totals


def collection_downloads(checkout, repository, counts):
    """Each collection with a counter asset: its installs and the counter's address."""
    out = {}
    for folder in sorted((checkout / "registry/collections").iterdir()):
        if not ID.fullmatch(folder.name):
            continue
        url = f"https://github.com/{repository}/releases/download/{COUNTER_TAG}/{folder.name}"
        if url in counts:
            out[folder.name] = {"installs": counts[url], "counter": url}
    return out


def main(checkout, out):
    checkout = Path(checkout)
    repository = os.environ.get("GITHUB_REPOSITORY", "sunrise-org/sunrise-mods")
    rows = project_rows(checkout)
    wanted = {"/".join(ASSET.fullmatch(url).group(1, 2)) for urls in rows.values() for url in urls}
    listing = {}
    for name in sorted(wanted, key=str.lower):
        listed = releases(name)
        listing[name.lower()] = None if listed is None else asset_counts(listed)
    own = releases(repository)
    counters = {}
    if own is not None:
        counters = asset_counts([r for r in own if r.get("tag_name") == COUNTER_TAG])
    result = {
        "projects": project_downloads(rows, listing),
        "collections": collection_downloads(checkout, repository, counters),
    }
    Path(out).write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")
    missing = sum(counts is None for counts in listing.values())
    print(f"Counted {len(result['projects'])} projects and {len(result['collections'])} collections"
          + (f"; {missing} repositories could not be listed." if missing else "."))


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2])
