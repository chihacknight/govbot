// Command govbot-rag-mcp exposes the RAG retrieval engine (BM25, dense, and
// hybrid search — internal/search, internal/dense, internal/hybrid) as MCP
// tool calls, so Claude Desktop can ask these questions directly.
//
// It is deliberately not a wrapper around the govbot-rag CLI binary: the real
// index is 1.28 GB and the vectors are 1.60 GB
// (~/dev/govbot-workspace/rag/{index.gob,vectors.bin}), so shelling out per
// call would reload ~2.9 GB on every question. This binary links the same
// internal packages the CLI links, and loads them once at startup — a second
// front end on the library, not a wrapper around the other front end.
//
// Transport is stdio only. The MCP spec requires stdout to carry nothing but
// JSON-RPC frames (a stray print anywhere disconnects the client with no
// error message); see redirectStrayStdout below for how that is enforced, not
// just hoped for. All of this server's own logging goes to stderr.
package main

import (
	"context"
	"flag"
	"fmt"
	"log/slog"
	"os"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/chihacknight/govbot/actions/rag/internal/dense"
	"github.com/chihacknight/govbot/actions/rag/internal/embed"
	"github.com/chihacknight/govbot/actions/rag/internal/hybrid"
	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/vector"
)

func main() {
	indexPath := flag.String("index", "", "the index built by 'govbot-rag index --out' (required)")
	vectorsPath := flag.String("vectors", "", "the vector file built by 'govbot-rag embed' for this same index (optional; omit to serve BM25 only, no Ollama needed)")
	ollamaURL := flag.String("ollama-url", "http://localhost:11434", "Ollama address, used only if --vectors is set")
	flag.Parse()

	logger := slog.New(slog.NewTextHandler(os.Stderr, nil)) // stderr: see the package doc comment
	slog.SetDefault(logger)

	if *indexPath == "" {
		fmt.Fprintln(os.Stderr, "error: --index is required")
		os.Exit(2)
	}

	// Take the transport's real handles before anything else runs, then
	// redirect the process-wide os.Stdin/os.Stdout so a stray fmt.Println (or
	// fmt.Scan) anywhere in a dependency can't touch the wire. This is
	// enforced, not just documented, because the symptom of getting it wrong
	// has no other signal: the client just disconnects.
	realStdin, realStdout := os.Stdin, os.Stdout
	redirectStrayStdio()

	ctx := context.Background()
	start := time.Now()
	idx, r, err := load(ctx, *indexPath, *vectorsPath, *ollamaURL)
	if err != nil {
		slog.Error("failed to load", "error", err)
		os.Exit(1)
	}
	slog.Info("loaded", "elapsed", time.Since(start), "dense", *vectorsPath != "")

	server := mcp.NewServer(&mcp.Implementation{Name: "govbot-rag", Version: "v1.0.0"}, nil)
	registerTools(server, idx, r)

	transport := &mcp.IOTransport{Reader: realStdin, Writer: realStdout}
	if err := server.Run(ctx, transport); err != nil {
		slog.Error("server exited", "error", err)
		os.Exit(1)
	}
}

// redirectStrayStdio points the global os.Stdin/os.Stdout at /dev/null and
// os.Stderr respectively. Nothing in this program is meant to read stdin or
// print to stdout again after this call — the transport already has its own
// handles, taken in main before this runs.
func redirectStrayStdio() {
	os.Stdout = os.Stderr
	if null, err := os.Open(os.DevNull); err == nil {
		os.Stdin = null
	}
}

// load builds the index and, if vectorsPath is set, the vectors and an Ollama
// connection too, returning a hybrid searcher; otherwise a BM25-only one.
func load(ctx context.Context, indexPath, vectorsPath, ollamaURL string) (*index.Index, ranker, error) {
	idx, err := index.Load(indexPath)
	if err != nil {
		return nil, nil, fmt.Errorf("loading index: %w", err)
	}
	if vectorsPath == "" {
		return idx, bm25Only{idx}, nil
	}

	store, err := vector.Load(vectorsPath)
	if err != nil {
		return nil, nil, fmt.Errorf("loading vectors: %w", err)
	}
	// The model name comes from the vector store, not a flag — the same
	// safety openDense in the CLI already has: a query can never be embedded
	// with a different model than the one that built the corpus.
	emb, err := embed.NewOllama(ctx, embed.OllamaOptions{BaseURL: ollamaURL, Model: store.Model})
	if err != nil {
		return nil, nil, err
	}
	ds, err := dense.NewSearcher(idx, store, emb)
	if err != nil {
		return nil, nil, err
	}
	return idx, hybrid.New(idx, ds, hybrid.Recommended()), nil
}
