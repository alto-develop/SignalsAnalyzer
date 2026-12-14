//! Sessions (E-5) and the document side of Undo / Redo / Reopen (X-3) for [`SaApp`].
//!
//! * Save Session… writes a [`Session`]: the sources (path, how opened, fingerprint), every
//!   document of the history (live and closed) with its recipe, parameters, markers and the
//!   view state of its window, the module windows with their settings and placements, Br/Sc.
//! * Open Session… checks the sources (the missing-source dialog offers Locate…, Skip, Open
//!   anyway), closes everything, loads the documents into the history as closed nodes under
//!   new ids and reopens the open ones: one cancellable replay job recomputes them from the
//!   sources, then the windows are restored.
//! * Undo of a close / Redo of an operation / History ▸ Reopen use the same reopen path.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, Id, RichText};
use sa_core::{DocId, Signal};
use sa_session::{
    NodeRecord, Placement, Recipe, Session, SharedValues, SourceChoice, SourceStatus, WindowRecord,
};
use serde_json::{Value, json};

use super::{OpenAs, SaApp, doc_window_id, short_title, wave_window_id};
use crate::history::{ClosedDoc, DocState, StepDir, UndoEntry};
use crate::loader::{self, Loaded, ReopenInput, ReopenPurpose};

/// What the user decided for a source that needs attention.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Decision {
    /// Not decided yet.
    Pending,
    /// Read it from this path (Locate…).
    Located(PathBuf),
    /// Do not restore the documents made from it.
    Skip,
    /// Use the file at the saved path although its fingerprint differs.
    OpenAnyway,
}

/// One source row of the missing-source dialog.
#[derive(Debug, Clone)]
pub(crate) struct PromptRow {
    pub status: SourceStatus,
    pub decision: Decision,
    /// A located file is being checked.
    pub checking: bool,
}

/// The missing-source dialog of Open Session….
#[derive(Debug)]
pub(crate) struct SourcePrompt {
    pub path: PathBuf,
    pub session: Session,
    pub rows: Vec<PromptRow>,
}

impl SourcePrompt {
    /// All sources that need attention are decided.
    pub fn ready(&self) -> bool {
        self.rows.iter().all(|r| {
            !r.checking && (!r.status.needs_attention() || r.decision != Decision::Pending)
        })
    }

    /// The session with located paths, and what to read per source.
    pub fn resolve(mut self) -> (Session, Vec<SourceChoice>) {
        let mut choices = Vec::new();
        for (src, row) in self.session.sources.iter_mut().zip(&self.rows) {
            choices.push(match &row.decision {
                Decision::Skip => SourceChoice::Skip,
                Decision::Located(p) => {
                    src.path = p.clone();
                    SourceChoice::Use(p.clone())
                }
                Decision::OpenAnyway | Decision::Pending => SourceChoice::Use(src.path.clone()),
            });
        }
        (self.session, choices)
    }
}

/// Kind names of the module windows in a session.
const SPECTRUM: &str = "spectrum";
const PHASEPLANE: &str = "phaseplane";
const HARMONICS: &str = "harmonics";
const AOF: &str = "aof";
const FSK: &str = "fsk";
const BITS: &str = "bits";
const OFDM: &str = "ofdm";

fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn from_value<T: serde::de::DeserializeOwned>(v: &Value) -> Option<T> {
    serde_json::from_value(v.clone()).ok()
}

fn body_name(b: OpenAs) -> &'static str {
    match b {
        OpenAs::Sonogram => "sonogram",
        OpenAs::Wave => "wave",
        OpenAs::Lag => "lag",
    }
}

fn body_of(v: &Value) -> OpenAs {
    match v.get("body").and_then(Value::as_str) {
        Some("wave") => OpenAs::Wave,
        Some("lag") => OpenAs::Lag,
        _ => OpenAs::Sonogram,
    }
}

impl SaApp {
    // ---------------------------------------------------------------- records

    /// The tracked state of a live document window (markers, sonogram settings; the measured parameters are not edits).
    pub(crate) fn doc_state(&self, id: DocId) -> Option<DocState> {
        let node = self.graph.get(id)?;
        let view = self.views.get(&id)?;
        Some(DocState {
            selection: node.selection,
            sono: (view.body == OpenAs::Sonogram).then(|| view.sono.settings()),
        })
    }

    /// View state of a document window (sonogram, WF / VMW, placements).
    fn doc_view_state(&self, id: DocId) -> Value {
        let Some(v) = self.views.get(&id) else {
            return Value::Null;
        };
        let area = self.doc_area;
        json!({
            "body": body_name(v.body),
            "sono": to_value(&v.sono.session_state()),
            "wave": v.wave.as_ref().map(|w| to_value(&w.session_state())),
            "wave_open": v.wave_open,
            "placement": self.mdi.placement(doc_window_id(id), area).map(|p| to_value(&p)),
            "wave_placement": self.mdi.placement(wave_window_id(id), area).map(|p| to_value(&p)),
            "wf_made": self.wf_made.contains(&id),
            // Palette entry of its file (G-10): the same colours after Open Session.
            "color": self.colors.get(self.root_doc(id).0),
        })
    }

    /// Record of a live document.
    pub(crate) fn node_record(&self, id: DocId) -> Option<NodeRecord> {
        let n = self.graph.get(id)?;
        Some(NodeRecord {
            id: id.0,
            parent: n.parent.map(|p| p.0),
            title: n.title.clone(),
            op: n.op.clone(),
            recipe: self
                .history
                .recipes
                .get(&id)
                .cloned()
                .unwrap_or_else(|| Recipe::Unavailable {
                    reason: "no record of how this document was made".into(),
                }),
            params: n.params,
            selection: n.selection,
            open: true,
            view: self.doc_view_state(id),
        })
    }

    /// The module windows (of document `doc`, or all), with settings and placements.
    pub(crate) fn window_records(&self, doc: Option<DocId>) -> Vec<WindowRecord> {
        let area = self.doc_area;
        let on = |d: DocId| doc.is_none_or(|x| x == d);
        let place = |kind: &str, w: u64| self.mdi.placement(Id::unique((kind, w)), area);
        let mut out = Vec::new();
        let mut rec = |kind: &str, d: DocId, w: u64, state: Value| {
            out.push(WindowRecord {
                kind: kind.to_string(),
                doc: d.0,
                placement: place(kind, w),
                state,
            })
        };
        for w in self.spectra.iter().filter(|w| on(w.doc)) {
            rec(SPECTRUM, w.doc, w.id, to_value(&w.session_state()));
        }
        for w in self.phaseplanes.iter().filter(|w| on(w.doc)) {
            rec(PHASEPLANE, w.doc, w.id, to_value(&w.session_state()));
        }
        for w in self.harmonics.iter().filter(|w| on(w.doc)) {
            rec(HARMONICS, w.doc, w.id, to_value(&w.session_state()));
        }
        for w in self.aofs.iter().filter(|w| on(w.doc)) {
            rec(AOF, w.doc, w.id, to_value(&w.session_state()));
        }
        // FSK windows before the bit viewers: a viewer reopens on the FSK window before it.
        for w in self.fsks.iter().filter(|w| on(w.doc)) {
            rec(FSK, w.doc, w.id, to_value(&w.session_state()));
        }
        for w in self.bitwins.iter() {
            if let Some(d) = w.doc.filter(|d| on(*d)) {
                rec(BITS, d, w.id, to_value(&w.session_state()));
            }
        }
        for w in self.ofdms.iter().filter(|w| on(w.doc)) {
            rec(OFDM, w.doc, w.id, to_value(&w.session_state()));
        }
        out
    }

    /// The whole state as a session (no fingerprints yet: the save job adds them).
    pub(crate) fn session_snapshot(&self) -> Session {
        let mut s = Session::new();
        s.sources = self.history.sources.clone();
        let mut nodes: Vec<NodeRecord> = self
            .graph
            .ids()
            .into_iter()
            .filter_map(|id| self.node_record(id))
            .collect();
        for (id, c) in &self.history.closed {
            if !self.graph.contains(*id) {
                // `open` stays true for a window a session could not restore.
                let mut r = c.record.clone();
                r.id = id.0;
                nodes.push(r);
            }
        }
        nodes.sort_by_key(|n| n.id);
        // Operations whose parent is gone from the history entirely cannot be replayed.
        let ids: std::collections::HashSet<u64> = nodes.iter().map(|n| n.id).collect();
        for n in &mut nodes {
            if matches!(n.recipe, Recipe::Op { .. }) && n.parent.is_none_or(|p| !ids.contains(&p)) {
                n.recipe = Recipe::Unavailable {
                    reason: "its parent document is no longer in the history".into(),
                };
            }
        }
        s.nodes = nodes;
        s.windows = self.window_records(None);
        // Windows of closed documents too: History ▸ Reopen brings them back with them.
        for (id, c) in &self.history.closed {
            if !self.graph.contains(*id) {
                s.windows.extend(c.windows.iter().cloned());
            }
        }
        s.shared = SharedValues {
            br: self.shared.br,
            br_set: self.shared.br_set,
            sc: self.shared.sc,
        };
        s.active = self.active.map(|a| a.0);
        s.ui = json!({
            // Read by older builds only (Options ▸ Info by default lives in settings.json).
            "info_default": self.info_default,
            "open_maximized": self.mdi.open_maximized,
            "show_history": self.show_history,
        });
        s
    }

    // ---------------------------------------------------------------- save / open

    /// File ▸ Save Session…: ask for a path, then save in the background.
    pub(crate) fn save_session_dialog(&mut self) -> bool {
        let mut d = rfd::FileDialog::new()
            .set_title("Save Session")
            .add_filter("Signals Analyzer session", &[sa_session::EXTENSION]);
        d = match &self.session_path {
            Some(p) => d.set_file_name(
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
            None => d.set_file_name(format!("session.{}", sa_session::EXTENSION)),
        };
        if let Some(mut path) = d.save_file() {
            if path.extension().is_none() {
                path.set_extension(sa_session::EXTENSION);
            }
            self.save_session(path);
            return true;
        }
        false
    }

    /// Save the current state to `path` (fingerprints and writing in a job).
    pub(crate) fn save_session(&mut self, path: PathBuf) {
        let s = self.session_snapshot();
        let label = format!("Saving session {}", SaApp::file_name(&path));
        let h = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::run_session_save(path, s, ctx)
        });
        self.push_job(label, h);
    }

    /// File ▸ Open Session…: ask for a file, then read and check it in the background.
    pub(crate) fn open_session_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Open Session")
            .add_filter("Signals Analyzer session", &[sa_session::EXTENSION])
            .pick_file()
        {
            if self.graph.is_empty() && self.history.closed.is_empty() {
                self.open_session(path);
            } else {
                // Opening replaces everything: ask first (Save Session first… / Open / Cancel).
                self.confirm_open = Some(path);
            }
        }
    }

    /// "Close the current windows and open the session?" before Open Session… replaces them.
    pub(crate) fn confirm_open_modal(&mut self, ctx: &egui::Context) {
        let Some(path) = self.confirm_open.clone() else {
            return;
        };
        let (mut save, mut open, mut cancel) = (false, false, false);
        egui::Modal::new(Id::unique("confirm_open_session")).show(ctx, |ui| {
            ui.set_max_width(520.0);
            ui.heading("Open Session");
            ui.label(format!(
                "Close the current windows and open the session {}? The windows, markers and \
                 the history (Undo) of the current work are discarded.",
                SaApp::file_name(&path)
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                save = ui
                    .button("Save Session first...")
                    .on_hover_text("Save the current work, then open the session")
                    .clicked();
                open = ui.button("Open").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel {
            self.confirm_open = None;
        } else if open || (save && self.save_session_dialog()) {
            // The save job holds its own snapshot: opening may proceed at once.
            self.confirm_open = None;
            self.open_session(path);
        }
    }

    /// Read and check a session file in the background (then restore, or ask about sources).
    pub(crate) fn open_session(&mut self, path: PathBuf) {
        let label = format!("Reading session {}", SaApp::file_name(&path));
        let h = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::run_session_check(path, ctx)
        });
        self.push_job(label, h);
    }

    /// The session was read: restore at once, or show the missing-source dialog.
    pub(crate) fn session_checked(
        &mut self,
        path: PathBuf,
        session: Session,
        status: Vec<SourceStatus>,
    ) {
        if status.iter().any(SourceStatus::needs_attention) {
            self.session_prompt = Some(SourcePrompt {
                path,
                session,
                rows: status
                    .into_iter()
                    .map(|status| PromptRow {
                        status,
                        decision: Decision::Pending,
                        checking: false,
                    })
                    .collect(),
            });
            return;
        }
        let choices = session
            .sources
            .iter()
            .map(|s| SourceChoice::Use(s.path.clone()))
            .collect();
        self.session_path = Some(path);
        self.restore_session(session, choices);
    }

    /// Replace the current state by `s`: everything is closed, the session's documents enter
    /// the history as closed nodes under new ids, the open ones are recomputed in a job and
    /// their windows restored when it finishes.
    pub(crate) fn restore_session(&mut self, s: Session, choices: Vec<SourceChoice>) {
        self.close_all();
        // New ids, parents first (so a parent's id is known when its child is mapped).
        let mut map: HashMap<u64, DocId> = HashMap::new();
        for n in &s.nodes {
            map.insert(n.id, self.graph.reserve_id());
        }
        self.history.sources = s.sources.clone();
        self.history.skipped = choices
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == SourceChoice::Skip)
            .map(|(i, _)| i)
            .collect();
        let mut wins: HashMap<u64, Vec<WindowRecord>> = HashMap::new();
        for w in &s.windows {
            if let Some(d) = map.get(&w.doc) {
                let mut w = w.clone();
                w.doc = d.0;
                wins.entry(d.0).or_default().push(w);
            }
        }
        let mut open = Vec::new();
        for n in &s.nodes {
            let id = map[&n.id];
            let mut r = n.clone();
            r.id = id.0;
            r.parent = n.parent.and_then(|p| map.get(&p)).map(|p| p.0);
            if r.open {
                open.push(id);
            }
            self.history.recipes.insert(id, r.recipe.clone());
            self.history.add_closed(
                id,
                ClosedDoc {
                    windows: wins.remove(&id.0).unwrap_or_default(),
                    details: vec![("Restored from".into(), "session".into())],
                    record: r,
                    kept: None,
                    seq: 0,
                },
            );
        }
        self.shared.br = s.shared.br;
        self.shared.br_set = s.shared.br_set;
        self.shared.sc = s.shared.sc;
        // `ui.info_default` (still written for older builds) is not read: Options ▸ Info by
        // default is an app preference (settings.json); the windows restore their own Info.
        if let Some(v) = s.ui.get("open_maximized").and_then(Value::as_bool) {
            self.mdi.open_maximized = v;
        }
        if let Some(v) = s.ui.get("show_history").and_then(Value::as_bool) {
            self.show_history = v;
        }
        let active = s.active.and_then(|a| map.get(&a)).copied();
        self.status_msg = Some(format!(
            "Session: {} document(s), {} to recompute",
            s.nodes.len(),
            open.len()
        ));
        self.start_reopen_with(open, choices, ReopenPurpose::Session { active });
    }

    // ---------------------------------------------------------------- reopen

    /// What to read for each source now (skipped ones stay skipped).
    fn source_choices(&self) -> Vec<SourceChoice> {
        self.history
            .sources
            .iter()
            .enumerate()
            .map(|(i, s)| {
                if self.history.skipped.contains(&i) {
                    SourceChoice::Skip
                } else {
                    SourceChoice::Use(s.path.clone())
                }
            })
            .collect()
    }

    /// Reopen closed documents (Undo of a close, Redo, History ▸ Reopen) in a job; `false`
    /// if there is nothing to reopen (no job started).
    pub(crate) fn start_reopen(&mut self, ids: Vec<DocId>, purpose: ReopenPurpose) -> bool {
        let choices = self.source_choices();
        self.start_reopen_with(ids, choices, purpose)
    }

    fn start_reopen_with(
        &mut self,
        ids: Vec<DocId>,
        choices: Vec<SourceChoice>,
        purpose: ReopenPurpose,
    ) -> bool {
        let ids: Vec<DocId> = ids
            .into_iter()
            .filter(|id| !self.graph.contains(*id) && self.history.closed.contains_key(id))
            .collect();
        if ids.is_empty() {
            return false;
        }
        let mut nodes: Vec<NodeRecord> = self
            .history
            .closed
            .iter()
            .map(|(id, c)| {
                let mut r = c.record.clone();
                r.id = id.0;
                r
            })
            .collect();
        let mut available: HashMap<u64, Signal> = HashMap::new();
        for n in self.graph.iter() {
            available.insert(n.id.0, n.signal.clone());
            nodes.push(NodeRecord {
                id: n.id.0,
                parent: n.parent.map(|p| p.0),
                title: n.title.clone(),
                op: n.op.clone(),
                recipe: Recipe::Unavailable {
                    reason: "live".into(),
                },
                params: n.params,
                selection: n.selection,
                open: true,
                view: Value::Null,
            });
        }
        for (id, c) in &self.history.closed {
            if let Some(s) = &c.kept {
                available.insert(id.0, s.clone());
            }
        }
        let names: Vec<String> = ids
            .iter()
            .filter_map(|id| self.history.closed.get(id))
            .map(|c| short_title(&c.record.title).to_string())
            .collect();
        let label = match purpose {
            ReopenPurpose::Session { .. } => {
                format!("{} session ({} windows)", loader::REOPENING, ids.len())
            }
            _ => format!("{} {}", loader::REOPENING, names.join(", ")),
        };
        let input = ReopenInput {
            nodes,
            sources: self.history.sources.clone(),
            choices,
            available,
            wanted: ids,
            purpose,
        };
        let h = sa_jobs::spawn(label.clone(), move |ctx| loader::run_reopen(input, ctx));
        self.push_job(label, h);
        true
    }

    /// Recomputed documents arrived: open their windows with the saved state.
    pub(crate) fn finish_reopen(
        &mut self,
        docs: Vec<(DocId, Signal, crate::overview::Overview)>,
        mut annotations: HashMap<DocId, Arc<sa_core::AnnotationSet>>,
        failed: Vec<(DocId, String)>,
        wanted: Vec<DocId>,
        purpose: ReopenPurpose,
    ) {
        let mut back = Vec::new();
        for (id, signal, overview) in docs {
            if self.graph.contains(id) {
                continue;
            }
            let Some(c) = self.history.closed.remove(&id) else {
                continue;
            };
            let r = c.record;
            // A segment of a file (U-7): where it is, also after a session restore.
            let mut details = c.details;
            if let Some(sa_session::Recipe::Open { source, .. }) = self.history.recipes.get(&id)
                && let Some(seg) = self.history.sources.get(*source).and_then(|s| s.segment)
                && !details.iter().any(|(k, _)| k == "Segment")
            {
                details.extend(loader::segment_details(seg, signal.info.sample_rate, None));
            }
            let l = Loaded {
                signal,
                overview,
                op: r.op.clone(),
                title: r.title.clone(),
                details,
                parent: r.parent.map(DocId),
                params: r.params,
                open_as: body_of(&r.view),
                recipe: None,
                source: None,
                reuse_id: Some(id),
                annotations: annotations.remove(&id),
            };
            self.add_document(l);
            if !self.graph.contains(id) {
                continue;
            }
            self.apply_doc_record(id, &r);
            for w in &c.windows {
                self.restore_window(id, w);
            }
            // Opening modules may push the session's Br / Sc into the document: the saved
            // parameters win.
            if let Some(n) = self.graph.get_mut(id) {
                n.params = r.params;
                n.selection = r.selection;
            }
            if let Some(s) = self.doc_state(id) {
                self.history.set_committed(id, s);
            }
            back.push(id);
        }
        // Only the documents asked for are reported; an ancestor that stopped them is named
        // in their reason ("parent … not available (…)"). Records keep their `open` flag, so
        // a window that could not be restored is still open in the next Save Session.
        // A stopped job is not an error; ids no longer in the history (a newer session or
        // CloseAllWindows meanwhile) are not reported.
        let not_back: Vec<&(DocId, String)> = failed
            .iter()
            .filter(|(id, m)| {
                wanted.contains(id) && m != "cancelled" && self.history.closed.contains_key(id)
            })
            .collect();
        for (id, m) in &not_back {
            let title = self
                .history
                .closed
                .get(id)
                .map_or(String::new(), |c| c.record.title.clone());
            self.errors
                .push(format!("Could not reopen {title} {id}: {m}"));
        }
        if let ReopenPurpose::Step(token) = purpose {
            self.history.finish(token, &back);
        }
        if let ReopenPurpose::Session { active } = purpose {
            if let Some(a) = active.filter(|a| self.graph.contains(*a)) {
                self.active = Some(a);
                self.focus = Some(a);
            }
            self.status_msg = Some(format!(
                "Session restored: {} window(s){}",
                self.graph.len(),
                if not_back.is_empty() {
                    String::new()
                } else {
                    format!(", {} not restored", not_back.len())
                }
            ));
        }
    }

    /// Apply a record's markers, parameters and window view state to a live document.
    fn apply_doc_record(&mut self, id: DocId, r: &NodeRecord) {
        if let Some(n) = self.graph.get_mut(id) {
            n.selection = r.selection;
            n.params = r.params;
        }
        let area = self.doc_area;
        let v = &r.view;
        if v.get("wf_made").and_then(Value::as_bool) == Some(true) {
            self.wf_made.insert(id);
        }
        if let Some(c) = v.get("color").and_then(Value::as_u64) {
            let root = self.root_doc(id).0;
            if self.colors.get(root).is_none() {
                self.colors.set(root, (c % 256) as u8);
                self.tint_sig = None;
            }
        }
        if let Some(p) = v.get("placement").and_then(from_value::<Placement>) {
            self.mdi.restore_placement(doc_window_id(id), &p, area);
        }
        let (Some(node), Some(view)) = (self.graph.get(id), self.views.get_mut(&id)) else {
            return;
        };
        if let Some(st) = v
            .get("sono")
            .and_then(from_value::<crate::sonogram_view::SonoState>)
        {
            view.sono.restore_session(&st);
        }
        if let Some(st) = v
            .get("wave")
            .and_then(from_value::<crate::wave_view::WaveState>)
        {
            let w = view.wave.get_or_insert_with(|| {
                crate::wave_view::WaveView::new(
                    id.0,
                    &node.signal,
                    crate::wave_view::WaveMode::Signal,
                )
            });
            w.restore_session(&st, &node.signal, &node.selection);
            if view.body == OpenAs::Sonogram {
                view.wave_open = v.get("wave_open").and_then(Value::as_bool) == Some(true);
            }
        }
        if let Some(p) = v.get("wave_placement").and_then(from_value::<Placement>) {
            self.mdi.restore_placement(wave_window_id(id), &p, area);
        }
    }

    /// Open a module window of a session / closed document on live document `doc`.
    fn restore_window(&mut self, doc: DocId, w: &WindowRecord) {
        let area = self.doc_area;
        let before = self.next_win;
        let st = &w.state;
        let new_id = match w.kind.as_str() {
            SPECTRUM => {
                self.open_spectrum(doc);
                let s = from_value(st);
                self.spectra.last_mut().filter(|x| x.doc == doc).map(|x| {
                    if let Some(s) = s {
                        x.restore_session(&s);
                    }
                    x.id
                })
            }
            PHASEPLANE => {
                self.open_phaseplane(doc);
                let s = from_value(st);
                self.phaseplanes
                    .last_mut()
                    .filter(|x| x.doc == doc)
                    .map(|x| {
                        if let Some(s) = s {
                            x.restore_session(&s);
                        }
                        x.id
                    })
            }
            HARMONICS => {
                let s: Option<crate::harmonics_view::HarmState> = from_value(st);
                self.open_harmonics(doc, s.as_ref().map(|s| s.sel));
                self.harmonics.last_mut().filter(|x| x.doc == doc).map(|x| {
                    // U-19: a restored window does not take over the document's settings.
                    x.inherit = None;
                    if let Some(s) = s {
                        x.restore_session(&s);
                    }
                    x.id
                })
            }
            AOF => {
                self.handle_action(doc, crate::sonogram_view::ViewAction::Aof);
                let s = from_value(st);
                self.aofs.last_mut().filter(|x| x.doc == doc).map(|x| {
                    if let Some(s) = s {
                        x.restore_session(&s);
                    }
                    x.id
                })
            }
            FSK => {
                self.handle_action(
                    doc,
                    crate::sonogram_view::ViewAction::FskDemod {
                        levels: 2,
                        markers: None,
                    },
                );
                let s = from_value(st);
                self.fsks.last_mut().filter(|x| x.doc == doc).map(|x| {
                    if let Some(s) = s {
                        x.restore_session(&s);
                    }
                    x.id
                })
            }
            BITS => {
                // On the newest FSK window of the document, once it has bits.
                if let (Some(f), Some(s)) = (
                    self.fsks.iter().rev().find(|f| f.doc == doc).map(|f| f.id),
                    from_value(st),
                ) {
                    self.pending_bits.push((f, s, w.placement));
                }
                None
            }
            OFDM => {
                self.open_ofdm(doc, None);
                let s = from_value(st);
                self.ofdms.last_mut().filter(|x| x.doc == doc).map(|x| {
                    if let Some(s) = s {
                        x.restore_session(&s);
                    }
                    x.id
                })
            }
            _ => None,
        };
        if let (Some(id), Some(p)) = (new_id.filter(|i| *i > before), &w.placement) {
            self.mdi
                .restore_placement(Id::unique((w.kind.as_str(), id)), p, area);
        }
    }

    /// Bit viewers of a restored session / closed document: open them once their FSK
    /// window has bits.
    pub(crate) fn poll_pending_bits(&mut self) {
        if self.pending_bits.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending_bits);
        for (fsk, st, placement) in pending {
            let Some(f) = self.fsks.iter_mut().find(|f| f.id == fsk) else {
                continue; // the FSK window was closed: drop it
            };
            if !f.is_settled() {
                self.pending_bits.push((fsk, st, placement));
                continue;
            }
            let Some(bits) = f.bits_for_viewer() else {
                continue;
            };
            let (title, doc) = (f.title(), f.doc);
            let id = self.win_id();
            let mut b = crate::bits_view::BitWin::new(id, &title, bits);
            b.doc = Some(doc);
            b.restore_session(&st);
            self.bitwins.push(b);
            if let Some(p) = placement {
                let area = self.doc_area;
                self.mdi.restore_placement(Id::unique((BITS, id)), &p, area);
            }
        }
    }

    // ---------------------------------------------------------------- closing / undo

    /// Close documents (the window's Close button, History ▸ Close branch, Undo of an
    /// operation): each is kept in the history as a closed node; `undo`: record one step.
    pub(crate) fn close_docs(&mut self, ids: &[DocId], undo: Option<String>) {
        let ids: Vec<DocId> = ids
            .iter()
            .copied()
            .filter(|id| self.graph.contains(*id))
            .collect();
        if ids.is_empty() {
            return;
        }
        for &id in &ids {
            if let Some(mut record) = self.node_record(id) {
                record.open = false;
                let windows = self.window_records(Some(id));
                let details = self
                    .views
                    .get(&id)
                    .map(|v| v.details.clone())
                    .unwrap_or_default();
                let kept = self.graph.get(id).map(|n| n.signal.clone());
                self.history.add_closed(
                    id,
                    ClosedDoc {
                        record,
                        windows,
                        details,
                        kept,
                        seq: 0,
                    },
                );
            }
            self.history.forget_committed(id);
            self.remove_doc(id);
        }
        if let Some(label) = undo {
            self.history.push(UndoEntry::Closed { docs: ids, label });
        }
    }

    /// `id` and its live descendants (children first is not needed: each is kept).
    pub(crate) fn branch(&self, id: DocId) -> Vec<DocId> {
        let mut out = vec![id];
        let mut i = 0;
        while i < out.len() {
            let cur = out[i];
            for c in self.graph.children(cur) {
                if self.graph.contains(c) && !out.contains(&c) {
                    out.push(c);
                }
            }
            i += 1;
        }
        out
    }

    /// Undo the last step (X-3). Returns `false` if nothing was undone: the stack is empty, a
    /// reopen is still running (its step is not on a stack yet), or the step no longer
    /// applies (it is dropped, with a message in the status bar — never skipped silently).
    /// Reopening runs as a job; the step reaches the Redo stack when the documents are back.
    pub(crate) fn undo(&mut self) -> bool {
        if self.history.busy() {
            self.status_msg = Some("Undo: wait until the windows being reopened are back".into());
            return false;
        }
        let Some(e) = self.history.pop_undo() else {
            return false;
        };
        let label = e.label().to_string();
        let done = match &e {
            UndoEntry::Created { docs, label } => {
                let live: Vec<DocId> = docs
                    .iter()
                    .copied()
                    .filter(|d| self.graph.contains(*d))
                    .collect();
                !live.is_empty() && {
                    self.close_docs(&live, None);
                    self.history.push_redo(UndoEntry::Created {
                        docs: live,
                        label: label.clone(),
                    });
                    true
                }
            }
            UndoEntry::Closed { docs, label } => {
                let back: Vec<DocId> = docs
                    .iter()
                    .copied()
                    .filter(|d| self.history.closed.contains_key(d))
                    .collect();
                !back.is_empty() && {
                    let entry = UndoEntry::Closed {
                        docs: back.clone(),
                        label: label.clone(),
                    };
                    self.reopen_step(back, entry, StepDir::Undo)
                }
            }
            UndoEntry::Edit { doc, before, .. } => {
                let ok = self.apply_state(*doc, before);
                if ok {
                    self.history.push_redo(e.clone());
                }
                ok
            }
        };
        self.status_msg = Some(if done {
            format!("Undo {label}")
        } else {
            format!("Undo: \"{label}\" no longer applies (its windows are gone); step dropped")
        });
        done
    }

    /// Redo the last undone step (X-3); see [`SaApp::undo`].
    pub(crate) fn redo(&mut self) -> bool {
        if self.history.busy() {
            self.status_msg = Some("Redo: wait until the windows being reopened are back".into());
            return false;
        }
        let Some(e) = self.history.pop_redo() else {
            return false;
        };
        let label = e.label().to_string();
        let done = match &e {
            UndoEntry::Created { docs, label } => {
                let back: Vec<DocId> = docs
                    .iter()
                    .copied()
                    .filter(|d| self.history.closed.contains_key(d))
                    .collect();
                !back.is_empty() && {
                    let entry = UndoEntry::Created {
                        docs: back.clone(),
                        label: label.clone(),
                    };
                    self.reopen_step(back, entry, StepDir::Redo)
                }
            }
            UndoEntry::Closed { docs, label } => {
                let live: Vec<DocId> = docs
                    .iter()
                    .copied()
                    .filter(|d| self.graph.contains(*d))
                    .collect();
                !live.is_empty() && {
                    self.close_docs(&live, None);
                    self.history.push_undone(UndoEntry::Closed {
                        docs: live,
                        label: label.clone(),
                    });
                    true
                }
            }
            UndoEntry::Edit { doc, after, .. } => {
                let ok = self.apply_state(*doc, after);
                if ok {
                    self.history.push_undone(e.clone());
                }
                ok
            }
        };
        self.status_msg = Some(if done {
            format!("Redo {label}")
        } else {
            format!("Redo: \"{label}\" no longer applies (its windows are gone); step dropped")
        });
        done
    }

    /// Reopen `ids` for the undo step `entry` (parked until the job reports). `false` if no
    /// job could start (the step is then settled as "nothing came back").
    pub(crate) fn reopen_step(&mut self, ids: Vec<DocId>, entry: UndoEntry, dir: StepDir) -> bool {
        let token = self.history.begin(entry, dir);
        if self.start_reopen(ids, ReopenPurpose::Step(token)) {
            true
        } else {
            self.history.finish(token, &[]);
            false
        }
    }

    /// A reopen job ended without reporting (panicked): settle its pending steps.
    pub(crate) fn sweep_pending_steps(&mut self) {
        if self.history.busy()
            && !self
                .jobs
                .iter()
                .any(|j| j.label.starts_with(loader::REOPENING))
        {
            self.history.abort_pending();
        }
    }

    /// Text of the step Undo would undo / Redo would redo.
    pub(crate) fn undo_redo_labels(&self) -> (Option<String>, Option<String>) {
        (
            self.history.undo_label().map(str::to_string),
            self.history.redo_label().map(str::to_string),
        )
    }

    /// Write a tracked state into a document (live; or the record of a closed one).
    fn apply_state(&mut self, doc: DocId, s: &DocState) -> bool {
        if let (Some(n), Some(v)) = (self.graph.get_mut(doc), self.views.get_mut(&doc)) {
            n.selection = s.selection;
            if let Some(st) = &s.sono {
                v.sono.set_settings(st);
            }
            self.history.set_committed(doc, s.clone());
            self.focus = Some(doc);
            return true;
        }
        if let Some(c) = self.history.closed.get_mut(&doc) {
            c.record.selection = s.selection;
            return true;
        }
        false
    }

    /// Commit the edits of the document windows (markers, sonogram settings; the measured parameters are not edits) as
    /// undo steps once no mouse button is down (a drag is one step).
    pub(crate) fn track_edits(&mut self, ctx: &egui::Context) {
        let (down, now) = ctx.input(|i| (i.pointer.any_down(), i.time));
        if down {
            return;
        }
        for id in self.graph.ids() {
            if let Some(s) = self.doc_state(id) {
                let title = self
                    .graph
                    .get(id)
                    .map(|n| short_title(&n.title).to_string())
                    .unwrap_or_default();
                self.history.track(id, s, &title, now);
            }
        }
    }

    // ---------------------------------------------------------------- dialogs

    /// A located source file was checked (its row shows the result).
    pub(crate) fn located_checked(&mut self, index: usize, path: PathBuf, status: SourceStatus) {
        if let Some(p) = &mut self.session_prompt
            && let Some(row) = p.rows.get_mut(index)
            && row.decision == Decision::Located(path)
        {
            row.status = status;
            row.checking = false;
        }
    }

    /// The missing-source dialog of Open Session….
    pub(crate) fn session_prompt_modal(&mut self, ctx: &egui::Context) {
        let Some(p) = &mut self.session_prompt else {
            return;
        };
        let mut restore = false;
        let mut cancel = false;
        let mut locate: Option<usize> = None;
        egui::Modal::new(Id::unique("session_sources")).show(ctx, |ui| {
            ui.set_width(640.0);
            ui.heading("Session sources");
            ui.label(format!(
                "{}: some source files are missing or are not the files the session was \
                 saved with. Locate each file, skip it (the windows made from it are not \
                 restored) or open it anyway.",
                SaApp::file_name(&p.path)
            ));
            ui.add_space(6.0);
            let ok_color = egui::Color32::from_rgb(110, 190, 110);
            let bad_color = egui::Color32::from_rgb(230, 90, 80);
            egui::ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.6)
                .show(ui, |ui| {
                    for (i, (src, row)) in p.session.sources.iter().zip(&mut p.rows).enumerate() {
                        let path = match &row.decision {
                            Decision::Located(np) => np.clone(),
                            _ => src.path.clone(),
                        };
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("[{i}]")).weak());
                                ui.label(RichText::new(SaApp::file_name(&path)).strong());
                                ui.label(RichText::new(src.describe()).weak());
                            });
                            ui.add(
                                egui::Label::new(
                                    RichText::new(path.display().to_string())
                                        .monospace()
                                        .small(),
                                )
                                .truncate(),
                            )
                            .on_hover_text(path.display().to_string());
                            let (text, color) = match (&row.decision, &row.status) {
                                (Decision::Skip, _) => (
                                    "Skipped: its windows are not restored".to_string(),
                                    ui.visuals().weak_text_color(),
                                ),
                                (Decision::OpenAnyway, _) => (
                                    "Open anyway (results may differ from the saved session)"
                                        .to_string(),
                                    egui::Color32::from_rgb(220, 170, 60),
                                ),
                                (Decision::Located(_), _) if row.checking => (
                                    "Located: checking…".to_string(),
                                    ui.visuals().weak_text_color(),
                                ),
                                (Decision::Located(_), st) => (
                                    format!("Located: {}", st.describe()),
                                    if st.needs_attention() {
                                        bad_color
                                    } else {
                                        ok_color
                                    },
                                ),
                                (_, st) if st.needs_attention() => (st.describe(), bad_color),
                                (_, st) => (st.describe(), ok_color),
                            };
                            ui.label(RichText::new(text).color(color));
                            if row.status.needs_attention()
                                || matches!(row.decision, Decision::Located(_))
                            {
                                ui.horizontal(|ui| {
                                    if ui
                                        .button("Locate...")
                                        .on_hover_text("Choose where the file is now")
                                        .clicked()
                                    {
                                        locate = Some(i);
                                    }
                                    if ui
                                        .button("Skip")
                                        .on_hover_text("Do not restore the windows made from it")
                                        .clicked()
                                    {
                                        row.decision = Decision::Skip;
                                    }
                                    let exists = matches!(row.status, SourceStatus::Changed(_));
                                    if ui
                                        .add_enabled(exists, egui::Button::new("Open anyway"))
                                        .on_hover_text(
                                            "Use this file although its size or content \
                                             differs (the results may differ from the saved \
                                             session)",
                                        )
                                        .clicked()
                                    {
                                        row.decision = Decision::OpenAnyway;
                                    }
                                });
                            }
                        });
                    }
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                restore = ui
                    .add_enabled(p.ready(), egui::Button::new("Restore session"))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if let Some(i) = locate
            && self.screenshot.is_none()
            && let Some(file) = rfd::FileDialog::new()
                .set_title("Locate source file")
                .pick_file()
            && let Some(p) = &mut self.session_prompt
        {
            // The fingerprint (≤ 2 MiB read, maybe from a slow disk) is checked in a job.
            let rec = p.session.sources[i].clone();
            p.rows[i].decision = Decision::Located(file.clone());
            p.rows[i].checking = true;
            let label = format!("Checking {}", SaApp::file_name(&file));
            let h = sa_jobs::spawn(label.clone(), move |_ctx| {
                let status = rec.check_at(&file);
                Ok(Ok(loader::JobResult::LocatedChecked {
                    index: i,
                    path: file,
                    status,
                }))
            });
            self.push_job(label, h);
        }
        if cancel {
            self.session_prompt = None;
        } else if restore && let Some(p) = self.session_prompt.take() {
            self.session_path = Some(p.path.clone());
            let (session, choices) = p.resolve();
            self.restore_session(session, choices);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::LoadSource;
    use sa_analysis::{OpKind, Operation};
    use sa_core::{ParamSource, Selection};
    use std::time::{Duration, Instant};

    fn app() -> SaApp {
        SaApp::with_context(egui::Context::default(), None, Default::default())
    }

    /// Run the app's job loop until `done` (or fail after 60 s).
    fn pump(a: &mut SaApp, what: &str, done: impl Fn(&SaApp) -> bool) {
        let t0 = Instant::now();
        loop {
            a.poll_jobs();
            if done(a) && a.jobs.is_empty() {
                return;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "{what}: timed out; errors {:?}",
                a.errors
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sa-app-m7b-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A QPSK recording from sa-gen, written as a WAV.
    fn source(d: &std::path::Path) -> PathBuf {
        let p = sa_gen::ShapedParams {
            constellation: sa_gen::Constellation::Qpsk,
            pulse: sa_gen::Pulse::rrc(0.35),
            sample_rate: 8000.0,
            carrier: 1800.0,
            baud: 1200.0,
            len: 24_000,
            amp: 0.3,
            complex: false,
            seed: 5,
        };
        let x = sa_gen::add_awgn(&sa_gen::shaped(&p), 30.0, 6);
        let path = d.join("qpsk.wav");
        sa_io::write_wav_file_meta(&path, &x, 8000.0, sa_io::WavSampleFormat::Float32, None)
            .unwrap();
        path
    }

    fn open(a: &mut SaApp, path: &std::path::Path) -> DocId {
        let n = a.graph.len();
        a.start_load(
            path.to_path_buf(),
            LoadSource::Wav(sa_io::ChannelSelection::LEFT),
        );
        pump(a, "open", |a| a.graph.len() == n + 1);
        *a.graph.ids().last().unwrap()
    }

    fn run_op(a: &mut SaApp, parent: DocId, op: Operation) -> DocId {
        let n = a.graph.len();
        a.start_op(parent, op, OpenAs::Sonogram);
        pump(a, "op", |a| a.graph.len() == n + 1);
        *a.graph.ids().last().unwrap()
    }

    fn by_title(a: &SaApp, title: &str) -> DocId {
        a.graph
            .iter()
            .find(|n| n.title == title)
            .map(|n| n.id)
            .unwrap_or_else(|| panic!("no window '{title}'"))
    }

    /// Source → Filter → Shift → Resample with markers, parameters, a PhasePlane window and a
    /// closed middle document. Returns the app and the four ids.
    fn chain(d: &std::path::Path) -> (SaApp, [DocId; 4]) {
        let mut a = app();
        let src = source(d);
        let root = open(&mut a, &src);
        a.graph.get_mut(root).unwrap().selection = Selection::default().with_freq(1100.0, 2500.0);
        let f = run_op(&mut a, root, Operation::new(OpKind::Filter));
        let mut s = Operation::new(OpKind::Shift);
        s.params.hz = Some(-412.5);
        let sh = run_op(&mut a, f, s);
        let mut r = Operation::new(OpKind::Resample);
        r.params.sr = Some(9600.0);
        let rs = run_op(&mut a, sh, r);
        let n = a.graph.get_mut(rs).unwrap();
        n.selection = Selection::default()
            .with_time(1200, 20_000)
            .with_freq(1000.0, 2000.0);
        n.params.set_baud_rate(Some(1200.0), ParamSource::Manual);
        n.params.n_ary = Some(4);
        a.open_phaseplane(rs);
        let pp = a.phaseplanes.last_mut().unwrap();
        pp.params.br = 1200.0;
        pp.params.carrier = 1387.5;
        pp.params.n_ary = 4;
        pp.params.rrc = Some(0.25);
        pp.display = crate::phaseplane_view::Display::Transitions;
        pp.relative = true;
        a.shared.set_br(1199.75);
        let mut st = a.views[&rs].sono.settings();
        st.fft_size = 2048;
        st.map.range_db = 65.0;
        a.views.get_mut(&rs).unwrap().sono.set_settings(&st);
        (a, [root, f, sh, rs])
    }

    fn save(a: &mut SaApp, path: &std::path::Path) {
        a.save_session(path.to_path_buf());
        pump(a, "save", |_| path.exists());
        assert!(a.errors.is_empty(), "{:?}", a.errors);
    }

    /// E-5 round trip: the replayed documents are sample-identical, markers, parameters,
    /// sonogram settings, the PhasePlane window, Br and the closed history node come back.
    #[test]
    fn session_round_trip() {
        let d = tmp("roundtrip");
        let (mut a, [root, f, sh, rs]) = chain(&d);
        // The Shift window is closed: it stays in the history and is replayed for Resample.
        let label = "close shift".to_string();
        a.close_docs(&[sh], Some(label));
        assert!(a.history.closed.contains_key(&sh));
        let file = d.join("s.sasession");
        save(&mut a, &file);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"version\": 1") && text.contains("\"fingerprint\""));
        assert!(
            !text.contains("\"samples\""),
            "no sample data in the session"
        );

        let mut b = app();
        b.open_session(file.clone());
        pump(&mut b, "restore", |b| b.graph.len() == 3);
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        assert!(b.session_prompt.is_none());
        for id in [root, f, rs] {
            let n1 = a.graph.get(id).unwrap();
            let id2 = by_title(&b, &n1.title);
            let n2 = b.graph.get(id2).unwrap();
            assert_eq!(n2.signal.samples, n1.signal.samples, "{}", n1.title);
            assert_eq!(n2.signal.info.sample_rate, n1.signal.info.sample_rate);
            assert_eq!(n2.selection, n1.selection, "{}", n1.title);
            assert_eq!(n2.params, n1.params, "{}", n1.title);
            assert_eq!(n2.op, n1.op);
            assert_eq!(
                b.views[&id2].sono.settings(),
                a.views[&id].sono.settings(),
                "{}",
                n1.title
            );
        }
        let rs2 = by_title(&b, &a.graph.get(rs).unwrap().title);
        // Parent links survive the renumbering; the closed Shift is a history node.
        let sh2 = b.graph.get(rs2).unwrap().parent.unwrap();
        assert!(!b.graph.contains(sh2));
        assert_eq!(
            b.history.closed[&sh2].record.title,
            a.history.closed[&sh].record.title
        );
        // PhasePlane with its parameters.
        assert_eq!(b.phaseplanes.len(), 1);
        let (p1, p2) = (&a.phaseplanes[0], &b.phaseplanes[0]);
        assert_eq!(p2.doc, rs2);
        assert_eq!(p2.params, p1.params);
        assert_eq!(p2.display, p1.display);
        assert_eq!(p2.relative, p1.relative);
        assert_eq!(b.shared, a.shared);
        // Reopen the closed Shift from the history: identical to the original.
        let e = UndoEntry::Created {
            docs: vec![sh2],
            label: "reopen".into(),
        };
        assert!(b.reopen_step(vec![sh2], e, StepDir::New));
        pump(&mut b, "reopen", |b| b.graph.contains(sh2));
        assert_eq!(
            b.graph.get(sh2).unwrap().signal.samples,
            a.history.closed[&sh].kept.as_ref().unwrap().samples
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// U-1: a file opened with "Remove DC offset" and the Remove DC offset operation give the
    /// same samples; the operation is undoable; a session restores both (the open with the DC
    /// removed, the source read once), with the removed offset shown in Info.
    #[test]
    fn remove_dc_open_and_op_round_trip() {
        let d = tmp("dc");
        let mut a = app();
        // I/Q tone with DC offsets on I and Q, as a stereo WAV.
        let sr = 8000.0;
        let (oi, oq) = (-0.0123_f32, 0.0234_f32);
        let x: sa_core::Samples = sa_gen::complex_tone(sr, 16_000, 700.0, 0.4)
            .as_complex()
            .unwrap()
            .iter()
            .map(|c| sa_core::Complex32::new(c.re + oi, c.im + oq))
            .collect::<Vec<_>>()
            .into();
        let src = d.join("iq_dc.wav");
        sa_io::write_wav_file_meta(&src, &x, sr, sa_io::WavSampleFormat::Float32, None).unwrap();
        let before = std::fs::read(&src).unwrap();
        let iq = LoadSource::Wav(sa_io::ChannelSelection::IQ);
        // Opened as it is, then Remove DC offset.
        a.start_load(src.clone(), iq);
        pump(&mut a, "open", |a| a.graph.len() == 1);
        let raw = *a.graph.ids().last().unwrap();
        assert_eq!(a.views[&raw].sono.dc, None);
        let op = run_op(&mut a, raw, Operation::new(OpKind::RemoveDc));
        // Opened with "Remove DC offset".
        a.start_load_with(src.clone(), iq, dc_on());
        pump(&mut a, "open dc", |a| a.graph.len() == 3);
        let opened = *a.graph.ids().last().unwrap();
        assert_eq!(std::fs::read(&src).unwrap(), before, "source modified");
        let (n_op, n_open) = (a.graph.get(op).unwrap(), a.graph.get(opened).unwrap());
        assert_eq!(n_op.parent, Some(raw));
        assert_eq!(n_open.parent, None);
        assert!(n_open.title.ends_with("(DC removed)"), "{}", n_open.title);
        assert_eq!(n_op.signal.samples, n_open.signal.samples);
        for n in [n_op, n_open] {
            let dc = sa_analysis::ops::removed_dc(&n.op).unwrap();
            assert!((dc.i - f64::from(oi)).abs() < 1e-6, "{dc:?}");
            assert!((dc.q.unwrap() - f64::from(oq)).abs() < 1e-6, "{dc:?}");
            assert_eq!(a.views[&n.id].sono.dc, Some(dc));
        }
        assert_eq!(n_open.op.params["remove_dc"], serde_json::json!(true));
        let want = n_open.signal.samples.clone();
        // One source (same file, same channels); the DC removal is part of the open recipe.
        assert!(matches!(
            a.history.recipes[&opened],
            Recipe::Open {
                remove_dc: true,
                ..
            }
        ));

        let file = d.join("dc.sasession");
        save(&mut a, &file);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"remove_dc\": true"), "{text}");
        let mut b = app();
        b.open_session(file.clone());
        pump(&mut b, "restore", |b| b.graph.len() == 3);
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        for id in [raw, op, opened] {
            let n1 = a.graph.get(id).unwrap();
            let id2 = by_title(&b, &n1.title);
            let n2 = b.graph.get(id2).unwrap();
            assert_eq!(n2.signal.samples, n1.signal.samples, "{}", n1.title);
            assert_eq!(n2.op.name, n1.op.name, "{}", n1.title);
            // The offset comes back from the session's JSON (serde_json may round the last
            // bit of an f64; the samples are recomputed exactly).
            let near =
                |x: Option<sa_dsp::dc::DcOffset>, y: Option<sa_dsp::dc::DcOffset>| match (x, y) {
                    (None, None) => true,
                    (Some(x), Some(y)) => {
                        x.to_vec()
                            .iter()
                            .zip(y.to_vec())
                            .all(|(u, v)| (u - v).abs() <= 1e-15 * v.abs().max(1e-300))
                            && x.q.is_some() == y.q.is_some()
                    }
                    _ => false,
                };
            let (d1, d2) = (a.views[&id].sono.dc, b.views[&id2].sono.dc);
            assert!(near(d2, d1), "{}: {d2:?} vs {d1:?}", n1.title);
            assert!(
                near(
                    sa_analysis::ops::removed_dc(&n2.op),
                    sa_analysis::ops::removed_dc(&n1.op)
                ),
                "{}",
                n1.title
            );
            assert_eq!(n2.op.params.get("remove_dc"), n1.op.params.get("remove_dc"));
        }
        assert_eq!(
            b.graph
                .get(by_title(&b, &a.graph.get(opened).unwrap().title))
                .unwrap()
                .signal
                .samples,
            want
        );

        // Undo the operation: its window closes; Redo replays it.
        let want_op = a.graph.get(op).unwrap().signal.samples.clone();
        a.close_docs(&[opened], Some("close opened".into()));
        assert!(a.undo());
        pump(&mut a, "undo close", |a| a.graph.contains(opened));
        assert!(a.undo());
        assert!(!a.graph.contains(opened));
        assert!(a.undo());
        assert!(!a.graph.contains(op));
        assert!(a.redo());
        pump(&mut a, "redo op", |a| a.graph.contains(op));
        assert_eq!(a.graph.get(op).unwrap().signal.samples, want_op);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A missing source opens the dialog; Locate… restores from the new place, Skip restores
    /// nothing from it (with a message), and a different file is detected by its fingerprint.
    #[test]
    fn missing_and_changed_sources() {
        let d = tmp("missing");
        let (mut a, [_, _, _, rs]) = chain(&d);
        let file = d.join("s.sasession");
        save(&mut a, &file);
        let want = a.graph.get(rs).unwrap().signal.samples.clone();
        let src = d.join("qpsk.wav");
        let moved = d.join("elsewhere.wav");
        std::fs::rename(&src, &moved).unwrap();

        let mut b = app();
        b.open_session(file.clone());
        pump(&mut b, "check", |b| b.session_prompt.is_some());
        {
            let p = b.session_prompt.as_mut().unwrap();
            assert_eq!(p.rows[0].status, SourceStatus::Missing);
            assert!(!p.ready());
            // Locate…
            let st = SourceStatus::check(&moved, p.session.sources[0].fingerprint.as_ref());
            assert_eq!(st, SourceStatus::Ok, "same content at the new place");
            p.rows[0].status = st;
            p.rows[0].decision = Decision::Located(moved.clone());
            assert!(p.ready());
        }
        let p = b.session_prompt.take().unwrap();
        let (s, choices) = p.resolve();
        assert_eq!(s.sources[0].path, moved);
        b.restore_session(s, choices);
        pump(&mut b, "restore", |b| b.graph.len() == 4);
        let rs2 = by_title(&b, &a.graph.get(rs).unwrap().title);
        assert_eq!(b.graph.get(rs2).unwrap().signal.samples, want);
        // The located path is what the next save stores.
        assert_eq!(b.history.sources[0].path, moved);

        // Skip: nothing restored, the user is told why.
        let mut c = app();
        c.open_session(file.clone());
        pump(&mut c, "check", |c| c.session_prompt.is_some());
        c.session_prompt.as_mut().unwrap().rows[0].decision = Decision::Skip;
        let (s, choices) = c.session_prompt.take().unwrap().resolve();
        c.restore_session(s, choices);
        pump(&mut c, "restore", |c| !c.errors.is_empty());
        assert!(c.graph.is_empty());
        assert!(
            c.errors.iter().any(|e| e.contains("skipped")),
            "{:?}",
            c.errors
        );
        assert_eq!(c.history.closed.len(), 4, "still in the history");

        // A different file at the saved path: fingerprint mismatch → dialog; Open anyway.
        let other = sa_gen::multitone(8000.0, 24_000, &[(700.0, 0.3, 0.0)]);
        sa_io::write_wav_file_meta(&src, &other, 8000.0, sa_io::WavSampleFormat::Float32, None)
            .unwrap();
        let mut e = app();
        e.open_session(file.clone());
        pump(&mut e, "check", |e| e.session_prompt.is_some());
        let p = e.session_prompt.as_mut().unwrap();
        assert!(
            matches!(&p.rows[0].status, SourceStatus::Changed(d) if !d.is_empty()),
            "{:?}",
            p.rows[0].status
        );
        p.rows[0].decision = Decision::OpenAnyway;
        let (s, choices) = e.session_prompt.take().unwrap().resolve();
        e.restore_session(s, choices);
        pump(&mut e, "restore", |e| e.graph.len() == 4);
        let rs3 = by_title(&e, &a.graph.get(rs).unwrap().title);
        assert_ne!(e.graph.get(rs3).unwrap().signal.samples, want);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// X-3: Undo / Redo of operations and of a window close (also after the kept copy was
    /// dropped: replayed), and of a marker edit.
    #[test]
    fn undo_redo_sequences() {
        let d = tmp("undo");
        let mut a = app();
        let src = source(&d);
        let root = open(&mut a, &src);
        a.graph.get_mut(root).unwrap().selection = Selection::default().with_freq(1200.0, 2400.0);
        let f = run_op(&mut a, root, Operation::new(OpKind::Filter));
        let want = a.graph.get(f).unwrap().signal.samples.clone();
        assert_eq!(
            a.history.undo_label(),
            Some(short_title(&a.graph.get(f).unwrap().title))
        );

        // Close the Filter window (the Close button path), then Undo: reopened, same id.
        a.close_docs(&[f], Some("close filter".into()));
        assert!(!a.graph.contains(f));
        assert_eq!(a.history.undo_label(), Some("close filter"));
        assert!(a.undo());
        pump(&mut a, "undo close", |a| a.graph.contains(f));
        assert_eq!(a.graph.get(f).unwrap().signal.samples, want);
        assert_eq!(a.graph.live_parent(f), Some(root));
        // Redo closes it again; Undo reopens again.
        assert!(a.redo());
        assert!(!a.graph.contains(f));
        assert!(a.undo());
        pump(&mut a, "undo close 2", |a| a.graph.contains(f));

        // Undo the operation itself: its window closes; Redo replays it (kept copy dropped).
        assert!(a.undo());
        assert!(!a.graph.contains(f));
        a.history.keep_budget = 0;
        a.history.add_closed(f, a.history.closed[&f].clone());
        assert!(a.history.closed[&f].kept.is_none());
        assert!(a.redo());
        pump(&mut a, "redo op", |a| a.graph.contains(f));
        assert_eq!(a.graph.get(f).unwrap().signal.samples, want, "replayed");

        // Marker edit: one step (as after a drag), undone and redone.
        let before = a.graph.get(f).unwrap().selection;
        a.history.set_committed(f, a.doc_state(f).unwrap());
        a.graph.get_mut(f).unwrap().selection = before.with_time(100, 900);
        a.history.track(f, a.doc_state(f).unwrap(), "filter", 10.0);
        a.graph.get_mut(f).unwrap().selection = before.with_time(100, 1500);
        a.history.track(f, a.doc_state(f).unwrap(), "filter", 10.4);
        assert!(a.undo());
        assert_eq!(
            a.graph.get(f).unwrap().selection,
            before,
            "drag + nudge = one step"
        );
        assert!(a.redo());
        assert_eq!(
            a.graph.get(f).unwrap().selection,
            before.with_time(100, 1500)
        );
        // Sonogram settings are undoable too.
        let s0 = a.views[&f].sono.settings();
        let mut s1 = s0;
        s1.fft_size = 4096;
        a.views.get_mut(&f).unwrap().sono.set_settings(&s1);
        a.history.track(f, a.doc_state(f).unwrap(), "filter", 20.0);
        assert!(a.undo());
        assert_eq!(a.views[&f].sono.settings(), s0);

        // Undo back past the open: the root window closes; Redo reopens it.
        while a.undo() {}
        pump(&mut a, "undo all", |_| true);
        assert!(a.graph.is_empty(), "{:?}", a.graph.ids());
        assert!(a.redo());
        pump(&mut a, "redo open", |a| a.graph.contains(root));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Review 1: a second Undo while the first one's reopen is running is refused (nothing is
    /// dropped or skipped); the step reaches Redo only when the window is back; a reopen that
    /// fails puts the step back on Undo.
    #[test]
    fn undo_waits_for_the_reopen() {
        let d = tmp("undo-async");
        let mut a = app();
        let src = source(&d);
        let root = open(&mut a, &src);
        a.graph.get_mut(root).unwrap().selection = Selection::default().with_freq(1200.0, 2400.0);
        let f = run_op(&mut a, root, Operation::new(OpKind::Filter));
        a.close_docs(&[f], Some("close filter".into()));
        assert_eq!(a.history.depth(), (3, 0));
        assert!(a.undo(), "reopen started");
        assert!(!a.undo(), "refused while the reopen runs");
        assert!(!a.redo(), "refused while the reopen runs");
        assert_eq!(
            a.history.depth(),
            (2, 0),
            "the close step is pending, the rest untouched"
        );
        pump(&mut a, "reopen", |a| {
            a.graph.contains(f) && !a.history.busy()
        });
        assert_eq!(a.history.depth(), (2, 1));
        assert!(a.graph.contains(root) && a.graph.contains(f));
        assert_eq!(
            a.history.undo_label(),
            Some(short_title(&a.graph.get(f).unwrap().title))
        );
        // Undo + Redo at once: Redo waits too; afterwards the stacks are consistent.
        assert!(a.redo(), "close again");
        assert!(a.undo());
        assert!(!a.redo());
        pump(&mut a, "reopen 2", |a| {
            a.graph.contains(f) && !a.history.busy()
        });
        assert_eq!(a.history.depth(), (2, 1));
        // A reopen that fails (no kept copy, not replayable) returns the step to Undo.
        assert!(a.redo());
        assert!(!a.graph.contains(f));
        let c = a.history.closed.get_mut(&f).unwrap();
        c.record.recipe = Recipe::Unavailable {
            reason: "test".into(),
        };
        c.kept = None;
        assert!(a.undo());
        pump(&mut a, "failed reopen", |a| !a.history.busy());
        assert!(!a.graph.contains(f));
        assert_eq!(a.history.depth(), (3, 0), "back on Undo");
        assert!(
            a.errors.iter().any(|e| e.contains("test")),
            "{:?}",
            a.errors
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Review 2: an operation result arriving after CloseAllWindows is dropped (its job is
    /// cancelled, and a parent that vanished is not attached to).
    #[test]
    fn close_all_stops_operation_jobs() {
        let d = tmp("closeall");
        let mut a = app();
        let src = source(&d);
        let root = open(&mut a, &src);
        a.graph.get_mut(root).unwrap().selection = Selection::default().with_freq(1200.0, 2400.0);
        a.start_op(root, Operation::new(OpKind::Filter), OpenAs::Sonogram);
        a.close_all();
        pump(&mut a, "jobs end", |_| true);
        assert!(a.graph.is_empty(), "{:?}", a.graph.ids());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// History ▸ Close branch closes a window and its descendants in one step.
    #[test]
    fn close_branch_is_one_step() {
        let d = tmp("branch");
        let (mut a, [root, f, sh, rs]) = chain(&d);
        let b = a.branch(f);
        assert_eq!(b, vec![f, sh, rs]);
        a.close_docs(&b, Some("close branch".into()));
        assert_eq!(a.graph.ids(), vec![root]);
        assert!(a.phaseplanes.is_empty());
        assert!(a.undo());
        pump(&mut a, "undo branch", |a| a.graph.len() == 4);
        assert_eq!(
            a.phaseplanes.len(),
            1,
            "module windows come back with their document"
        );
        assert_eq!(a.phaseplanes[0].params.rrc, Some(0.25));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// G-10: every window of a file's chain (documents, closed middle ones, module windows)
    /// has the file's colour, a second file another one; the colours and a floating window
    /// survive Save / Open Session; Options ▸ Colour windows by file off removes them.
    #[test]
    fn file_colors_follow_the_chain_and_the_session() {
        let d = tmp("colors");
        let (mut a, [root, f, sh, rs]) = chain(&d);
        let second = d.join("second.wav");
        std::fs::copy(source(&d), &second).unwrap();
        let other = open(&mut a, &second);
        // The first file has entry 4 (as if other files had come and gone).
        a.colors.set(root.0, 4);
        a.update_tints();
        let c4 = crate::mdi::file_color(4);
        for id in [root, f, sh, rs] {
            assert_eq!(a.root_doc(id), root);
            assert_eq!(a.doc_color(id), Some(c4), "{id}");
            assert_eq!(a.mdi.tint(doc_window_id(id)), Some(c4));
        }
        let pp = Id::unique(("phaseplane", a.phaseplanes[0].id));
        assert_eq!(a.mdi.tint(pp), Some(c4));
        // The separate WF window: closed (its placement and colour forgotten) and reopened,
        // it has the chain's colour again.
        a.views.get_mut(&rs).unwrap().wave_open = true;
        a.update_tints();
        assert_eq!(a.mdi.tint(wave_window_id(rs)), Some(c4));
        a.mdi.forget(wave_window_id(rs));
        a.views.get_mut(&rs).unwrap().wave_open = false;
        a.update_tints();
        assert_eq!(a.mdi.tint(wave_window_id(rs)), Some(c4));
        a.mdi.forget(wave_window_id(rs));
        a.views.get_mut(&rs).unwrap().wave_open = true;
        a.update_tints();
        assert_eq!(a.mdi.tint(wave_window_id(rs)), Some(c4));
        // The second file: the least used entry (0), distinct.
        assert_eq!(a.doc_color(other), Some(crate::mdi::file_color(0)));
        // A closed middle document keeps the chain's colour (History panel).
        a.close_docs(&[sh], Some("close shift".into()));
        a.update_tints();
        assert_eq!(a.root_doc(rs), root);
        assert_eq!(a.doc_color(sh), Some(c4));
        assert_eq!(a.doc_color(rs), Some(c4));
        // The Resample window floats in its own OS window.
        let area = a.doc_area;
        let floating = sa_session::Placement {
            rect: [20.0, 10.0, 600.0, 400.0],
            maximized: false,
            collapsed: false,
            floating: Some([900.0, 120.0, 700.0, 500.0]),
        };
        a.mdi.restore_placement(doc_window_id(rs), &floating, area);
        let file = d.join("colors.sasession");
        save(&mut a, &file);

        let mut b = app();
        b.open_session(file.clone());
        pump(&mut b, "restore", |b| b.graph.len() == 4);
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        b.update_tints();
        let title = |id: DocId| a.graph.get(id).unwrap().title.clone();
        let (root2, rs2, other2) = (
            by_title(&b, &title(root)),
            by_title(&b, &title(rs)),
            by_title(&b, &title(other)),
        );
        assert_eq!(b.root_doc(rs2), root2);
        assert_eq!(b.doc_color(rs2), Some(c4));
        assert_eq!(b.doc_color(root2), Some(c4));
        assert_eq!(b.doc_color(other2), Some(crate::mdi::file_color(0)));
        let p = b.mdi.placement(doc_window_id(rs2), b.doc_area).unwrap();
        assert_eq!(p.floating, floating.floating);
        // Colours off: no frame colour anywhere.
        b.file_colors_on = false;
        b.update_tints();
        assert_eq!(b.doc_color(rs2), None);
        assert_eq!(b.mdi.tint(doc_window_id(rs2)), None);
        // CloseAllWindows forgets the colours.
        b.close_all();
        assert_eq!(b.colors.get(root2.0), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    // ------------------------------------------------------------ U-1 tester (workflows)

    /// A real QPSK recording (sa-gen) with a known DC offset, as a float WAV.
    fn u1t_source(d: &std::path::Path, off: f32) -> PathBuf {
        let p = sa_gen::ShapedParams {
            constellation: sa_gen::Constellation::Qpsk,
            pulse: sa_gen::Pulse::rrc(0.35),
            sample_rate: 8000.0,
            carrier: 1800.0,
            baud: 1200.0,
            len: 24_000,
            amp: 0.3,
            complex: false,
            seed: 21,
        };
        let x: sa_core::Samples = sa_gen::add_awgn(&sa_gen::shaped(&p), 25.0, 22)
            .as_real()
            .unwrap()
            .iter()
            .map(|v| v + off)
            .collect::<Vec<f32>>()
            .into();
        let path = d.join("u1t_dc.wav");
        sa_io::write_wav_file_meta(&path, &x, 8000.0, sa_io::WavSampleFormat::Float32, None)
            .unwrap();
        path
    }

    /// U-1 workflow: open with "Remove DC offset" → Filter → save the session → restore in a
    /// new app: both documents are sample-identical, the open still has the DC removed (and
    /// the DC line), the filter's parent is the DC-removed open. Then History ▸ Reopen of the
    /// closed documents with no kept copy (a real replay from the file) gives the same samples.
    #[test]
    fn u1t_open_dc_filter_session_restore_and_reopen() {
        let d = tmp("u1t-wf");
        let off = 0.0625f32;
        let src = u1t_source(&d, off);
        let before = std::fs::read(&src).unwrap();
        let mut a = app();
        a.start_load_with(
            src.clone(),
            LoadSource::Wav(sa_io::ChannelSelection::LEFT),
            dc_on(),
        );
        pump(&mut a, "open dc", |a| a.graph.len() == 1);
        let root = *a.graph.ids().last().unwrap();
        let x = a.graph.get(root).unwrap().signal.samples.clone();
        let m: f64 = x
            .as_real()
            .unwrap()
            .iter()
            .map(|&v| f64::from(v))
            .sum::<f64>()
            / x.len() as f64;
        assert!(m.abs() < 1e-7, "opened with DC removed, mean {m}");
        let dc = a.views[&root].sono.dc.expect("DC line shown");
        assert!((dc.i - f64::from(off)).abs() < 2e-3, "{dc:?}");
        // Filter 1100…2500 Hz on the DC-removed document.
        a.graph.get_mut(root).unwrap().selection = Selection::default().with_freq(1100.0, 2500.0);
        let f = run_op(&mut a, root, Operation::new(OpKind::Filter));
        assert_eq!(a.views[&f].sono.dc, None, "a Filter child has no DC line");
        let want_root = a.graph.get(root).unwrap().signal.samples.clone();
        let want_f = a.graph.get(f).unwrap().signal.samples.clone();
        let (t_root, t_f) = (
            a.graph.get(root).unwrap().title.clone(),
            a.graph.get(f).unwrap().title.clone(),
        );

        let file = d.join("u1t.sasession");
        save(&mut a, &file);
        let mut b = app();
        b.open_session(file.clone());
        pump(&mut b, "restore", |b| b.graph.len() == 2);
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let (r2, f2) = (by_title(&b, &t_root), by_title(&b, &t_f));
        assert_eq!(b.graph.get(r2).unwrap().signal.samples, want_root);
        assert_eq!(b.graph.get(f2).unwrap().signal.samples, want_f);
        assert_eq!(b.graph.get(f2).unwrap().parent, Some(r2));
        assert!(b.views[&r2].sono.dc.is_some(), "DC line after restore");
        assert_eq!(std::fs::read(&src).unwrap(), before, "source modified");

        // History ▸ Reopen after closing both, without kept copies: replayed from the file.
        a.close_docs(&[f], Some("close filter".into()));
        a.close_docs(&[root], Some("close open".into()));
        assert!(a.graph.is_empty());
        for id in [root, f] {
            a.history.closed.get_mut(&id).unwrap().kept = None;
        }
        let entry = crate::history::UndoEntry::Created {
            docs: vec![root, f],
            label: "reopen".into(),
        };
        assert!(a.reopen_step(vec![root, f], entry, crate::history::StepDir::New));
        pump(&mut a, "reopen", |a| {
            a.graph.contains(root) && a.graph.contains(f) && !a.history.busy()
        });
        assert!(a.errors.is_empty(), "{:?}", a.errors);
        assert_eq!(
            a.graph.get(root).unwrap().signal.samples,
            want_root,
            "Reopen of a file opened with Remove DC offset"
        );
        assert_eq!(a.graph.get(f).unwrap().signal.samples, want_f);
        assert!(a.views[&root].sono.dc.is_some(), "DC line after Reopen");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// U-1: ⇧⌘D is the Remove DC offset command; run on the active window it derives the
    /// DC-removed document; Undo removes it, Redo brings back the same samples.
    #[test]
    fn u1t_shortcut_undo_redo() {
        use egui::{Event, Key, Modifiers};
        let mut ev = vec![Event::Key {
            key: Key::D,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::COMMAND
            },
        }];
        let cmds = crate::commands::take_commands(&mut ev, false, false);
        assert_eq!(cmds, [crate::commands::Command::RemoveDc]);
        // ⌘D alone is not Remove DC offset.
        let mut ev = vec![Event::Key {
            key: Key::D,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }];
        assert!(
            !crate::commands::take_commands(&mut ev, false, false)
                .contains(&crate::commands::Command::RemoveDc)
        );

        let d = tmp("u1t-key");
        let src = u1t_source(&d, -0.03);
        let mut a = app();
        let root = open(&mut a, &src);
        let x = a.graph.get(root).unwrap().signal.samples.clone();
        let want = sa_dsp::dc::remove_dc(&x, &sa_dsp::no_progress).unwrap();
        a.active = Some(root);
        let ctx = a.ctx.clone();
        a.run_command(&ctx, crate::commands::Command::RemoveDc);
        pump(&mut a, "dc op", |a| a.graph.len() == 2);
        let id = *a.graph.ids().last().unwrap();
        let n = a.graph.get(id).unwrap();
        assert_eq!(n.parent, Some(root));
        assert_eq!(n.op.name, "remove_dc");
        assert_eq!(n.signal.samples, want.0);
        assert_eq!(a.views[&id].sono.dc, Some(want.1));
        assert!(a.undo());
        pump(&mut a, "undo", |a| !a.history.busy());
        assert!(!a.graph.contains(id), "Undo removes the result");
        assert_eq!(
            a.graph.get(root).unwrap().signal.samples,
            x,
            "parent untouched"
        );
        assert!(a.redo());
        pump(&mut a, "redo", |a| {
            a.graph.contains(id) && !a.history.busy()
        });
        assert_eq!(a.graph.get(id).unwrap().signal.samples, want.0);
        assert_eq!(a.views[&id].sono.dc, Some(want.1));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// U-7: Segment… opens the dialog; a segment opens with it in the title and Info; a
    /// session saved with it reads the same segment back (sample-identical, same title, the
    /// segment in Info), and so does an operation on it.
    #[test]
    fn segment_session_round_trip() {
        let d = tmp("segment");
        let src = source(&d);
        let mut a = app();
        // Segment… of the explorer: the dialog opens, nothing loads.
        a.open_wav_with(src.clone(), ask());
        pump(&mut a, "ask", |a| a.segment_dialogs.len() == 1);
        assert_eq!(a.graph.len(), 0);
        let dlg = a.segment_dialogs.pop_front().unwrap();
        assert_eq!(dlg.pick.extent.frames, 24_000);
        // The whole file fits: the default is all of it.
        assert_eq!(dlg.pick.seg, sa_io::Segment::new(0, 24_000));
        let seg = sa_io::Segment::new(4000, 12_000);
        a.start_load_with(
            src.clone(),
            LoadSource::Wav(sa_io::ChannelSelection::LEFT),
            loader::LoadOptions::default().with_segment(loader::SegmentAsk::Use(seg)),
        );
        pump(&mut a, "open segment", |a| a.graph.len() == 1);
        assert!(a.errors.is_empty(), "{:?}", a.errors);
        let root = *a.graph.ids().last().unwrap();
        let n = a.graph.get(root).unwrap();
        assert_eq!(n.title, "qpsk.wav [00:00:00.500 + 00:00:01.500]");
        assert_eq!(n.signal.samples.len(), 12_000);
        let full = sa_io::WavFile::open(&src)
            .unwrap()
            .read(sa_io::ChannelSelection::LEFT)
            .unwrap();
        assert_eq!(
            n.signal.samples.as_real().unwrap(),
            &full.as_real().unwrap()[4000..16_000]
        );
        assert!(
            a.views[&root]
                .details
                .iter()
                .any(|(k, v)| k == "Segment offset" && v.starts_with("0.5 s"))
        );
        assert_eq!(a.history.sources[0].segment, Some(seg));
        a.graph.get_mut(root).unwrap().selection = Selection::default().with_freq(1100.0, 2500.0);
        let f = run_op(&mut a, root, Operation::new(OpKind::Filter));
        let file = d.join("seg.sasession");
        save(&mut a, &file);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"segment\""), "{text}");

        let mut b = app();
        b.open_session(file.clone());
        pump(&mut b, "restore", |b| b.graph.len() == 2);
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        assert!(b.session_prompt.is_none(), "the fingerprint matches");
        for id in [root, f] {
            let n1 = a.graph.get(id).unwrap();
            let id2 = by_title(&b, &n1.title);
            assert_eq!(b.graph.get(id2).unwrap().signal.samples, n1.signal.samples);
        }
        let root2 = by_title(&b, "qpsk.wav [00:00:00.500 + 00:00:01.500]");
        assert!(
            b.views[&root2]
                .details
                .iter()
                .any(|(k, v)| k == "Segment" && v.contains("samples 4000 … 16000")),
            "{:?}",
            b.views[&root2].details
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    fn ask() -> loader::LoadOptions {
        loader::LoadOptions::default().with_segment(loader::SegmentAsk::Ask)
    }

    /// U-7 review: two files waiting for a segment both get their dialog, one after the other
    /// (the second does not replace the first); Cancel drops the front one, Open loads it.
    #[test]
    fn segment_dialogs_queue() {
        let d = tmp("segqueue");
        let one = source(&d);
        let two = d.join("two.wav");
        std::fs::copy(&one, &two).unwrap();
        let mut a = app();
        let left = LoadSource::Wav(sa_io::ChannelSelection::LEFT);
        a.start_load_with(one.clone(), left, ask());
        a.start_load_with(two.clone(), left, ask());
        pump(&mut a, "two dialogs", |a| a.segment_dialogs.len() == 2);
        let mut paths: Vec<PathBuf> = a.segment_dialogs.iter().map(|d| d.path.clone()).collect();
        paths.sort();
        let mut want = vec![one.clone(), two.clone()];
        want.sort();
        assert_eq!(paths, want);
        // Cancel the front one: the other is shown next.
        let front = a.segment_dialogs[0].path.clone();
        a.segment_outcome(crate::segment_dialog::SegmentOutcome::Cancel);
        assert_eq!(a.segment_dialogs.len(), 1);
        let next = a.segment_dialogs[0].clone();
        assert_ne!(next.path, front);
        // Open it with a segment.
        a.segment_outcome(crate::segment_dialog::SegmentOutcome::Open {
            path: next.path.clone(),
            source: next.source,
            segment: Some(sa_io::Segment::new(0, 8000)),
            opts: next.opts,
        });
        assert!(a.segment_dialogs.is_empty());
        pump(&mut a, "open", |a| a.graph.len() == 1);
        let n = a.graph.get(*a.graph.ids().last().unwrap()).unwrap();
        assert_eq!(n.signal.samples.len(), 8000);
        assert!(
            n.title.ends_with("[00:00:00.000 + 00:00:01.000]"),
            "{}",
            n.title
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// U-7 review: Segment… goes with that one open only. Through the channel question it is
    /// kept (and dropped with Cancel); a later plain open of the same file (Recent, drop,
    /// command line) loads whole without the dialog.
    #[test]
    fn segment_request_does_not_go_stale() {
        let d = tmp("segstale");
        let mono = source(&d);
        // A stereo file (two channels, no I/Q metadata): the channel question.
        let x: Vec<sa_core::Complex32> = (0..8000)
            .map(|i| sa_core::Complex32::new((i as f32 * 0.01).sin(), 0.1))
            .collect();
        let stereo = d.join("stereo.wav");
        sa_io::write_wav_file(&stereo, &x.into(), 8000.0, sa_io::WavSampleFormat::Float32).unwrap();
        let mut a = app();
        // Segment… on the stereo file: the question carries it; Cancel drops it.
        a.open_wav_with(stereo.clone(), ask());
        pump(&mut a, "prompt", |a| a.channel_prompt.is_some());
        assert_eq!(a.channel_prompt.as_ref().unwrap().opts, ask());
        a.channel_prompt = None;
        // A plain open of the same file: the question without Segment…, then a whole load.
        a.open_wav(stereo.clone());
        pump(&mut a, "prompt 2", |a| a.channel_prompt.is_some());
        let p = a.channel_prompt.take().unwrap();
        assert_eq!(p.opts, loader::LoadOptions::default());
        a.start_load_with(
            p.path,
            LoadSource::Wav(sa_io::ChannelSelection::LEFT),
            p.opts,
        );
        pump(&mut a, "stereo whole", |a| a.graph.len() == 1);
        assert!(a.segment_dialogs.is_empty());
        // Segment… on the stereo file, answered: the dialog follows the answer.
        a.open_wav_with(stereo.clone(), ask());
        pump(&mut a, "prompt 3", |a| a.channel_prompt.is_some());
        let p = a.channel_prompt.take().unwrap();
        a.start_load_with(p.path, LoadSource::Wav(sa_io::ChannelSelection::IQ), p.opts);
        pump(&mut a, "dialog", |a| a.segment_dialogs.len() == 1);
        assert_eq!(a.segment_dialogs[0].pick.extent.decoded_frame_bytes, 8);
        a.segment_outcome(crate::segment_dialog::SegmentOutcome::Cancel);
        // Mono: Segment… asks once; the next plain open loads whole.
        a.open_wav_with(mono.clone(), ask());
        pump(&mut a, "mono dialog", |a| a.segment_dialogs.len() == 1);
        a.segment_outcome(crate::segment_dialog::SegmentOutcome::Cancel);
        a.open_wav(mono.clone());
        pump(&mut a, "mono whole", |a| a.graph.len() == 2);
        assert!(a.segment_dialogs.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    fn dc_on() -> loader::LoadOptions {
        loader::LoadOptions::default().with_remove_dc(true)
    }

    /// U-7 × U-1: a segment opened with "Remove DC offset": the mean of the segment (not of
    /// the file) is removed; the title and Info show the segment and the DC line; a session
    /// round trip reads the same segment and removes the same DC (segment first, then DC).
    #[test]
    fn segment_with_remove_dc_round_trip() {
        let d = tmp("segdc");
        let off = 0.0625f32;
        let src = u1t_source(&d, off);
        let full = sa_io::WavFile::open(&src)
            .unwrap()
            .read(sa_io::ChannelSelection::LEFT)
            .unwrap();
        let seg = sa_io::Segment::new(4000, 12_000);
        // The segment's own mean (the file's differs slightly: other samples).
        let part = &full.as_real().unwrap()[4000..16_000];
        let mean = part.iter().map(|&v| f64::from(v)).sum::<f64>() / part.len() as f64;
        let mut a = app();
        let opts = dc_on().with_segment(loader::SegmentAsk::Use(seg));
        assert!(opts.remove_dc, "with_segment keeps the other options");
        a.start_load_with(
            src.clone(),
            LoadSource::Wav(sa_io::ChannelSelection::LEFT),
            opts,
        );
        pump(&mut a, "open segment dc", |a| a.graph.len() == 1);
        assert!(a.errors.is_empty(), "{:?}", a.errors);
        let root = *a.graph.ids().last().unwrap();
        let n = a.graph.get(root).unwrap();
        assert_eq!(
            n.title,
            "u1t_dc.wav [00:00:00.500 + 00:00:01.500] (DC removed)"
        );
        let y = n.signal.samples.as_real().unwrap();
        assert_eq!(y.len(), 12_000);
        let m: f64 = y.iter().map(|&v| f64::from(v)).sum::<f64>() / y.len() as f64;
        assert!(m.abs() < 1e-7, "segment mean removed: {m}");
        for (k, (&got, &orig)) in y.iter().zip(part).enumerate().step_by(997) {
            assert!(
                (f64::from(got) - (f64::from(orig) - mean)).abs() < 1e-6,
                "sample {k}"
            );
        }
        let dc = a.views[&root].sono.dc.expect("DC line in Info");
        assert!((dc.i - mean).abs() < 1e-6, "{dc:?} vs {mean}");
        assert!(
            a.views[&root]
                .details
                .iter()
                .any(|(k, v)| k == "Segment" && v.contains("samples 4000 … 16000"))
        );
        assert_eq!(a.history.sources.len(), 1);
        assert_eq!(a.history.sources[0].segment, Some(seg));
        assert!(matches!(
            a.history.recipes[&root],
            sa_session::Recipe::Open {
                remove_dc: true,
                ..
            }
        ));
        // The same file opened plainly (whole, no DC removal) shares nothing it should not:
        // another segment key, another source.
        a.start_load(src.clone(), LoadSource::Wav(sa_io::ChannelSelection::LEFT));
        pump(&mut a, "open whole", |a| a.graph.len() == 2);
        assert_eq!(a.history.sources.len(), 2);
        let file = d.join("segdc.sasession");
        save(&mut a, &file);

        let mut b = app();
        b.open_session(file.clone());
        pump(&mut b, "restore", |b| b.graph.len() == 2);
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let r2 = by_title(&b, "u1t_dc.wav [00:00:00.500 + 00:00:01.500] (DC removed)");
        assert_eq!(
            b.graph.get(r2).unwrap().signal.samples,
            a.graph.get(root).unwrap().signal.samples
        );
        let dc2 = b.views[&r2].sono.dc.expect("DC line after restore");
        assert!((dc2.i - mean).abs() < 1e-6);
        assert!(
            b.views[&r2]
                .details
                .iter()
                .any(|(k, v)| k == "Segment" && v.contains("samples 4000 … 16000"))
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
