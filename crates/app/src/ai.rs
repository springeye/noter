//! Desktop AI panel (M1): a sidebar chat wired to [`noter_ai`]'s BYOK
//! providers, driven by the user's persisted AI settings.
//!
//! Background calls run on rune's [`Latest`] worker pool (see the `fetch`
//! example): `request` runs a blocking closure off the UI thread, and
//! [`poll_ai`] drains landed answers from the `spec.poll` hook, so the UI
//! never blocks. Conversation history is in-memory only (session lifetime);
//! streaming is not used (`Provider::complete`).

use rune::tok::{self, radius, type_};
use rune::{Color, El, Latest, ScrollSpec, TextEdit, Tx, col, el, row, text, text_input};
use noter_ai::{
    AiSettings, CompletionRequest, Message, ProviderKind, Role, build_provider,
};

use crate::State;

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
    fn label(self) -> &'static str {
        match self {
            AiAction::Rewrite => "Rewrite",
            AiAction::Continue => "Continue",
            AiAction::Summarize => "Summarize",
            AiAction::Translate => "Translate",
        }
    }

    /// The user-facing instruction sent to the model.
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
            latest: Latest::default(),
        }
    }
}

/// Attach the worker-pool waker (called once from `AppSpec::setup`).
pub(crate) fn setup_ai(s: &mut State, waker: rune::Waker) {
    s.ai.latest.set_waker(waker);
}

/// Drain landed answers (called from `AppSpec::poll`). Returns true when the
/// visible state changed so the runtime redraws.
pub(crate) fn poll_ai(s: &mut State, tx: &mut Tx) -> bool {
    let Some(reply) = s.ai.latest.take() else { return false };
    s.ai.busy = false;
    match reply.answer {
        Ok(text) => {
            s.ai.history.push(ChatMsg { user: false, content: text.clone() });
            s.ai.last_result = Some(text);
        }
        Err(e) => s.ai.error = Some(e),
    }
    tx.instant();
    true
}

/// Top-bar "AI" entry: toggles the sidebar panel (closing the workspace
/// overlays is left to the existing buttons).
pub(crate) fn toggle_ai(s: &mut State) {
    s.ai.open = !s.ai.open;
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
    let g = &s.settings;
    let model = g.ai_model.trim().to_string();
    if model.is_empty() {
        return Err("Set a model in Settings first.".to_string());
    }
    let kind = provider_kind(g.ai_provider);
    let key = g.ai_key.trim();
    if kind != ProviderKind::Ollama && key.is_empty() {
        return Err("Configure AI in Settings (provider and API key).".to_string());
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

    let req = CompletionRequest::new(settings.model.clone(), messages);
    s.ai.latest.request(req, move |req: CompletionRequest| {
        AiReply { answer: run_completion(settings, req) }
    });
}

/// Blocking worker-pool body: build the provider and run one completion on a
/// throwaway current-thread tokio runtime (the pool threads have no runtime).
fn run_completion(settings: AiSettings, req: CompletionRequest) -> Result<String, String> {
    let provider = build_provider(&settings).map_err(|e| e.to_string())?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("failed to start the async runtime: {e}"))?;
    let resp = rt
        .block_on(provider.complete(req))
        .map_err(|e| e.to_string())?;
    Ok(resp.content)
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
        s.ai.error = Some("Nothing to work on: the note is empty.".to_string());
        return;
    }
    let lang = s.ai.translate_lang;
    let prompt = action.prompt(&source, lang);
    let echo = format!("{} ({kind}, {} chars)", action.label(), source.len());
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
fn pill(label: &str, key: &str, active: bool, accent: Color, t: tok::Theme, enabled: bool,
        on_press: impl Fn(&mut State) + 'static) -> El {
    let color = if !enabled {
        t.text_secondary
    } else if active {
        accent
    } else {
        t.text_secondary
    };
    text(label.to_string()).key(key.to_string()).font(type_::LABEL).color(color)
        .px(8.0).py(3.0).radius(radius::SM)
        .fill(if active { t.control_track } else { Color::TRANSPARENT })
        .on_press(move |st: &mut State| {
            if enabled {
                on_press(st);
            }
        })
}

/// Top-bar "AI" entry (desktop): switches the sidebar to the AI panel.
pub(crate) fn ai_entry(s: &State, t: tok::Theme, accent: Color) -> El {
    text("AI").key("ai-entry").font(type_::LABEL)
        .color(if s.ai.open { accent } else { t.text_secondary })
        .px(10.0).py(4.0).radius(radius::SM)
        .fill(if s.ai.open { t.card } else { Color::TRANSPARENT })
        .on_press(|st: &mut State| toggle_ai(st))
}

/// The sidebar AI panel (fills the 260 pt sidebar slot while open).
pub(crate) fn ai_panel(s: &State, t: tok::Theme, accent: Color) -> El {
    let mut body = col().key("ai-body").w_full().gap(6.0);

    // Unconfigured notice: no provider config / key yet.
    let configured = ai_settings(s).is_ok();
    if !configured {
        body = body.child(text("Configure AI in Settings").key("ai-unconfigured")
            .font(type_::LABEL).color(oklch_warn()).w_full());
    }

    // Conversation history (in-memory, newest at the bottom).
    let mut list = col().key("ai-history").w_full().gap(6.0);
    if s.ai.history.is_empty() && !s.ai.busy {
        list = list.child(text("Chat with noter, or use the quick actions below; they run on the current note or selection.").key("ai-empty")
            .font(type_::BODY).color(t.text_secondary).w_full());
    }
    for (i, msg) in s.ai.history.iter().enumerate() {
        let (who, color) = if msg.user {
            ("You", t.text)
        } else {
            ("Assistant", t.text_secondary)
        };
        let mut card = col().key(format!("ai-msg-{i}")).w_full().gap(2.0)
            .padding(6.0).radius(radius::SM).fill(t.control_track);
        card = card.child(text(who).key(format!("ai-msg-who-{i}"))
            .font(type_::LABEL).color(color));
        card = card.child(text(msg.content.clone()).key(format!("ai-msg-text-{i}"))
            .font(type_::BODY).color(t.text).w_full());
        // Result-handling buttons on the most recent assistant answer.
        if !msg.user && s.ai.last_result.as_deref() == Some(msg.content.as_str()) {
            let enabled = configured && !s.ai.busy;
            card = card.child(row().key("ai-result-actions").w_full().gap(4.0)
                .child(pill("Insert at cursor", "ai-insert", false, accent, t, enabled,
                    |st: &mut State| insert_result(st)))
                .child(pill("Replace note", "ai-replace", false, accent, t, enabled,
                    |st: &mut State| replace_note(st)))
                .child(pill("Copy", "ai-copy", false, accent, t, enabled,
                    |st: &mut State| copy_result(st))));
        }
        list = list.child(card);
    }
    if s.ai.busy {
        list = list.child(text("Thinking…").key("ai-busy").font(type_::LABEL)
            .color(t.text_secondary));
    }
    if let Some(err) = &s.ai.error {
        list = list.child(text(err.clone()).key("ai-error").font(type_::LABEL)
            .color(oklch_warn()).w_full());
    }
    body = body.child(el().key("ai-history-scroll").w_full().grow(1.0).min_h(0.0)
        .radius(radius::SM).fill(t.control_track).padding(6.0)
        .child(list.scroll(ScrollSpec { stick_bottom: true }).shrink().min_h(0.0)));

    // Quick actions on the current note/selection (degraded slash-command UI:
    // the multiline editor cannot intercept Enter, so /commands live in the
    // chat input and these buttons are the always-visible equivalent).
    let actions_enabled = configured && !s.ai.busy;
    let mut actions = row().key("ai-actions").w_full().gap(4.0);
    for action in [AiAction::Rewrite, AiAction::Continue, AiAction::Summarize] {
        actions = actions.child(pill(action.label(), "ai-act", false, accent, t,
            actions_enabled, move |st: &mut State| run_action(st, action)));
    }
    let translate = AiAction::Translate;
    actions = actions.child(pill("Translate", "ai-act-translate", false, accent, t,
        actions_enabled, move |st: &mut State| run_action(st, translate)));
    body = body.child(actions);

    // Options row: context toggle + translation target language.
    body = body.child(row().key("ai-opts").w_full().gap(4.0).center_y()
        .child(pill(if s.ai.include_note { "Include current note: on" }
            else { "Include current note: off" },
            "ai-include", s.ai.include_note, accent, t, !s.ai.busy,
            |st: &mut State| st.ai.include_note = !st.ai.include_note))
        .child(pill("EN", "ai-lang-en", s.ai.translate_lang == 0, accent, t, true,
            |st: &mut State| st.ai.translate_lang = 0))
        .child(pill("ZH", "ai-lang-zh", s.ai.translate_lang == 1, accent, t, true,
            |st: &mut State| st.ai.translate_lang = 1)));

    // Chat input + send (Enter submits; the button always works).
    let send = |s: &State| s.ai.busy || s.ai.input.text.trim().is_empty();
    let disabled = send(s);
    body = body.child(row().key("ai-input-row").w_full().gap(4.0).center_y()
        .child(text_input(&s.ai.input, type_::BODY).key("ai-input")
            .w_full().h(30.0).px(8.0).radius(radius::SM)
            .fill(t.control_track).color(t.text)
            .placeholder("Ask, or /summarize /translate /continue /rewrite", t.text_secondary)
            .on_edit(|st: &mut State| &mut st.ai.input)
            .on_submit(|st: &mut State, _tx: &mut Tx| chat_send(st)))
        .child(text("Send").key("ai-send").font(type_::LABEL)
            .color(if disabled { t.text_secondary } else { accent })
            .px(10.0).py(4.0).radius(radius::SM).fill(t.control_track)
            .on_press(|st: &mut State| chat_send(st))));

    col().key("ai-panel").w_full().h_full().padding(8.0).gap(8.0)
        .radius(radius::MD).fill(t.card)
        .child(row().key("ai-head").w_full().gap(8.0).center_y()
            .child(text("AI").key("ai-title").font(type_::SECTION).color(t.text_secondary))
            .child(el().key("ai-head-spacer").grow(1.0))
            .child(text("Notes").key("ai-close").font(type_::LABEL)
                .color(t.text_secondary).px(10.0).py(4.0)
                .on_press(|st: &mut State| st.ai.open = false)))
        .child(body)
}

/// Warning red for configuration errors (same tone as the sync errors).
fn oklch_warn() -> Color {
    rune::oklch(0.62, 0.19, 25.0)
}
