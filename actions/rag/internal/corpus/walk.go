package corpus

import (
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

// WalkOptions controls which bills Walk discovers.
type WalkOptions struct {
	// GovbotDir is the directory `govbot clone` was pointed at — it
	// contains a repos/ subdirectory, one folder per cloned jurisdiction
	// repo (e.g. repos/il-legislation, repos/usa-legislation).
	GovbotDir string

	// Jurisdictions restricts discovery to these locale codes (matched
	// against each repo's "<locale>-legislation" directory name). Empty
	// means every cloned repo.
	Jurisdictions []string
}

// Stats summarizes what Walk found, for --dry-run reporting. Every count
// here is a real, measured number from the corpus on disk — never an
// estimate — because Phase 1 exists specifically to let stage 2+ decisions
// be made from measurement rather than a guess about the data's shape.
type Stats struct {
	ReposScanned      int
	BillsFound        int
	BillsWithNoText   int // metadata.json existed but no *_extracted.txt found
	VersionsFound     int
	AmendmentsFound   int
	AuthoritativeUsed map[string]int // version note -> count chosen as authoritative
}

// Walk discovers every bill under opts.GovbotDir and resolves its versions.
// Bills are returned in a stable order (by repo, then by bill directory
// path) so downstream output — and snapshot tests — are deterministic.
func Walk(opts WalkOptions) ([]Bill, Stats, error) {
	reposDir := filepath.Join(opts.GovbotDir, "repos")
	entries, err := os.ReadDir(reposDir)
	if err != nil {
		return nil, Stats{}, fmt.Errorf("reading %s: %w", reposDir, err)
	}

	wantJurisdiction := map[string]bool{}
	for _, j := range opts.Jurisdictions {
		wantJurisdiction[strings.ToLower(j)] = true
	}

	stats := Stats{AuthoritativeUsed: map[string]int{}}
	var bills []Bill

	for _, e := range entries {
		if !e.IsDir() {
			continue
		}
		repoName := e.Name() // e.g. "il-legislation"
		locale := strings.TrimSuffix(repoName, "-legislation")
		if len(wantJurisdiction) > 0 && !wantJurisdiction[locale] {
			continue
		}
		repoRoot := filepath.Join(reposDir, repoName)
		stats.ReposScanned++

		var metadataPaths []string
		err := filepath.WalkDir(repoRoot, func(path string, d os.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if !d.IsDir() && d.Name() == "metadata.json" && strings.Contains(path, string(filepath.Separator)+"bills"+string(filepath.Separator)) {
				metadataPaths = append(metadataPaths, path)
			}
			return nil
		})
		if err != nil {
			return nil, stats, fmt.Errorf("walking %s: %w", repoRoot, err)
		}
		sort.Strings(metadataPaths)

		for _, mp := range metadataPaths {
			bill, err := loadBill(repoRoot, mp)
			if err != nil {
				// One malformed bill shouldn't take down a run over tens
				// of thousands of others; report it as a stat, not a
				// fatal error. Government data is notoriously uneven
				// (CLAUDE.md: "What's the failure mode?").
				stats.BillsWithNoText++
				continue
			}
			stats.BillsFound++
			stats.VersionsFound += len(bill.Versions)
			for _, v := range bill.Versions {
				if v.IsAmendment {
					stats.AmendmentsFound++
				}
			}
			if v, ok := bill.Authoritative(); ok {
				stats.AuthoritativeUsed[v.Note]++
			} else {
				stats.BillsWithNoText++
			}
			bills = append(bills, bill)
		}
	}

	return bills, stats, nil
}

// loadBill reads one bill's metadata.json and discovers its versions by
// scanning files/*_extracted.txt directly — not by cross-referencing
// metadata.json's own versions[] array, which records URLs but not local
// file paths, and whose notes don't correlate with on-disk filenames in a
// way that holds across jurisdictions. Every extracted file's own header
// carries its note reliably (see extractedtext.go), so that is the single
// source of truth used here.
func loadBill(repoRoot, metadataPath string) (Bill, error) {
	m, err := readBillMetadata(metadataPath)
	if err != nil {
		return Bill{}, err
	}

	billDir := filepath.Dir(metadataPath)
	filesDir := filepath.Join(billDir, "files")
	entries, err := os.ReadDir(filesDir)
	if err != nil {
		// No files/ directory at all: a bill can exist with only
		// action-log entries and never have had its text scraped yet.
		return Bill{
			Identifier:         m.Identifier,
			Title:              m.Title,
			LegislativeSession: m.LegislativeSession,
			Jurisdiction:       localeFromJurisdictionID(m.Jurisdiction.ID),
			Subjects:           m.Subject,
			MetadataPath:       metadataPath,
			RepoRoot:           repoRoot,
		}, nil
	}

	var versions []Version
	for _, fe := range entries {
		if fe.IsDir() || !strings.HasSuffix(fe.Name(), "_extracted.txt") {
			continue
		}
		path := filepath.Join(filesDir, fe.Name())
		et, err := parseExtractedText(path)
		if err != nil {
			continue // unreadable file: skip it, don't fail the whole bill
		}
		isAmendment := isAmendmentNote(et.SourceNote)
		versions = append(versions, Version{
			Note:        et.SourceNote,
			IsAmendment: isAmendment,
			Rank:        versionRank(et.SourceNote),
			TextPath:    path,
		})
	}
	// Stable order: authoritative-version selection must be deterministic
	// across runs (and across operating systems' directory-listing order).
	sort.Slice(versions, func(i, j int) bool { return versions[i].TextPath < versions[j].TextPath })

	return Bill{
		Identifier:         m.Identifier,
		Title:              m.Title,
		LegislativeSession: m.LegislativeSession,
		Jurisdiction:       localeFromJurisdictionID(m.Jurisdiction.ID),
		Subjects:           m.Subject,
		MetadataPath:       metadataPath,
		RepoRoot:           repoRoot,
		Versions:           versions,
	}, nil
}
