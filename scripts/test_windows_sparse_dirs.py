import unittest

from windows_sparse_dirs import cone_dirs, windows_name


class ConeDirsTest(unittest.TestCase):
    def test_leaves_out_folders_holding_colon_names(self):
        paths = [
            "README.md",
            "actions/govbot/Cargo.toml",
            "actions/govbot/src/main.rs",
            "actions/govbot/mocks/a.txt",
            "actions/govbot/mocks/repos/wy/country:us/state:wy/x.json",
            "actions/govbot/mocks/repos/gu/README.md",
            "actions/format/snapshots/wy/jurisdiction_country:us.json",
            "actions/format/src/lib.py",
        ]
        self.assertEqual(
            cone_dirs(paths),
            [
                "actions/format/src",
                "actions/govbot/mocks/repos/gu",
                "actions/govbot/src",
            ],
        )

    def test_windows_names_match_govbots_layout(self):
        self.assertEqual(
            windows_name("repos/wy/country:us/state:wy/x-country:us.json"),
            "repos/wy/country_us/state_wy/x-country_us.json",
        )

    def test_whole_tree_when_nothing_has_a_colon(self):
        self.assertEqual(cone_dirs(["a/b.txt", "c/d/e.txt", "top.txt"]), ["a", "c"])


if __name__ == "__main__":
    unittest.main()
