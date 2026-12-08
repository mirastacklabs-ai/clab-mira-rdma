// SPDX-License-Identifier: Apache-2.0

// Package panel serves the local lab panel (`mira lab panel`, plan P5 D71/D72): one embedded static page plus a tiny
// JSON API over the lab engine. It listens on 127.0.0.1 only and guards against DNS rebinding and cross-site writes.
package panel

import (
	"context"
	"embed"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"mime"
	"net"
	"net/http"
	"os/exec"
	"runtime"
	"strconv"
	"sync"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
)

//go:embed static
var staticFS embed.FS

// Backend is what the panel needs from the lab engine; tests use a fake.
type Backend interface {
	StatusDoc() (*lab.StatusDoc, error)
	// Check runs the checks of one task (same code path as `mira lab check --task`) and records the results.
	Check(ctx context.Context, task string) ([]lab.Result, error)
	// HintText reveals the next hint of a check (same counter as `mira lab hint --check`).
	HintText(ctx context.Context, checkID string) (string, error)
	// Course returns the curriculum map with the learner's progress (works without an active lab).
	Course() (*course.Map, error)
	// Resume starts a lab and replays its earlier tasks (same code path as `mira course resume`); it returns the
	// task the learner lands on. It is long-running.
	Resume(ctx context.Context, labID string) (string, error)
}

// EngineBackend adapts a lab.Engine.
type EngineBackend struct{ E *lab.Engine }

// StatusDoc implements Backend.
func (b EngineBackend) StatusDoc() (*lab.StatusDoc, error) { return b.E.StatusDoc() }

// Check implements Backend.
func (b EngineBackend) Check(ctx context.Context, task string) ([]lab.Result, error) {
	_, rs, err := b.E.Check(ctx, task)
	return rs, err
}

// HintText implements Backend.
func (b EngineBackend) HintText(ctx context.Context, id string) (string, error) {
	return b.E.HintText(ctx, id)
}

// Course implements Backend.
func (b EngineBackend) Course() (*course.Map, error) {
	p := course.NewProgress()
	if b.E.Progress != nil {
		var err error
		if p, err = b.E.Progress.Load(); err != nil {
			return nil, err
		}
	}
	m := course.BuildMap(b.E.Labs, p)
	return &m, nil
}

// Resume implements Backend.
func (b EngineBackend) Resume(ctx context.Context, labID string) (string, error) {
	b.E.Telemetry.Enabled = true // like `lab start` without --no-telemetry; only Start reads it
	return b.E.Resume(ctx, labID)
}

type server struct {
	b     Backend
	port  string
	busy  sync.Mutex // one check/hint run at a time
	files map[string]file
}

type file struct {
	data []byte
	ctyp string
}

// NewHandler returns the panel handler for a panel listening on 127.0.0.1:port.
func NewHandler(b Backend, port int) http.Handler {
	s := &server{b: b, port: strconv.Itoa(port), files: map[string]file{}}
	for path, f := range map[string]struct{ name, ctyp string }{
		"/":                                     {"static/index.html", "text/html; charset=utf-8"},
		"/panel.js":                             {"static/panel.js", "text/javascript; charset=utf-8"},
		"/panel.css":                            {"static/panel.css", "text/css; charset=utf-8"},
		"/fonts/fonts.css":                      {"static/fonts/fonts.css", "text/css; charset=utf-8"},
		"/fonts/oswald-latin-wght-normal.woff2": {"static/fonts/oswald-latin-wght-normal.woff2", "font/woff2"},
		"/fonts/oswald-latin-ext-wght-normal.woff2":    {"static/fonts/oswald-latin-ext-wght-normal.woff2", "font/woff2"},
		"/fonts/jetbrains-mono-latin-400-normal.woff2": {"static/fonts/jetbrains-mono-latin-400-normal.woff2", "font/woff2"},
		"/fonts/jetbrains-mono-latin-600-normal.woff2": {"static/fonts/jetbrains-mono-latin-600-normal.woff2", "font/woff2"},
	} {
		data, err := staticFS.ReadFile(f.name)
		if err != nil {
			panic(err) // embedded at build time
		}
		s.files[path] = file{data, f.ctyp}
	}
	mux := http.NewServeMux()
	mux.HandleFunc("/api/status", s.status)
	mux.HandleFunc("/api/check", s.check)
	mux.HandleFunc("/api/hint", s.hint)
	mux.HandleFunc("/api/course", s.course)
	mux.HandleFunc("/api/course/resume", s.resume)
	mux.HandleFunc("/", s.static)
	return s.guard(mux)
}

// guard rejects requests whose Host is not this panel (DNS rebinding) and, for POST, whose Origin is not the panel's
// own origin. A missing Origin on POST is rejected too. No CORS headers are ever sent.
func (s *server) guard(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Host != "127.0.0.1:"+s.port && r.Host != "localhost:"+s.port {
			jsonErr(w, http.StatusForbidden, "bad Host")
			return
		}
		h := w.Header()
		h.Set("Cache-Control", "no-store")
		h.Set("X-Content-Type-Options", "nosniff")
		h.Set("X-Frame-Options", "DENY")
		h.Set("Referrer-Policy", "no-referrer")
		if r.Method == http.MethodPost {
			if r.Header.Get("Origin") != "http://"+r.Host {
				jsonErr(w, http.StatusForbidden, "bad Origin")
				return
			}
			mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
			if err != nil || mt != "application/json" {
				jsonErr(w, http.StatusUnsupportedMediaType, "Content-Type must be application/json")
				return
			}
			r.Body = http.MaxBytesReader(w, r.Body, 1<<10)
		}
		next.ServeHTTP(w, r)
	})
}

func jsonErr(w http.ResponseWriter, code int, msg string) {
	writeJSON(w, code, map[string]string{"error": msg})
}

// internalErr logs err (which may name local paths) to stderr and tells the browser only a generic message and a
// short code.
func internalErr(w http.ResponseWriter, code int, what, short string, err error) {
	log.Printf("panel: %s: %v", what, err)
	writeJSON(w, code, map[string]string{"error": what + " failed (see the mira lab panel terminal)", "code": short})
}

func writeJSON(w http.ResponseWriter, code int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	_ = json.NewEncoder(w).Encode(v)
}

// method enforces the HTTP method of an endpoint.
func method(w http.ResponseWriter, r *http.Request, want string) bool {
	if r.Method == want {
		return true
	}
	w.Header().Set("Allow", want)
	jsonErr(w, http.StatusMethodNotAllowed, "use "+want)
	return false
}

func (s *server) static(w http.ResponseWriter, r *http.Request) {
	f, ok := s.files[r.URL.Path]
	if !ok {
		jsonErr(w, http.StatusNotFound, "not found")
		return
	}
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		w.Header().Set("Allow", "GET, HEAD")
		jsonErr(w, http.StatusMethodNotAllowed, "use GET")
		return
	}
	w.Header().Set("Content-Type", f.ctyp)
	if r.URL.Path == "/" {
		frame := "'none'"
		if d, err := s.b.StatusDoc(); err == nil && d.Telemetry && lab.ValidGrafanaURL(d.GrafanaURL) {
			frame = d.GrafanaURL
		}
		w.Header().Set("Content-Security-Policy", "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; "+
			"connect-src 'self'; frame-src "+frame+"; base-uri 'none'; form-action 'none'; frame-ancestors 'none'")
	}
	if r.Method == http.MethodGet {
		_, _ = w.Write(f.data)
	}
}

func (s *server) status(w http.ResponseWriter, r *http.Request) {
	if !method(w, r, http.MethodGet) {
		return
	}
	d, err := s.b.StatusDoc()
	if err != nil {
		if errors.Is(err, lab.ErrNoActiveLab) {
			jsonErr(w, http.StatusNotFound, "no active lab") // expected: the panel opens on the Course view
			return
		}
		internalErr(w, http.StatusInternalServerError, "reading the lab status", "status_failed", err)
		return
	}
	writeJSON(w, http.StatusOK, d)
}

func (s *server) course(w http.ResponseWriter, r *http.Request) {
	if !method(w, r, http.MethodGet) {
		return
	}
	m, err := s.b.Course()
	if err != nil {
		internalErr(w, http.StatusInternalServerError, "reading the course progress", "course_failed", err)
		return
	}
	writeJSON(w, http.StatusOK, m)
}

// resume starts a lab and replays its earlier tasks. It runs for a while: the response comes when it is done.
func (s *server) resume(w http.ResponseWriter, r *http.Request) {
	if !method(w, r, http.MethodPost) {
		return
	}
	var req struct {
		Lab string `json:"lab"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		jsonErr(w, http.StatusBadRequest, "bad request body")
		return
	}
	m, err := s.b.Course()
	if err != nil {
		internalErr(w, http.StatusInternalServerError, "reading the course progress", "course_failed", err)
		return
	}
	id := req.Lab
	known := false
	for _, l := range m.Labs {
		known = known || l.ID == id
	}
	if !known {
		jsonErr(w, http.StatusBadRequest, "unknown or missing lab")
		return
	}
	if !s.busy.TryLock() {
		jsonErr(w, http.StatusConflict, "a run is already in progress")
		return
	}
	defer s.busy.Unlock()
	_ = http.NewResponseController(w).SetWriteDeadline(time.Now().Add(30 * time.Minute))
	task, err := s.b.Resume(r.Context(), id)
	if err != nil {
		var le *lab.LearnerError
		if errors.As(err, &le) { // these messages are written for the learner
			log.Printf("panel: resuming %s: %v", id, err)
			jsonErr(w, http.StatusConflict, le.Msg)
			return
		}
		internalErr(w, http.StatusInternalServerError, "resuming the lab", "resume_failed", err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]string{"lab": id, "task": task})
}

// param returns the single query value of name if it is one of the allowed ids.
func param(r *http.Request, name string, allowed []string) (string, bool) {
	vs := r.URL.Query()[name]
	if len(vs) != 1 {
		return "", false
	}
	for _, a := range allowed {
		if a == vs[0] {
			return a, true
		}
	}
	return "", false
}

func (s *server) check(w http.ResponseWriter, r *http.Request) {
	if !method(w, r, http.MethodPost) {
		return
	}
	d, err := s.b.StatusDoc()
	if err != nil {
		internalErr(w, http.StatusConflict, "reading the lab status", "no_lab", err)
		return
	}
	var tasks []string
	for _, t := range d.Tasks {
		tasks = append(tasks, t.ID)
	}
	task, ok := param(r, "task", tasks)
	if !ok {
		jsonErr(w, http.StatusBadRequest, "unknown or missing task")
		return
	}
	if !s.busy.TryLock() {
		jsonErr(w, http.StatusConflict, "a run is already in progress")
		return
	}
	defer s.busy.Unlock()
	_ = http.NewResponseController(w).SetWriteDeadline(time.Now().Add(10 * time.Minute))
	rs, err := s.b.Check(r.Context(), task)
	if err != nil {
		internalErr(w, http.StatusInternalServerError, "running the checks", "check_failed", err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"task": task, "results": rs, "all_pass": lab.AllPass(rs)})
}

func (s *server) hint(w http.ResponseWriter, r *http.Request) {
	if !method(w, r, http.MethodPost) {
		return
	}
	d, err := s.b.StatusDoc()
	if err != nil {
		internalErr(w, http.StatusConflict, "reading the lab status", "no_lab", err)
		return
	}
	var checks []string
	for _, t := range d.Tasks {
		for _, c := range t.Checks {
			checks = append(checks, c.ID)
		}
	}
	id, ok := param(r, "check", checks)
	if !ok {
		jsonErr(w, http.StatusBadRequest, "unknown or missing check")
		return
	}
	if !s.busy.TryLock() {
		jsonErr(w, http.StatusConflict, "a run is already in progress")
		return
	}
	defer s.busy.Unlock()
	_ = http.NewResponseController(w).SetWriteDeadline(time.Now().Add(5 * time.Minute))
	text, err := s.b.HintText(r.Context(), id)
	if err != nil {
		internalErr(w, http.StatusInternalServerError, "revealing the hint", "hint_failed", err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]string{"check": id, "text": text})
}

// Serve listens on 127.0.0.1:port and serves until ctx is done. onReady gets the panel URL once it listens.
func Serve(ctx context.Context, b Backend, port int, onReady func(url string)) error {
	ln, err := net.Listen("tcp4", net.JoinHostPort("127.0.0.1", strconv.Itoa(port)))
	if err != nil {
		return err
	}
	actual := ln.Addr().(*net.TCPAddr).Port
	// Requests run on baseCtx, cancelled at shutdown, so exec.CommandContext kills any docker exec in flight.
	baseCtx, cancelBase := context.WithCancel(context.Background())
	defer cancelBase()
	srv := &http.Server{
		BaseContext:       func(net.Listener) context.Context { return baseCtx },
		Handler:           NewHandler(b, actual),
		ReadHeaderTimeout: 5 * time.Second,
		ReadTimeout:       15 * time.Second,
		WriteTimeout:      30 * time.Second, // check/hint extend their own deadline
		IdleTimeout:       60 * time.Second,
		MaxHeaderBytes:    16 << 10,
	}
	stop, stopped := make(chan struct{}), make(chan struct{})
	go func() {
		defer close(stopped)
		select {
		case <-ctx.Done():
		case <-stop:
			return
		}
		cancelBase()
		sc, c := context.WithTimeout(context.Background(), 5*time.Second)
		defer c()
		if srv.Shutdown(sc) != nil {
			_ = srv.Close()
		}
	}()
	if onReady != nil {
		onReady(fmt.Sprintf("http://127.0.0.1:%d/", actual))
	}
	err = srv.Serve(ln)
	close(stop)
	<-stopped // Serve returns as soon as Shutdown starts: wait until in-flight requests are done
	if err != nil && !errors.Is(err, http.ErrServerClosed) {
		return err
	}
	return nil
}

// OpenBrowser opens url with the platform opener; failures are ignored.
func OpenBrowser(url string) {
	var cmd *exec.Cmd
	switch runtime.GOOS {
	case "darwin":
		cmd = exec.Command("open", url)
	case "linux":
		cmd = exec.Command("xdg-open", url)
	default:
		return
	}
	if cmd.Start() == nil {
		go func() { _ = cmd.Wait() }()
	}
}
