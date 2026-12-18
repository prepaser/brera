package launcher

import (
	"fmt"
	"io"
	"net/http"
	"time"
)

func (s *Server) serveHTTP(w http.ResponseWriter, r *http.Request) {
	finish, ok := s.beginHandler(r.Method)
	if !ok {
		http.Error(w, "server closed", http.StatusServiceUnavailable)
		return
	}
	defer finish()
	rel, ok := s.authorizeRequest(w, r)
	if !ok {
		return
	}
	if r.Method == http.MethodOptions {
		s.serveOptions(w)
		return
	}
	switch asciiFold(rel) {
	case playerPage:
		s.servePlayerRequest(w, r)
	case sessionPage:
		s.serveSessionRequest(w, r)
	default:
		if isRecoveryMetadata(rel) {
			s.serveRecoveryMetadata(w, r, rel)
			return
		}
		if s.isReserved(rel) || isPrivatePath(rel) {
			http.NotFound(w, r)
			return
		}
		s.serveDAV(w, r, rel)
	}
}

func (s *Server) servePlayerRequest(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		w.Header().Set("Allow", "GET, HEAD")
		http.Error(w, messageMethodNotAllowed, http.StatusMethodNotAllowed)
		return
	}
	s.servePlayer(w, r)
}

func (s *Server) serveSessionRequest(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		w.Header().Set("Allow", "GET")
		http.Error(w, messageMethodNotAllowed, http.StatusMethodNotAllowed)
		return
	}
	s.serveSession(w, r)
}

func (s *Server) serveOptions(w http.ResponseWriter) {
	w.Header().Set("Access-Control-Allow-Methods", corsMethods)
	w.Header().Set("Access-Control-Allow-Headers", corsHeaders)
	w.WriteHeader(http.StatusNoContent)
}

func (s *Server) beginHandler(method string) (func(), bool) {
	s.handlerMu.RLock()
	defer s.handlerMu.RUnlock()
	if s.closing {
		return nil, false
	}
	s.handlers.Add(1)
	var mutation func()
	if method == http.MethodPut || method == http.MethodDelete || method == methodMove || method == methodMkcol {
		mutation = s.trackMutation()
	}
	return func() {
		if mutation != nil {
			mutation()
		}
		s.handlers.Done()
	}, true
}

func (s *Server) trackMutation() func() {
	done := make(chan struct{})
	s.mutationMu.Lock()
	if s.mutations == nil {
		s.mutations = make(map[chan struct{}]struct{})
	}
	s.mutations[done] = struct{}{}
	s.mutationMu.Unlock()
	return func() {
		s.mutationMu.Lock()
		delete(s.mutations, done)
		close(done)
		s.mutationMu.Unlock()
	}
}

// MutationBarrier waits for mutations already admitted without blocking later requests.
func (s *Server) MutationBarrier() <-chan struct{} {
	s.handlerMu.Lock()
	defer s.handlerMu.Unlock()
	s.mutationMu.Lock()
	pending := make([]<-chan struct{}, 0, len(s.mutations))
	for done := range s.mutations {
		pending = append(pending, done)
	}
	s.mutationMu.Unlock()
	if len(pending) == 0 {
		return nil
	}
	done := make(chan struct{})
	go func() {
		for _, mutation := range pending {
			<-mutation
		}
		close(done)
	}()
	return done
}

func (s *Server) servePlayer(w http.ResponseWriter, r *http.Request) {
	w.Header().Set(headerContentType, "text/html; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Length", fmt.Sprint(len(s.html)))
	if r.Method == http.MethodGet {
		_, _ = w.Write(s.html)
	}
}

func (s *Server) serveSession(w http.ResponseWriter, r *http.Request) {
	flusher, ok := w.(http.Flusher)
	if !ok {
		http.Error(w, "streaming unsupported", http.StatusInternalServerError)
		return
	}
	if !s.connect() {
		http.Error(w, "server closed", http.StatusServiceUnavailable)
		return
	}
	defer s.disconnect()
	w.Header().Set(headerContentType, "text/event-stream")
	w.Header().Set("Cache-Control", "no-cache, no-transform")
	w.Header().Set("Connection", "keep-alive")
	_, _ = io.WriteString(w, "event: ready\ndata: 1\n\n")
	flusher.Flush()
	<-r.Context().Done()
}

func (s *Server) connect() bool {
	s.session.Lock()
	defer s.session.Unlock()
	if s.sessionClosed {
		return false
	}
	s.generation++
	if s.timer != nil {
		s.timer.Stop()
		s.timer = nil
	}
	if s.startup != nil {
		s.startup.Stop()
		s.startup = nil
	}
	s.started = true
	s.active++
	return true
}

func (s *Server) disconnect() {
	s.session.Lock()
	defer s.session.Unlock()
	if s.active > 0 {
		s.active--
	}
	s.generation++
	if !s.sessionClosed && !s.windowOwned && s.started && s.active == 0 && s.timer == nil {
		generation := s.generation
		s.timer = time.AfterFunc(s.grace, func() { s.finishAfterGrace(generation) })
	}
}

func (s *Server) finishIfNotStarted() {
	if s.expireStartup() {
		_ = s.Close()
	}
}

func (s *Server) expireStartup() bool {
	s.session.Lock()
	defer s.session.Unlock()
	if s.started || s.sessionClosed {
		return false
	}
	s.sessionClosed = true
	return true
}

func (s *Server) finishAfterGrace(generation uint64) {
	s.session.Lock()
	defer s.session.Unlock()
	if !s.sessionClosed && s.generation == generation && s.active == 0 {
		s.sessionClosed = true
		s.finish()
	}
}
