"""downloads.py's pure parts: totals from release listings, and what is left out."""
import json
import tempfile
import unittest
from pathlib import Path

import downloads

VILLAGE = "https://github.com/EAnathos/sunrise-villagefolk/releases/download/v1.0.0/villagefolk-1.0.0.smod"
VILLAGE_2 = "https://github.com/EAnathos/sunrise-villagefolk/releases/download/v1.0.1/villagefolk-1.0.1.smod"
OTHER = "https://github.com/someone/elsewhere/releases/download/v2/thing-2.smod"


class Downloads(unittest.TestCase):
    def test_a_project_adds_up_its_releases_and_an_unlisted_repository_leaves_it_out(self):
        rows = {"0NGqlII7": [VILLAGE, VILLAGE_2], "Zz91kLmN": [OTHER]}
        listing = {
            "eanathos/sunrise-villagefolk": {VILLAGE: 40, VILLAGE_2: 2, VILLAGE + ".sigstore.json": 9},
            "someone/elsewhere": None,
        }
        self.assertEqual(downloads.project_downloads(rows, listing), {"0NGqlII7": 42})

    def test_only_assets_with_a_count_are_read(self):
        listed = [{"assets": [
            {"browser_download_url": VILLAGE, "download_count": 3},
            {"browser_download_url": OTHER, "download_count": -1},
            {"browser_download_url": None, "download_count": 5},
        ]}, {"assets": None}]
        self.assertEqual(downloads.asset_counts(listed), {VILLAGE: 3})

    def test_release_rows_and_collections_are_read_from_the_checkout(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            releases = root / "registry/projects/0NGqlII7/releases"
            releases.mkdir(parents=True)
            (releases / "1.0.0.toml").write_text(f'version = "1.0.0"\n\n[file]\nurl = "{VILLAGE}"\n')
            (releases / "bad.toml").write_text("not = [toml")
            (root / "registry/projects/not-an-id").mkdir()
            (root / "registry/collections/4pggl9jF").mkdir(parents=True)
            (root / "registry/collections/AF3mCwGJ").mkdir(parents=True)
            self.assertEqual(downloads.project_rows(root), {"0NGqlII7": [VILLAGE]})
            counter = "https://github.com/sunrise-org/sunrise-mods/releases/download/collection-installs/4pggl9jF"
            found = downloads.collection_downloads(root, "sunrise-org/sunrise-mods", {counter: 12})
            self.assertEqual(found, {"4pggl9jF": {"installs": 12, "counter": counter}})
            json.dumps(found)


if __name__ == "__main__":
    unittest.main()
