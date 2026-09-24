package vector

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"hash/crc32"
	"io"
	"math"
	"os"
)

// File layout, all integers little-endian:
//
//	"GBVEC001"                        8-byte magic
//	uint32 n, then n bytes            the Manifest as JSON
//	blocks, repeated:
//	    uint32 rows, uint32 cut       how many vectors, how many were truncated
//	    int32  x rows                 document numbers
//	    int32  x cut                  documents that were truncated
//	    float32 x rows*Dim            the vectors
//	    uint32                        CRC-32 of everything in the block
//
// It is written in blocks, appended as a run goes, because embedding takes
// about an hour. A run that stops leaves complete blocks plus possibly one
// half-written one; the half-written one is detected and dropped, and the run
// resumes from what is safely on disk.
const magic = "GBVEC001"

// maxBlockRows guards against reading a corrupt block header as a huge size.
const maxBlockRows = 1 << 22

// Writer appends blocks of vectors to a store file.
type Writer struct {
	f *os.File
	m Manifest
}

// Create starts a new store file. It refuses to overwrite an existing one, so
// an hour of embedding is not lost to a mistyped path; use OpenAppend to
// continue one.
func Create(path string, m Manifest) (*Writer, error) {
	if m.Dim <= 0 || m.Model == "" {
		return nil, fmt.Errorf("manifest needs a model and a positive dimension, got %+v", m)
	}
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o644)
	if err != nil {
		return nil, fmt.Errorf("creating %s: %w", path, err)
	}
	mj, _ := json.Marshal(m)
	header := append([]byte(magic), 0, 0, 0, 0)
	binary.LittleEndian.PutUint32(header[len(magic):], uint32(len(mj)))
	header = append(header, mj...)
	if _, err := f.Write(header); err != nil {
		f.Close()
		return nil, err
	}
	return &Writer{f: f, m: m}, nil
}

// OpenAppend continues an existing store file. The manifest given must match
// the one on disk exactly (same model, dimension, and index), or nothing is
// touched: continuing with a different model would mix incomparable vectors.
// A half-written last block is cut off. It returns the store as it stands, so
// the caller can see which documents are already done.
func OpenAppend(path string, m Manifest) (*Writer, *Store, error) {
	s, validEnd, err := read(path)
	if err != nil {
		return nil, nil, err
	}
	if s.Manifest != m {
		return nil, nil, fmt.Errorf("%w: file has %+v, this run has %+v", ErrMismatch, s.Manifest, m)
	}
	if err := os.Truncate(path, validEnd); err != nil {
		return nil, nil, err
	}
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_APPEND, 0o644)
	if err != nil {
		return nil, nil, err
	}
	s.PartialTail = false
	return &Writer{f: f, m: m}, s, nil
}

// Append writes one block. Every vector must have length Dim and unit length,
// which is what makes cosine similarity a dot product later.
func (w *Writer) Append(docIDs []int32, vecs [][]float32, truncated []int32) error {
	if len(docIDs) != len(vecs) {
		return fmt.Errorf("%d document numbers for %d vectors", len(docIDs), len(vecs))
	}
	if len(docIDs) == 0 {
		return nil
	}
	for i, v := range vecs {
		if len(v) != w.m.Dim {
			return fmt.Errorf("vector %d has length %d, want %d", i, len(v), w.m.Dim)
		}
		var sum float64
		for _, x := range v {
			sum += float64(x) * float64(x)
		}
		if math.Abs(sum-1) > 1e-3 {
			return fmt.Errorf("vector %d is not unit length (squared length %.4f)", i, sum)
		}
	}

	var b bytes.Buffer
	b.Grow(8 + 4*len(docIDs) + 4*len(truncated) + 4*len(docIDs)*w.m.Dim + 4)
	put := func(x uint32) { binary.Write(&b, binary.LittleEndian, x) }
	put(uint32(len(docIDs)))
	put(uint32(len(truncated)))
	for _, id := range docIDs {
		put(uint32(id))
	}
	for _, id := range truncated {
		put(uint32(id))
	}
	for _, v := range vecs {
		for _, x := range v {
			put(math.Float32bits(x))
		}
	}
	put(crc32.ChecksumIEEE(b.Bytes()))
	_, err := w.f.Write(b.Bytes()) // one write, so a block lands whole or not at all
	return err
}

// Close flushes and closes the file.
func (w *Writer) Close() error {
	if err := w.f.Sync(); err != nil {
		w.f.Close()
		return err
	}
	return w.f.Close()
}

// Load reads a complete store into memory.
func Load(path string) (*Store, error) {
	s, _, err := read(path)
	return s, err
}

// read returns the store and the byte offset just past its last complete block.
func read(path string) (*Store, int64, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, 0, err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return nil, 0, err
	}
	r := bufio.NewReaderSize(f, 4<<20)

	head := make([]byte, len(magic)+4)
	if _, err := io.ReadFull(r, head); err != nil || string(head[:len(magic)]) != magic {
		return nil, 0, fmt.Errorf("%s is not a vector store (bad header)", path)
	}
	mlen := binary.LittleEndian.Uint32(head[len(magic):])
	if mlen > 1<<20 {
		return nil, 0, fmt.Errorf("%s: manifest length %d is not plausible", path, mlen)
	}
	mj := make([]byte, mlen)
	if _, err := io.ReadFull(r, mj); err != nil {
		return nil, 0, fmt.Errorf("%s: truncated manifest", path)
	}
	s := &Store{}
	if err := json.Unmarshal(mj, &s.Manifest); err != nil || s.Dim <= 0 {
		return nil, 0, fmt.Errorf("%s: unreadable manifest", path)
	}
	validEnd := int64(len(head)) + int64(mlen)

	// Reserve room for the vectors up front, from the file size, rather than
	// growing a multi-gigabyte slice by doubling.
	rowBytes := int64(4 + 4*s.Dim)
	if est := (info.Size() - validEnd) / rowBytes; est > 0 {
		s.vecs = make([]float32, 0, est*int64(s.Dim))
		s.DocIDs = make([]int32, 0, est)
	}

	for {
		var counts [8]byte
		n, err := io.ReadFull(r, counts[:])
		if err == io.EOF {
			break // ended exactly on a block boundary
		}
		if err != nil {
			s.PartialTail = n > 0
			break
		}
		rows := binary.LittleEndian.Uint32(counts[0:4])
		cut := binary.LittleEndian.Uint32(counts[4:8])
		if rows == 0 || rows > maxBlockRows || cut > rows {
			s.PartialTail = true
			break
		}
		body := make([]byte, 4*int(rows)+4*int(cut)+4*int(rows)*s.Dim+4)
		if _, err := io.ReadFull(r, body); err != nil {
			s.PartialTail = true
			break
		}
		crc := crc32.NewIEEE()
		crc.Write(counts[:])
		crc.Write(body[:len(body)-4])
		if crc.Sum32() != binary.LittleEndian.Uint32(body[len(body)-4:]) {
			s.PartialTail = true
			break
		}

		p := 0
		u32 := func() uint32 { x := binary.LittleEndian.Uint32(body[p:]); p += 4; return x }
		for i := 0; i < int(rows); i++ {
			s.DocIDs = append(s.DocIDs, int32(u32()))
		}
		for i := 0; i < int(cut); i++ {
			s.Truncated = append(s.Truncated, int32(u32()))
		}
		for i := 0; i < int(rows)*s.Dim; i++ {
			s.vecs = append(s.vecs, math.Float32frombits(u32()))
		}
		validEnd += int64(len(counts) + len(body))
	}
	return s, validEnd, nil
}
