//! Desktop AI panel (M1): a sidebar chat wired to [`noter_ai`]'s BYOK
//! providers, driven by the user's persisted AI settings.
//!
//! Background calls run on rune's [`Latest`] worker pool (see the `fetch`
//! example): `request` runs a blocking closure off the UI thread, and
//! [`poll_ai`] drains landed answers from the `spec.poll` hook, so the UI
//! never blocks. Conversation history is in-memory only (session lifetime).
//!
//! Streaming: the worker body consumes `Provider::complete_stream` and
//! appends each incremental fragment to a shared [`StreamShared`] buffer,
//! waking the window waker so `poll_ai` mirrors the partial text into the
//! panel (typewriter effect); the final answer lands through `Latest` as
//! before. Cancellation is cooperative: rune cannot abort a running worker
//! job, so closing the panel sets `StreamShared::cancel`; the worker stops
//! at the next fragment and drops the stream, which also stops the
//! provider's background pump task.

use rune::tok::{radius, type_};
use rune::{Color, El, Latest, ScrollSpec, TextEdit, Tx, col, el, row, text, text_input};
use noter_ai::{
    AiSettings, CompletionRequest, Message, ProviderKind, Role, build_provider,
};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::StreamExt as _;

use crate::{State, i18n::Tr, theme::TokenTable};

/// Built-in system prompt for the assistant.
const SYSTEM_PROMPT: &str = "You are the noter note assistant. You help the user with their notes: \
rewriting, continuing, summarizing and translating text. Answer concisely and, unless asked \
otherwise, reply in the language the user writes in.";
/// Cap on note context injected into the request (bytes of text).
const MAX_CONTEXT_CHARS: usize = 8000;
/// Cap on kept conversation messages (oldest are dropped first).
const MAX_HISTORY: usize = 40;

/// Which one-shot editor action to run against the current note/selection.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AiAction {
    Rewrite,
    Continue,
    Summarize,
    Translate,
}

impl AiAction {
    /// Visible pill label (from the i18n table).
    fn label(self, t: &Tr) -> &'static str {
        match self {
            AiAction::Rewrite => t.rewrite,
            AiAction::Continue => t.continue_writing,
            AiAction::Summarize => t.summarize,
            AiAction::Translate => t.translate,
        }
    }

    /// The user-facing instruction sent to the model. Kept in English on
    /// purpose: this is a model prompt, not UI copy.
    fn prompt(self, source: &str, target_lang: usize) -> String {
        let head = match self {
            AiAction::Rewrite => {
                "Rewrite the following text for clarity and flow. Return only the rewritten text."
            }
            AiAction::Continue => {
                "Continue writing the following text naturally, matching its tone and style. \
Return only the continuation."
            }
            AiAction::Summarize => "Summarize the following text concisely.",
            AiAction::Translate => match target_lang {
                1 => "Translate the following text into Chinese. Return only the translation.",
                _ => "Translate the following text into English. Return only the translation.",
            },
        };
        format!("{head}\n\n---\n{source}")
    }
}

/// One message in the in-memory conversation.
#[derive(Clone)]
pub(crate) struct ChatMsg {
    user: bool,
    content: String,
}

/// A reply landing from the worker pool.
pub(crate) struct AiReply {
    answer: Result<String, String>,
}

/// Shared buffer between the streaming worker and the UI thread. `buf`
/// accumulates fragments as they arrive; the worker wakes the window waker
/// after each one so `poll_ai` mirrors it into the panel. `cancel` is the
/// cooperative cancellation flag (see the module docs).
struct StreamShared {
    buf: Mutex<String>,
    cancel: AtomicBool,
}

impl StreamShared {
    fn new() -> Self {
        StreamShared { buf: Mutex::new(String::new()), cancel: AtomicBool::new(false) }
    }

    fn push(&self, chunk: &str) {
        if let Ok(mut buf) = self.buf.lock() {
            buf.push_str(chunk);
        }
    }

    fn text(&self) -> String {
        self.buf.lock().map(|b| b.clone()).unwrap_or_default()
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// Sidebar AI panel state (desktop only). Everything here is in-memory;
/// provider configuration lives in [`crate::Settings`].
pub(crate) struct AiPanel {
    pub open: bool,
    pub input: TextEdit,
    pub history: Vec<ChatMsg>,
    pub busy: bool,
    pub error: Option<String>,
    /// Attach the current note's text as context (on by default).
    pub include_note: bool,
    /// Translation target: 0 = English, 1 = Chinese.
    pub translate_lang: usize,
    /// Text of the most recent assistant answer (gets the action buttons).
    pub last_result: Option<String>,
    /// Shared buffer of the in-flight streaming answer (while `busy`).
    stream: Option<Arc<StreamShared>>,
    /// Mirror of `stream`'s buffer shown while the answer is generating.
    pub streaming: String,
    /// The `AppSpec::setup` waker, cloned into the streaming worker.
    stream_waker: Option<rune::Waker>,
    pub latest: Latest<AiReply>,
}

impl Default for AiPanel {
    fn default() -> Self {
        AiPanel {
            open: false,
            input: TextEdit::new(String::new()),
            history: Vec::new(),
            busy: false,
            error: None,
            include_note: true,
            translate_lang: 0,
            last_result: None,
            stream: None,
            streaming: String::new(),
            stream_waker: None,
            latest: Latest::default(),
        }
    }
}

/// Attach the worker-pool waker (called once from `AppSpec::setup`).
pub(crate) fn setup_ai(s: &mut State, waker: rune::Waker) {
    s.ai.latest.set_waker(waker.clone());
    s.ai.stream_waker = Some(waker);
}

/// Drain landed answers (called from `AppSpec::poll`). Returns true when the
/// visible state changed so the runtime redraws.
pub(crate) fn poll_ai(s: &mut State, tx: &mut Tx) -> bool {
    let mut changed = false;
    // Mirror the streaming buffer into the visible partial answer (the
    // worker wakes us after every fragment for the typewriter effect).
    if s.ai.busy {
        if let Some(shared) = &s.ai.stream {
            let partial = shared.text();
            if partial != s.ai.streaming {
                s.ai.streaming = partial;
                changed = true;
            }
        }
    }
    let Some(reply) = s.ai.latest.take() else {
        if changed {
            tx.instant();
        }
        return changed;
    };
    // The final answer landed: fold it (and any mid-stream error) into the
    // conversation and clear the busy state on every path.
    s.ai.busy = false;
    s.ai.stream = None;
    let partial = std::mem::take(&mut s.ai.streaming);
    match reply.answer {
        Ok(text) => {
            s.ai.history.push(ChatMsg { user: false, content: text.clone() });
            s.ai.last_result = Some(text);
        }
        Err(e) => {
            if partial.trim().is_empty() {
                s.ai.error = Some(e);
            } else {
                // Mid-stream failure: keep what was generated and append
                // the error as a trailing line in the same message.
                let content = format!("{partial}\n\n[error] {e}");
                s.ai.history.push(ChatMsg { user: false, content });
                s.ai.last_result = Some(partial);
            }
        }
    }
    tx.instant();
    true
}

/// Top-bar "AI" entry: toggles the sidebar panel (closing the workspace
/// overlays is left to the existing buttons).
pub(crate) fn toggle_ai(s: &mut State) {
    if s.ai.open {
        close_ai(s);
    } else {
        s.ai.open = true;
    }
}

/// Close the panel, cancelling an in-flight stream. Busy state is cleaned
/// up here too: success, failure and user close all end with `busy =
/// false`.
pub(crate) fn close_ai(s: &mut State) {
    s.ai.open = false;
    if !s.ai.busy {
        return;
    }
    let partial = match &s.ai.stream {
        Some(shared) => {
            shared.cancel.store(true, Ordering::Relaxed);
            shared.text()
        }
        None => String::new(),
    };
    // Drop the pending request: a stale answer that still lands later is
    // discarded by `Latest`, and the worker stops at the next fragment.
    s.ai.latest.cancel();
    s.ai.busy = false;
    s.ai.stream = None;
    s.ai.streaming.clear();
    // Keep whatever was already generated as the assistant turn.
    if !partial.trim().is_empty() {
        s.ai.history.push(ChatMsg { user: false, content: partial.clone() });
        s.ai.last_result = Some(partial);
    }
}

/// Map the persisted provider index (0/1/2) to a [`ProviderKind`].
fn provider_kind(idx: u8) -> ProviderKind {
    match idx {
        1 => ProviderKind::Anthropic,
        2 => ProviderKind::Ollama,
        _ => ProviderKind::OpenAiCompat,
    }
}

/// Build the runtime [`AiSettings`] from the persisted user settings, or a
/// human-readable configuration error (never panic, never log the key).
fn ai_settings(s: &State) -> Result<AiSettings, String> {
    let t = s.t();
    let g = &s.settings;
    let model = g.ai_model.trim().to_string();
    if model.is_empty() {
        return Err(String::from(t.ai_err_no_model));
    }
    let kind = provider_kind(g.ai_provider);
    let key = g.ai_key.trim();
    if kind != ProviderKind::Ollama && key.is_empty() {
        return Err(String::from(t.ai_err_no_key));
    }
    let base = g.ai_base_url.trim();
    Ok(AiSettings {
        provider_kind: kind,
        base_url: if base.is_empty() { None } else { Some(base.to_string()) },
        model,
        api_key: if key.is_empty() { None } else { Some(noter_ai::SecretString::new(key)) },
    })
}

/// The text an action operates on: the editor selection when there is one,
/// otherwise the paragraph under the caret, otherwise the whole note.
/// Rune's `TextEdit` exposes `range()`/`selected()`, so no fallback chain is
/// needed beyond selection → paragraph → whole note.
fn source_text(edit: &TextEdit) -> (String, &'static str) {
    if edit.has_any_selection() {
        let sel = edit.selected().to_string();
        if !sel.trim().is_empty() {
            return (sel, "selection");
        }
    }
    let text = &edit.text;
    if text.trim().is_empty() {
        return (String::new(), "note");
    }
    let caret = edit.range().1.min(text.len());
    // Expand to the paragraph (contiguous non-empty lines) around the caret.
    let bytes = text.as_bytes();
    let mut start = caret.min(bytes.len());
    while start > 0 {
        let prev = start - 1;
        if bytes[prev] == b'\n' && (prev == 0 || bytes[prev - 1] == b'\n') {
            break;
        }
        start = prev;
    }
    let mut end = caret.min(bytes.len());
    while end < bytes.len() && !(bytes[end] == b'\n' && end + 1 < bytes.len() && bytes[end + 1] == b'\n')
    {
        end += 1;
    }
    let para = text[start..end].trim().to_string();
    if para.is_empty() {
        (text.clone(), "note")
    } else {
        (para, "paragraph at cursor")
    }
}

/// Schedule one completion on the worker pool. `history` is the visible
/// conversation so far; `prompt` is the new user turn.
fn dispatch(s: &mut State, prompt: String, echo: String) {
    if s.ai.busy {
        return;
    }
    let settings = match ai_settings(s) {
        Ok(v) => v,
        Err(e) => {
            s.ai.error = Some(e);
            return;
        }
    };
    let mut messages = vec![Message::new(Role::System, SYSTEM_PROMPT)];
    if s.ai.include_note {
        let path = s.selected.clone().unwrap_or_else(|| "Untitled.md".to_string());
        let text = s.selected_edit().text.clone();
        if !text.trim().is_empty() {
            let mut ctx = text;
            if ctx.len() > MAX_CONTEXT_CHARS {
                // Keep the tail (recent writing is usually most relevant).
                let mut cut = ctx.len() - MAX_CONTEXT_CHARS;
                while !ctx.is_char_boundary(cut) {
                    cut += 1;
                }
                ctx = format!("[...truncated...]\n{}", &ctx[cut..]);
            }
            messages.push(Message::new(
                Role::System,
                format!("The note the user is editing (path: {path}):\n\n{ctx}"),
            ));
        }
    }
    for msg in &s.ai.history {
        let role = if msg.user { Role::User } else { Role::Assistant };
        messages.push(Message::new(role, msg.content.clone()));
    }
    messages.push(Message::new(Role::User, prompt));

    s.ai.history.push(ChatMsg { user: true, content: echo });
    if s.ai.history.len() > MAX_HISTORY {
        let drop = s.ai.history.len() - MAX_HISTORY;
        s.ai.history.drain(..drop);
    }
    s.ai.busy = true;
    s.ai.error = None;
    s.ai.streaming.clear();

    let req = CompletionRequest::new(settings.model.clone(), messages);
    let shared = Arc::new(StreamShared::new());
    let waker = s.ai.stream_waker.clone();
    s.ai.stream = Some(shared.clone());
    s.ai.latest.request(req, move |req: CompletionRequest| {
        AiReply { answer: run_stream_completion(settings, req, shared, waker) }
    });
}

/// Blocking worker-pool body: build the provider and stream one completion
/// on a throwaway current-thread tokio runtime (the pool threads have no
/// runtime). Every fragment is appended to `shared`'s buffer and wakes the
/// window so `poll_ai` mirrors it; the full text lands through `Latest` at
/// the end. When `shared.cancel` is set the loop stops at the next fragment
/// and the stream is dropped, which also stops the provider's background
/// pump task; the text generated so far is returned (a cancel is never an
/// error, and the panel has already kept the partial via `close_ai`).
fn run_stream_completion(
    settings: AiSettings,
    req: CompletionRequest,
    shared: Arc<StreamShared>,
    waker: Option<rune::Waker>,
) -> Result<String, String> {
    let provider = build_provider(&settings).map_err(|e| e.to_string())?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("failed to start the async runtime: {e}"))?;
    rt.block_on(async move {
        let mut stream =
            provider.complete_stream(req).await.map_err(|e| e.to_string())?;
        let mut full = String::new();
        loop {
            // Cooperative cancel: drop the stream and stop pumping.
            if shared.cancelled() {
                return Ok(full);
            }
            let Some(chunk) = stream.next().await else {
                break;
            };
            let chunk = chunk.map_err(|e| e.to_string())?;
            full.push_str(&chunk);
            shared.push(&chunk);
            if let Some(w) = &waker {
                w();
            }
        }
        Ok(full)
    })
}

/// Send the chat input as a user message (slash commands are detected here:
/// `/summarize`, `/translate`, `/continue`, `/rewrite` run the matching
/// editor action instead of a plain chat turn).
pub(crate) fn chat_send(s: &mut State) {
    let raw = s.ai.input.text.trim().to_string();
    if raw.is_empty() || s.ai.busy {
        return;
    }
    let rest = raw[1..].trim();
    let (word, _args) = match rest.split_once([' ', '\t']) {
        Some((w, a)) => (w, a.trim()),
        None => (rest, ""),
    };
    let action = match word.to_ascii_lowercase().as_str() {
        "summarize" => Some(AiAction::Summarize),
        "translate" => Some(AiAction::Translate),
        "continue" => Some(AiAction::Continue),
        "rewrite" => Some(AiAction::Rewrite),
        _ => None,
    };
    if let Some(action) = action {
        s.ai.input = TextEdit::new(String::new());
        run_action(s, action);
        return;
    }
    s.ai.input = TextEdit::new(String::new());
    dispatch(s, raw.clone(), raw);
}

/// Map `source_text`'s English kind tag to its localized copy.
fn kind_label(t: &Tr, kind: &str) -> &'static str {
    match kind {
        "selection" => t.src_selection,
        "paragraph at cursor" => t.src_paragraph,
        _ => t.src_note,
    }
}

/// Run a quick action button against the current note/selection and append
/// the result to the conversation.
pub(crate) fn run_action(s: &mut State, action: AiAction) {
    if s.ai.busy {
        return;
    }
    let (source, kind) = {
        let edit = s.selected_edit();
        source_text(edit)
    };
    if source.trim().is_empty() {
        s.ai.error = Some(String::from(s.t().ai_err_empty_note));
        return;
    }
    let lang = s.ai.translate_lang;
    let prompt = action.prompt(&source, lang);
    let echo = s.t().action_echo(action.label(s.t()), kind_label(s.t(), kind), source.len());
    dispatch(s, prompt, echo);
}

/// Schedule a pending write-back for the edited note (same shape as
/// `toggle_task`: snapshot the whole text, let the writer thread flush it).
fn mark_pending(s: &mut State) {
    let Some(save) = &s.save else { return };
    let pending = s.selected.clone().and_then(|path| {
        s.notes
            .iter()
            .find(|n| n.path == path)
            .map(|n| (path, n.text.text.clone()))
    });
    if let (Ok(mut core), Some((path, text))) = (save.lock(), pending) {
        core.pending = Some(crate::Pending {
            path,
            text,
            at: std::time::Instant::now(),
        });
    }
}

/// Insert the last result at the editor caret (rune `TextEdit::insert`).
pub(crate) fn insert_result(s: &mut State) {
    let Some(text) = s.ai.last_result.clone() else { return };
    let was_note = s.selected.is_some();
    s.editor_lens().insert(&text);
    if was_note {
        mark_pending(s);
    }
}

/// Replace the whole note with the last result (falls back to the scratch
/// buffer when nothing is selected).
pub(crate) fn replace_note(s: &mut State) {
    let Some(text) = s.ai.last_result.clone() else { return };
    let was_note = s.selected.is_some();
    s.editor_lens().replace_text(text);
    if was_note {
        mark_pending(s);
    }
}

/// Copy the last result to the clipboard.
pub(crate) fn copy_result(s: &mut State) {
    let Some(text) = s.ai.last_result.clone() else { return };
    rune::clipboard::memory().set_text(&text);
}

// ---------------------------------------------------------------------------
// UI
// ---------------------------------------------------------------------------

/// A small pill button. `enabled = false` renders muted and no-ops (rune has
/// no built-in disabled state on press handlers).
fn pill(label: &str, key: &str, active: bool, tk: TokenTable, enabled: bool,
        on_press: impl Fn(&mut State) + 'static) -> El {
    let color = if !enabled {
        tk.text_secondary
    } else if active {
        tk.text
    } else {
        tk.text_secondary
    };
    text(label.to_string()).key(key.to_string()).font(type_::LABEL).color(color)
        .px(8.0).py(3.0).radius(radius::SM)
        .fill(if active { tk.selection } else { Color::TRANSPARENT })
        .on_press(move |st: &mut State| {
            if enabled {
                on_press(st);
            }
        })
}

/// Top-bar "AI" entry (desktop): switches the sidebar to the AI panel.
pub(crate) fn ai_entry(s: &State, tk: TokenTable) -> El {
    text("AI").key("ai-entry").font(type_::LABEL)
        .color(if s.ai.open { tk.text } else { tk.text_secondary })
        .px(10.0).py(4.0).radius(radius::SM)
        .fill(if s.ai.open { tk.selection } else { Color::TRANSPARENT })
        .on_press(|st: &mut State| toggle_ai(st))
}

/// The AI chat panel (docks as a right-hand column beside the editor).
pub(crate) fn ai_panel(s: &State, tk: TokenTable) -> El {
    let t = s.t();
    let mut body = col().key("ai-body").w_full().gap(6.0);

    // Unconfigured notice: no provider config / key yet.
    let configured = ai_settings(s).is_ok();
    if !configured {
        body = body.child(text(t.ai_configure).key("ai-unconfigured")
            .font(type_::LABEL).color(tk.danger).w_full().wrap());
    }

    // Conversation history (in-memory, newest at the bottom).
    let mut list = col().key("ai-history").w_full().gap(6.0);
    if s.ai.history.is_empty() && !s.ai.busy {
        list = list.child(text(t.ai_empty_hint).key("ai-empty")
            .font(type_::BODY).color(tk.text_secondary).w_full().wrap());
    }
    for (i, msg) in s.ai.history.iter().enumerate() {
        let (who, color) = if msg.user {
            (t.you, tk.text)
        } else {
            (t.assistant, tk.text_secondary)
        };
        let mut card = col().key(format!("ai-msg-{i}")).w_full().gap(2.0)
            .padding(6.0).radius(radius::SM).fill(tk.control_track);
        card = card.child(text(who).key(format!("ai-msg-who-{i}"))
            .font(type_::LABEL).color(color));
        card = card.child(text(msg.content.clone()).key(format!("ai-msg-text-{i}"))
            .font(type_::BODY).color(tk.text).w_full().wrap());
        // Result-handling buttons on the most recent assistant answer.
        if !msg.user && s.ai.last_result.as_deref() == Some(msg.content.as_str()) {
            let enabled = configured && !s.ai.busy;
            card = card.child(row().key("ai-result-actions").w_full().gap(4.0)
                .child(pill(t.insert_cursor, "ai-insert", false, tk, enabled,
                    |st: &mut State| insert_result(st)))
                .child(pill(t.replace_note, "ai-replace", false, tk, enabled,
                    |st: &mut State| replace_note(st)))
                .child(pill(t.copy, "ai-copy", false, tk, enabled,
                    |st: &mut State| copy_result(st))));
        }
        list = list.child(card);
    }
    if s.ai.busy {
        // Streaming: show the partial answer as it arrives; "Thinking…"
        // only until the first fragment lands.
        let mut card = col().key("ai-streaming").w_full().gap(2.0)
            .padding(6.0).radius(radius::SM).fill(tk.control_track);
        card = card.child(text(t.assistant).key("ai-streaming-who")
            .font(type_::LABEL).color(tk.text_secondary));
        if s.ai.streaming.is_empty() {
            card = card.child(text(t.thinking).key("ai-thinking")
                .font(type_::LABEL).color(tk.text_secondary));
        } else {
            card = card.child(text(s.ai.streaming.clone())
                .key("ai-streaming-text").font(type_::BODY).color(tk.text)
                .w_full().wrap());
        }
        list = list.child(card);
    }
    if let Some(err) = &s.ai.error {
        list = list.child(text(err.clone()).key("ai-error").font(type_::LABEL)
            .color(tk.danger).w_full().wrap());
    }
    body = body.child(el().key("ai-history-scroll").w_full().grow(1.0).min_h(0.0)
        .radius(radius::SM).fill(tk.control_track).padding(6.0)
        .child(list.scroll(ScrollSpec { stick_bottom: true }).shrink().min_h(0.0)));

    // Quick actions on the current note/selection (degraded slash-command UI:
    // the multiline editor cannot intercept Enter, so /commands live in the
    // chat input and these buttons are the always-visible equivalent).
    let actions_enabled = configured && !s.ai.busy;
    let mut actions = row().key("ai-actions").w_full().gap(4.0);
    for action in [AiAction::Rewrite, AiAction::Continue, AiAction::Summarize] {
        actions = actions.child(pill(action.label(t), "ai-act", false, tk,
            actions_enabled, move |st: &mut State| run_action(st, action)));
    }
    let translate = AiAction::Translate;
    actions = actions.child(pill(translate.label(t), "ai-act-translate", false, tk,
        actions_enabled, move |st: &mut State| run_action(st, translate)));
    body = body.child(actions);

    // Options: grouped label + controls rows (context toggle, translation
    // target), then the slash-command hint on its own muted line.
    body = body.child(row().key("ai-opt-include").w_full().gap(8.0).center_y()
        .child(text(t.include_note_label).key("ai-opt-include-label")
            .font(type_::LABEL).color(tk.text_secondary))
        .child(pill(t.on, "ai-include-on", s.ai.include_note, tk, !s.ai.busy,
            |st: &mut State| st.ai.include_note = true))
        .child(pill(t.off, "ai-include-off", !s.ai.include_note, tk, !s.ai.busy,
            |st: &mut State| st.ai.include_note = false)));
    body = body.child(row().key("ai-opt-lang").w_full().gap(8.0).center_y()
        .child(text(t.translate_target).key("ai-opt-lang-label")
            .font(type_::LABEL).color(tk.text_secondary))
        .child(pill("EN", "ai-lang-en", s.ai.translate_lang == 0, tk, true,
            |st: &mut State| st.ai.translate_lang = 0))
        .child(pill("ZH", "ai-lang-zh", s.ai.translate_lang == 1, tk, true,
            |st: &mut State| st.ai.translate_lang = 1)));
    body = body.child(text(t.ai_slash_hint).key("ai-slash-hint")
        .font(type_::SECTION).color(tk.text_secondary).w_full());

    // Chat input + send (Enter submits; the button always works).
    let send = |s: &State| s.ai.busy || s.ai.input.text.trim().is_empty();
    let disabled = send(s);
    body = body.child(row().key("ai-input-row").w_full().gap(4.0).center_y()
        .child(text_input(&s.ai.input, type_::BODY).key("ai-input")
            .w_full().h(30.0).px(8.0).radius(radius::SM)
            .fill(tk.control_track).color(tk.text)
            .placeholder(t.ai_hint, tk.text_secondary)
            .on_edit(|st: &mut State| &mut st.ai.input)
            .on_submit(|st: &mut State, _tx: &mut Tx| chat_send(st)))
        .child(text(t.send).key("ai-send").font(type_::LABEL)
            .color(if disabled { tk.text_secondary } else { tk.text })
            .px(10.0).py(4.0).radius(radius::SM).fill(if disabled { Color::TRANSPARENT } else { tk.selection })
            .on_press(|st: &mut State| chat_send(st))));

    col().key("ai-panel").w_full().h_full().padding(8.0).gap(8.0)
        .radius(radius::MD).fill(tk.card)
        .child(row().key("ai-head").w_full().gap(8.0).center_y()
            .child(text("AI").key("ai-title").font(type_::SECTION).color(tk.text_secondary))
            .child(el().key("ai-head-spacer").grow(1.0))
            .child(text(t.back_to_notes).key("ai-close").font(type_::LABEL)
                .color(tk.text_secondary).px(10.0).py(4.0)
                .on_press(|st: &mut State| close_ai(st))))
        .child(body)
}

