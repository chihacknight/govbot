### Data repos for the site (one commit each, without files/)

Cloned from file://<tmp>/mirror (GOVBOT_CLONE_BASE_URL), not GitHub: "not on GitHub" below means not at that address.

Asked for 6; cloned 1 (<size> on disk); already there 1; required but not on GitHub 1; not on GitHub 1; empty 2; failed 0.

**Already there** (left alone; the site reads the folder as it is, not refreshed):
- own/full (folder here)

**Required but not on GitHub** (a state's history repo or only repo, which `govbot clone` stops on; renamed or made private?):
- own/gone-history

**Not on GitHub** (listed in jurisdictions.yml or archive-repos.json, but GitHub has no such public repo):
- own/gone-pair

**On GitHub but empty** (created, nothing pushed yet; not in the site):
- own/empty
- own/empty (required)
::warning::already there, not refreshed; the site reads it as it is: own/full (folder here)
::error::a required repo is not on GitHub, so the history of its state (for a one-repo state, the whole state) is missing from the site: own/gone-history
::warning::not on GitHub, not in the site: own/gone-pair
::error::a required repo is empty on GitHub, so the history of its state (for a one-repo state, the whole state) is missing from the site: own/empty
::warning::empty on GitHub (nothing pushed yet), not in the site: own/empty
